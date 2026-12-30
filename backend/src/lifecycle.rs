//! Permanent account lifecycle profiles, plan evolution, billing cycle ROI,
//! daily dual-track history, deletion archival, sub2api/account-monitor migration,
//! and portable snapshots.
use crate::{
    banks,
    domain::{Account, Config},
    health::{
        AccountHealthRecord, BarOutcome, HealthStore, LifecyclePhase, ProbeBar, RecoveryOutcome,
        RunState, SubscriptionCache, TimelineConfig, TimelineRun, TimelineSegment,
        project_timeline,
    },
    host::{self, fault},
    naming::normalize_plan_key,
    probe::ProbeCase,
};
use chrono::{DateTime, Duration, LocalResult, Months, NaiveDate, TimeZone, Utc};
use chrono_tz::Asia::Shanghai;
use gateway_plugin_sdk::{
    PluginFault,
    call::{
        observation::{RequestCompleted, RequestOutcome},
        services::usage::{
            QueryUsageStatistics, UsageGrouping, UsageMetric, UsageReadFilter, UsageReadItem,
            UsageRecordFilter,
        },
    },
    client::HostClient,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

const SHARDS: usize = 32;
const INDEX_KEY: &str = "index";
const SHARD_BYTE_BUDGET: usize = 240_000;
const MAX_EVENTS: usize = 60;
const MAX_SEGMENTS: usize = 120;
const MAX_DAILY_STATS: usize = 180;
const MAX_CYCLES: usize = 48;
const MAX_RECENT_BARS: usize = 30;
const DAY_MS: u64 = 86_400_000;
const HOUR_MS: u64 = 3_600_000;
pub const DEFAULT_CNY_PER_USD: f64 = 7.2;

fn shard_of(key: &str) -> usize {
    usize::from(u8::from_str_radix(&banks::hash(key.as_bytes())[..2], 16).unwrap()) % SHARDS
}

fn default_currency() -> String {
    "CNY".into()
}

pub fn currency_to_region(cur: &str) -> Option<&'static str> {
    match cur.trim().to_ascii_uppercase().as_str() {
        "USD" => Some("美区"),
        "PHP" => Some("菲区"),
        "CLP" => Some("智利"),
        "EGP" => Some("埃及"),
        "TRY" => Some("土区"),
        "INR" => Some("印度"),
        "BRL" => Some("巴西"),
        "NGN" => Some("尼日利亚"),
        "ARS" => Some("阿根廷"),
        "KZT" => Some("哈萨克斯坦"),
        "JPY" => Some("日区"),
        "GBP" => Some("英区"),
        "EUR" => Some("欧区"),
        "CAD" => Some("加拿大"),
        "SGD" => Some("新加坡"),
        "HKD" => Some("港区"),
        "TWD" => Some("台区"),
        "KRW" => Some("韩区"),
        "AUD" => Some("澳区"),
        "MXN" => Some("墨西哥"),
        _ => None,
    }
}

pub fn cost_to_usd(cost: f64, currency: &str) -> f64 {
    if !cost.is_finite() || cost <= 0.0 {
        return 0.0;
    }
    if currency.trim().eq_ignore_ascii_case("USD") {
        cost
    } else {
        cost / DEFAULT_CNY_PER_USD
    }
}

pub fn date_key_shanghai(ts_ms: u64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ts_ms as i64)
        .unwrap_or_else(Utc::now)
        .with_timezone(&Shanghai)
        .format("%Y-%m-%d")
        .to_string()
}

fn naive_date_shanghai(ts_ms: u64) -> NaiveDate {
    DateTime::<Utc>::from_timestamp_millis(ts_ms as i64)
        .unwrap_or_else(Utc::now)
        .with_timezone(&Shanghai)
        .date_naive()
}

fn shanghai_midnight_ms(date: NaiveDate) -> Option<i64> {
    let naive = date.and_hms_opt(0, 0, 0)?;
    match Shanghai.from_local_datetime(&naive) {
        LocalResult::Single(dt) | LocalResult::Ambiguous(dt, _) => Some(dt.timestamp_millis()),
        LocalResult::None => None,
    }
}

fn shift_cycle_start(end_ms: u64, billing_period: Option<&str>) -> u64 {
    let end_dt = DateTime::<Utc>::from_timestamp_millis(end_ms as i64).unwrap_or_else(Utc::now);
    let is_yearly = billing_period.is_some_and(|p| p.to_ascii_lowercase().contains("year"));
    let months = if is_yearly { 12 } else { 1 };
    end_dt
        .checked_sub_months(Months::new(months))
        .map(|dt| dt.timestamp_millis().max(0) as u64)
        .unwrap_or_else(|| {
            end_ms.saturating_sub(if is_yearly { 365 * DAY_MS } else { 30 * DAY_MS })
        })
}

fn canonical_lifecycle_plan(raw_plan: Option<&str>) -> String {
    let key = normalize_plan_key(raw_plan);
    if key == "pro" { "pro200".into() } else { key }
}

fn is_paid_plan(plan: &str) -> bool {
    let p = canonical_lifecycle_plan(Some(plan));
    !matches!(p.as_str(), "free" | "unknown" | "")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifecycleStage {
    #[default]
    Active,
    Archived,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanStep {
    pub plan: String,
    pub at: u64,
    pub source: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LifecycleEvent {
    pub at: u64,
    pub kind: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LifetimeOutput {
    pub migrated_usd: f64,
    pub migrated_tokens: u64,
    pub migrated_requests: u64,
    pub cpr_usd: f64,
    pub cpr_tokens: u64,
    pub cpr_requests: u64,
    pub observed_usd: f64,
    pub observed_tokens: u64,
    pub observed_requests: u64,
}

impl LifetimeOutput {
    pub fn effective_cpr_usd(&self) -> f64 {
        self.cpr_usd.max(self.observed_usd)
    }
    pub fn effective_cpr_tokens(&self) -> u64 {
        self.cpr_tokens.max(self.observed_tokens)
    }
    pub fn effective_cpr_requests(&self) -> u64 {
        self.cpr_requests.max(self.observed_requests)
    }
    pub fn total_usd(&self) -> f64 {
        self.migrated_usd + self.effective_cpr_usd()
    }
    pub fn total_tokens(&self) -> u64 {
        self.migrated_tokens
            .saturating_add(self.effective_cpr_tokens())
    }
    pub fn total_requests(&self) -> u64 {
        self.migrated_requests
            .saturating_add(self.effective_cpr_requests())
    }
}

/// One subscription billing cycle for ROI / break-even analysis.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BillingCycle {
    pub id: String,
    pub plan: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub region: String,
    pub start_at: u64,
    pub end_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
    #[serde(default = "default_currency")]
    pub cost_currency: String,
    pub output_usd: f64,
    pub tokens: u64,
    pub requests: u64,
    pub succeeded_requests: u64,
    pub failed_requests: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub auto: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synced_at: Option<u64>,
}

impl BillingCycle {
    pub fn cost_usd(&self) -> Option<f64> {
        self.cost
            .filter(|c| c.is_finite() && *c > 0.0)
            .map(|c| cost_to_usd(c, &self.cost_currency))
    }

    pub fn roi_multiple(&self) -> Option<f64> {
        self.cost_usd().map(|c| self.output_usd / c)
    }

    pub fn net_usd(&self) -> Option<f64> {
        self.cost_usd().map(|c| self.output_usd - c)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BillingCycleSummary {
    #[serde(flatten)]
    pub cycle: BillingCycle,
    pub index: u32,
    pub cost_usd: Option<f64>,
    pub roi_multiple: Option<f64>,
    pub net_usd: Option<f64>,
    pub is_current: bool,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DailyLifecycleStat {
    pub usd: f64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_tokens: u64,
    pub cache_write_tokens: u64,
    pub total_tokens: u64,
    pub requests: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub err_401: u64,
    pub err_403: u64,
    pub err_429: u64,
    pub err_503: u64,
    pub err_5xx: u64,
    pub err_other: u64,
    pub ttft_ms_sum: u64,
    pub ttft_samples: u64,
    pub latency_ms_sum: u64,
    pub latency_samples: u64,
    pub decode_ms_sum: u64,
    pub decode_output_tokens: u64,
    pub probe_normal: u32,
    pub probe_degraded: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plan: String,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LifecycleProfile {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpr_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    pub account_name: String,
    pub provider: String,
    pub stage: LifecycleStage,
    pub current_plan: String,
    pub plan_history: Vec<PlanStep>,
    pub first_seen_at: u64,
    pub last_seen_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registered_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_used_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<u64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub archive_reason: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_batch: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_region: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub snapshot_proxy_name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub snapshot_groups: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_cost: Option<f64>,
    #[serde(default = "default_currency")]
    pub monthly_cost_currency: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_will_renew: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_period: Option<String>,
    pub output: LifetimeOutput,
    pub segments: Vec<TimelineSegment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_bars: Vec<ProbeBar>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub billing_cycles: Vec<BillingCycle>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub daily_stats: BTreeMap<String, DailyLifecycleStat>,
    pub events: Vec<LifecycleEvent>,
}

impl LifecycleProfile {
    fn push_event(
        &mut self,
        at: u64,
        kind: &str,
        title: impl Into<String>,
        detail: impl Into<String>,
    ) {
        self.events.push(LifecycleEvent {
            at,
            kind: kind.into(),
            title: title.into(),
            detail: detail.into(),
        });
        self.events.sort_by_key(|e| e.at);
        if self.events.len() > MAX_EVENTS {
            let cut = self.events.len() - MAX_EVENTS;
            self.events.drain(..cut);
        }
    }

    fn set_segments(&mut self, mut segs: Vec<TimelineSegment>) {
        if segs.len() > MAX_SEGMENTS {
            let cut = segs.len() - MAX_SEGMENTS;
            segs.drain(..cut);
        }
        self.segments = segs;
    }

    fn trim_daily_stats(&mut self, max_days: usize) {
        while self.daily_stats.len() > max_days {
            if let Some(first_key) = self.daily_stats.keys().next().cloned() {
                self.daily_stats.remove(&first_key);
            } else {
                break;
            }
        }
    }

    fn record_plan(&mut self, raw_plan: Option<&str>, at: u64, source: &str, note: &str) -> bool {
        let plan = canonical_lifecycle_plan(raw_plan);
        let cur = canonical_lifecycle_plan(Some(&self.current_plan));
        if plan == "unknown" && !cur.is_empty() && cur != "unknown" {
            return false;
        }
        // Compact any legacy "pro" vs "pro200" aliases already in history.
        let mut compacted = false;
        for step in &mut self.plan_history {
            let norm = canonical_lifecycle_plan(Some(&step.plan));
            if step.plan != norm {
                step.plan = norm;
                compacted = true;
            }
        }
        let mut deduped: Vec<PlanStep> = Vec::with_capacity(self.plan_history.len());
        for step in self.plan_history.drain(..) {
            if deduped.last().is_some_and(|prev| prev.plan == step.plan) {
                compacted = true;
                continue;
            }
            deduped.push(step);
        }
        self.plan_history = deduped;
        if cur == plan && !self.plan_history.is_empty() {
            if self.current_plan != plan {
                self.current_plan = plan;
                return true;
            }
            return compacted;
        }
        let prev = cur;
        self.current_plan = plan.clone();
        if self
            .plan_history
            .last()
            .is_none_or(|last| last.plan != plan)
        {
            self.plan_history.push(PlanStep {
                plan: plan.clone(),
                at,
                source: source.into(),
                note: note.into(),
            });
            if !prev.is_empty() && prev != "unknown" && prev != plan {
                self.push_event(
                    at,
                    "plan_changed",
                    format!("套餐变更：{prev} → {plan}"),
                    note,
                );
            }
        }
        true
    }

    /// Ensures automatic billing cycle records stay aligned with `subscription_expires_at`
    /// and updates cycle output floors from locally persisted `daily_stats`.
    pub fn ensure_billing_cycles(&mut self, now_ms: u64) -> bool {
        let mut changed = false;
        if let Some(exp_str) = self.subscription_expires_at.as_deref()
            && let Ok(parsed) = DateTime::parse_from_rfc3339(exp_str)
            && is_paid_plan(&self.current_plan)
        {
            let end_at = parsed.timestamp_millis().max(0) as u64;
            let start_at = shift_cycle_start(end_at, self.billing_period.as_deref());
            let tolerance = 3 * DAY_MS;
            if let Some(existing) = self
                .billing_cycles
                .iter_mut()
                .find(|c| c.end_at.abs_diff(end_at) <= tolerance)
            {
                if existing.auto && existing.end_at != end_at {
                    existing.end_at = end_at;
                    changed = true;
                }
                if existing.auto && existing.plan != self.current_plan {
                    existing.plan = self.current_plan.clone();
                    changed = true;
                }
                if existing.region.is_empty()
                    && let Some(reg) = &self.billing_region
                {
                    existing.region = reg.clone();
                    changed = true;
                }
                if existing.cost.is_none() && self.monthly_cost.is_some() {
                    existing.cost = self.monthly_cost;
                    existing.cost_currency = self.monthly_cost_currency.clone();
                    changed = true;
                }
            } else {
                let id = format!("auto-{}", date_key_shanghai(end_at));
                self.billing_cycles.push(BillingCycle {
                    id,
                    plan: self.current_plan.clone(),
                    region: self.billing_region.clone().unwrap_or_default(),
                    start_at,
                    end_at,
                    cost: self.monthly_cost,
                    cost_currency: self.monthly_cost_currency.clone(),
                    output_usd: 0.0,
                    tokens: 0,
                    requests: 0,
                    succeeded_requests: 0,
                    failed_requests: 0,
                    note: String::new(),
                    auto: true,
                    synced_at: None,
                });
                self.billing_cycles.sort_by_key(|c| (c.start_at, c.end_at));
                if self.billing_cycles.len() > MAX_CYCLES {
                    let cut = self.billing_cycles.len() - MAX_CYCLES;
                    self.billing_cycles.drain(..cut);
                }
                let range_text = format!(
                    "{} ~ {}",
                    date_key_shanghai(start_at),
                    date_key_shanghai(end_at)
                );
                self.push_event(
                    now_ms,
                    "cycle",
                    format!("记录充值周期（{}）", self.current_plan),
                    range_text,
                );
                changed = true;
            }
        }

        // Apply locally persisted daily_stats as an irrevocable floor for every cycle.
        for cycle in &mut self.billing_cycles {
            let (usd, tokens, reqs, succ, fail) =
                sum_daily_in_window(&self.daily_stats, cycle.start_at, cycle.end_at);
            if usd > cycle.output_usd + 1e-6 {
                cycle.output_usd = usd;
                changed = true;
            }
            if tokens > cycle.tokens {
                cycle.tokens = tokens;
                changed = true;
            }
            if reqs > cycle.requests {
                cycle.requests = reqs;
                changed = true;
            }
            if succ > cycle.succeeded_requests {
                cycle.succeeded_requests = succ;
                changed = true;
            }
            if fail > cycle.failed_requests {
                cycle.failed_requests = fail;
                changed = true;
            }
        }
        changed
    }

    fn plan_on_date(&self, date: NaiveDate) -> String {
        if self.plan_history.is_empty() {
            return if self.current_plan.is_empty() {
                "unknown".into()
            } else {
                self.current_plan.clone()
            };
        }
        let end_of_day = shanghai_midnight_ms(date + Duration::days(1))
            .unwrap_or(i64::MAX)
            .max(0) as u64;
        let mut plan = self.plan_history[0].plan.clone();
        for step in &self.plan_history {
            if step.at < end_of_day {
                plan = step.plan.clone();
            } else {
                break;
            }
        }
        plan
    }
}

fn sum_daily_in_window(
    daily: &BTreeMap<String, DailyLifecycleStat>,
    start_ms: u64,
    end_ms: u64,
) -> (f64, u64, u64, u64, u64) {
    let start_key = date_key_shanghai(start_ms);
    let end_key = date_key_shanghai(end_ms.saturating_sub(1).max(start_ms));
    let mut usd = 0.0f64;
    let mut tokens = 0u64;
    let mut reqs = 0u64;
    let mut succ = 0u64;
    let mut fail = 0u64;
    for (day, st) in daily {
        if day.as_str() >= start_key.as_str() && day.as_str() <= end_key.as_str() {
            usd += st.usd;
            tokens = tokens.saturating_add(st.total_tokens);
            reqs = reqs.saturating_add(st.requests);
            succ = succ.saturating_add(st.succeeded);
            fail = fail.saturating_add(st.failed);
        }
    }
    (usd, tokens, reqs, succ, fail)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LifecycleProfileView {
    #[serde(flatten)]
    pub profile: LifecycleProfile,
    pub total_usd: f64,
    pub cpr_usd: f64,
    pub total_tokens: u64,
    pub total_requests: u64,
    pub total_normal_ms: u64,
    pub total_degraded_ms: u64,
    pub normal_ratio: Option<f64>,
    pub switch_count: u32,
    pub survival_days: f64,
    pub active_days: u32,
    pub current_health_state: String,
    pub probe_pass_rate: Option<f64>,
    pub current_streak_ms: u64,
    pub last_degraded_at: Option<u64>,
    pub total_cost_usd: f64,
    pub overall_roi: Option<f64>,
    pub current_cycle: Option<BillingCycleSummary>,
}

pub fn build_cycle_summaries(
    cycles: &[BillingCycle],
    stage: LifecycleStage,
    now_ms: u64,
) -> Vec<BillingCycleSummary> {
    let total = cycles.len();
    cycles
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let in_window = now_ms >= c.start_at && now_ms <= c.end_at;
            let is_latest_active =
                stage == LifecycleStage::Active && i + 1 == total && now_ms <= c.end_at + DAY_MS;
            BillingCycleSummary {
                cycle: c.clone(),
                index: (i + 1) as u32,
                cost_usd: c.cost_usd(),
                roi_multiple: c.roi_multiple(),
                net_usd: c.net_usd(),
                is_current: stage == LifecycleStage::Active && (in_window || is_latest_active),
            }
        })
        .collect()
}

pub fn build_profile_view(
    profile: &LifecycleProfile,
    health_rec: Option<&AccountHealthRecord>,
    now_ms: u64,
) -> LifecycleProfileView {
    let end_anchor = if profile.stage == LifecycleStage::Archived {
        profile
            .archived_at
            .unwrap_or(profile.last_seen_at)
            .max(profile.first_seen_at)
    } else {
        now_ms.max(profile.first_seen_at)
    };
    let mut normal_ms = 0u64;
    let mut degraded_ms = 0u64;
    let mut last_degraded_at = None;
    for seg in &profile.segments {
        let end = seg.end.unwrap_or_else(|| {
            if profile.stage == LifecycleStage::Archived {
                profile.archived_at.unwrap_or(seg.last).max(seg.last)
            } else {
                now_ms.max(seg.last)
            }
        });
        let dur = end.saturating_sub(seg.start);
        match seg.state {
            RunState::Normal => normal_ms = normal_ms.saturating_add(dur),
            RunState::Degraded => {
                degraded_ms = degraded_ms.saturating_add(dur);
                last_degraded_at =
                    Some(last_degraded_at.map_or(seg.last, |p: u64| p.max(seg.last)));
            }
        }
    }
    let total_ms = normal_ms.saturating_add(degraded_ms);
    let normal_ratio = (total_ms > 0).then(|| (normal_ms as f64) * 100.0 / (total_ms as f64));
    let switch_count = profile.segments.len().saturating_sub(1) as u32;
    let survival_days = (end_anchor.saturating_sub(profile.first_seen_at) as f64) / (DAY_MS as f64);
    let active_days = profile
        .daily_stats
        .values()
        .filter(|d| d.requests > 0 || d.usd > 0.0)
        .count() as u32;

    let current_health_state = if let Some(h) = health_rec {
        match h.recovery.phase {
            LifecyclePhase::Recovering => "recovering".into(),
            LifecyclePhase::Degraded => "degraded".into(),
            LifecyclePhase::Normal => {
                if h.runs.is_empty() && profile.segments.is_empty() {
                    "unknown".into()
                } else {
                    "normal".into()
                }
            }
        }
    } else if let Some(last) = profile.segments.last() {
        match last.state {
            RunState::Normal => "normal".into(),
            RunState::Degraded => "degraded".into(),
        }
    } else {
        "unknown".into()
    };

    let current_streak_ms = profile
        .segments
        .last()
        .filter(|s| s.state == RunState::Normal)
        .map(|s| end_anchor.saturating_sub(s.start))
        .unwrap_or(0);

    let (ok_runs, total_runs) = profile
        .daily_stats
        .values()
        .fold((0u64, 0u64), |(ok, tot), d| {
            let n = u64::from(d.probe_normal);
            let deg = u64::from(d.probe_degraded);
            (ok + n, tot + n + deg)
        });
    let probe_pass_rate = if total_runs > 0 {
        Some((ok_runs as f64) * 100.0 / (total_runs as f64))
    } else if !profile.recent_bars.is_empty() {
        let mut ok = 0u64;
        let mut tot = 0u64;
        for b in &profile.recent_bars {
            match b.outcome {
                BarOutcome::Pass => {
                    ok += 1;
                    tot += 1;
                }
                BarOutcome::Fail => {
                    tot += 1;
                }
                BarOutcome::Error => {}
            }
        }
        (tot > 0).then(|| (ok as f64) * 100.0 / (tot as f64))
    } else {
        None
    };

    let cycle_summaries = build_cycle_summaries(&profile.billing_cycles, profile.stage, now_ms);
    let current_cycle = cycle_summaries
        .iter()
        .rev()
        .find(|c| c.is_current)
        .or_else(|| cycle_summaries.last())
        .cloned();
    let cycles_cost_usd: f64 = cycle_summaries.iter().filter_map(|c| c.cost_usd).sum();
    let total_cost_usd = if cycles_cost_usd > 0.0 {
        cycles_cost_usd
    } else {
        profile
            .monthly_cost
            .filter(|c| c.is_finite() && *c > 0.0)
            .map(|c| cost_to_usd(c, &profile.monthly_cost_currency))
            .unwrap_or(0.0)
    };
    let total_usd = profile.output.total_usd();
    let overall_roi = (total_cost_usd > 0.0).then(|| total_usd / total_cost_usd);

    LifecycleProfileView {
        total_usd,
        cpr_usd: profile.output.effective_cpr_usd(),
        total_tokens: profile.output.total_tokens(),
        total_requests: profile.output.total_requests(),
        total_normal_ms: normal_ms,
        total_degraded_ms: degraded_ms,
        normal_ratio,
        switch_count,
        survival_days,
        active_days,
        current_health_state,
        probe_pass_rate,
        current_streak_ms,
        last_degraded_at,
        total_cost_usd,
        overall_roi,
        current_cycle,
        profile: profile.clone(),
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AccountUsageWindow {
    pub available: bool,
    pub usd: f64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_tokens: u64,
    pub cache_write_tokens: u64,
    pub total_tokens: u64,
    pub requests: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub incomplete: u64,
}

/// Queries CPR host SQL projections for one account over `[start_ms, end_ms)`.
pub async fn query_account_usage(
    host: &HostClient,
    account_id: &str,
    start_ms: i64,
    end_ms: i64,
) -> AccountUsageWindow {
    let mut stats = AccountUsageWindow::default();
    if account_id.is_empty() || end_ms <= start_ms {
        return stats;
    }
    let query = QueryUsageStatistics {
        filter: UsageReadFilter {
            records: UsageRecordFilter {
                start_ms,
                end_ms,
                provider: None,
                model: None,
                account_ref: Some(account_id.to_owned()),
                client_key_ref: None,
            },
            routing_group_ref: None,
        },
        group_by: UsageGrouping::Model,
        batch_size: Some(1),
    };
    let Ok(mut reader) = host.query_usage_statistics(query).await else {
        return stats;
    };
    if let Ok(Some(batch)) = reader.next_batch().await {
        for item in batch.items {
            if let UsageReadItem::Statistics(row) = item
                && row.group.is_none()
            {
                let m = &row.metrics;
                let get = |k: UsageMetric| m.values.get(&k).map_or(0, |c| c.get());
                stats.available = true;
                stats.requests = get(UsageMetric::RequestCount);
                stats.succeeded = get(UsageMetric::SuccessCount);
                stats.failed = get(UsageMetric::FailureCount);
                stats.cancelled = get(UsageMetric::CancelledCount);
                stats.incomplete = get(UsageMetric::IncompleteCount);
                stats.input_tokens = get(UsageMetric::InputTokens);
                stats.output_tokens = get(UsageMetric::OutputTokens);
                stats.cached_tokens = get(UsageMetric::CachedInputTokens);
                stats.cache_write_tokens = get(UsageMetric::CacheWriteInputTokens);
                let total = get(UsageMetric::TotalTokens);
                stats.total_tokens = if total > 0 {
                    total
                } else {
                    stats.input_tokens.saturating_add(stats.output_tokens)
                };
                stats.usd = m
                    .costs
                    .iter()
                    .filter(|c| c.currency.eq_ignore_ascii_case("USD"))
                    .filter_map(|c| c.amount.parse::<f64>().ok())
                    .filter(|v| v.is_finite())
                    .sum::<f64>()
                    .max(0.0);
                break;
            }
        }
    }
    let _ = reader.close().await;
    stats
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyHealthCell {
    pub date: String,
    pub label: String,
    pub plan_type: String,
    pub status: String,
    pub normal_runs: u32,
    pub degraded_runs: u32,
    pub usd: f64,
    pub requests: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MainlineSegment {
    pub state: RunState,
    pub start: u64,
    pub end: Option<u64>,
    pub last: u64,
    pub rounds: u32,
    pub blips: u32,
    pub absorbed_jitters: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanStageSummary {
    pub plan: String,
    pub at: u64,
    pub end: Option<u64>,
    pub duration_ms: u64,
    pub output_usd: f64,
    pub source: String,
    pub note: String,
    pub is_current: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorBreakdown {
    pub e401: u64,
    pub e403: u64,
    pub e429: u64,
    pub e503: u64,
    pub e5xx: u64,
    pub other: u64,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RangeStatsView {
    pub range: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub usd: f64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_tokens: u64,
    pub cache_write_tokens: u64,
    pub total_tokens: u64,
    pub cache_hit_rate: Option<f64>,
    pub requests: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub effective_success_rate: Option<f64>,
    pub total_success_rate: Option<f64>,
    pub avg_ttft_ms: Option<u64>,
    pub avg_latency_ms: Option<u64>,
    pub errors: ErrorBreakdown,
    pub source: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelatedProfileSummary {
    pub id: String,
    pub account_name: String,
    pub stage: LifecycleStage,
    pub archive_reason: String,
    pub current_plan: String,
    pub survival_days: f64,
    pub total_usd: f64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LifecycleDetailRequest {
    pub id: String,
    #[serde(default)]
    pub range: Option<String>,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
    #[serde(default)]
    pub refresh_cycles: bool,
}

/// Merges `< 1h` short jitter segments into neighbors for clean mainline view.
pub fn merge_mainline_segments(raw: &[TimelineSegment], now_ms: u64) -> Vec<MainlineSegment> {
    let mut out: Vec<MainlineSegment> = raw
        .iter()
        .map(|s| MainlineSegment {
            state: s.state,
            start: s.start,
            end: s.end,
            last: s.last,
            rounds: s.rounds,
            blips: s.blips,
            absorbed_jitters: 0,
        })
        .collect();
    if out.len() <= 1 {
        return out;
    }
    let mut i = 0;
    while i < out.len() {
        let is_last = i + 1 == out.len();
        let dur = out[i]
            .end
            .unwrap_or_else(|| now_ms.max(out[i].last))
            .saturating_sub(out[i].start);
        if !is_last && i > 0 && dur < HOUR_MS && out[i - 1].state == out[i + 1].state {
            let jitter = out.remove(i);
            let right = out.remove(i);
            let left = &mut out[i - 1];
            left.end = right.end;
            left.last = right.last;
            left.rounds = left
                .rounds
                .saturating_add(jitter.rounds)
                .saturating_add(right.rounds);
            left.blips = left
                .blips
                .saturating_add(jitter.blips)
                .saturating_add(right.blips);
            left.absorbed_jitters = left
                .absorbed_jitters
                .saturating_add(1)
                .saturating_add(jitter.absorbed_jitters)
                .saturating_add(right.absorbed_jitters);
            continue;
        }
        i += 1;
    }
    out
}

pub fn build_daily_health(profile: &LifecycleProfile, now_ms: u64) -> Vec<DailyHealthCell> {
    let end_ms = if profile.stage == LifecycleStage::Archived {
        profile
            .archived_at
            .unwrap_or(profile.last_seen_at)
            .max(profile.first_seen_at)
    } else {
        now_ms.max(profile.first_seen_at)
    };
    let end_date = naive_date_shanghai(end_ms);
    let mut start_date = naive_date_shanghai(profile.first_seen_at);
    if let Some(first_seg) = profile.segments.first() {
        start_date = start_date.min(naive_date_shanghai(first_seg.start));
    }
    if let Some(first_day) = profile
        .daily_stats
        .keys()
        .next()
        .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
    {
        start_date = start_date.min(first_day);
    }
    // Cap dual-track calendar to at most 45 recent days for clean readability.
    let min_start = end_date - Duration::days(44);
    if start_date < min_start {
        start_date = min_start;
    }
    if start_date > end_date {
        start_date = end_date;
    }

    let mut cells = Vec::new();
    let mut cur = start_date;
    while cur <= end_date {
        let key = cur.format("%Y-%m-%d").to_string();
        let label = cur.format("%m-%d").to_string();
        let st = profile.daily_stats.get(&key);
        let mut normal_runs = st.map_or(0, |d| d.probe_normal);
        let mut degraded_runs = st.map_or(0, |d| d.probe_degraded);
        // Fallback to segment overlap when daily probe counts haven't been backfilled yet.
        if normal_runs == 0 && degraded_runs == 0 && !profile.segments.is_empty() {
            let day_start = shanghai_midnight_ms(cur).unwrap_or(0).max(0) as u64;
            let day_end = shanghai_midnight_ms(cur + Duration::days(1))
                .unwrap_or(i64::MAX)
                .max(0) as u64;
            for seg in &profile.segments {
                let seg_end = seg.end.unwrap_or(end_ms);
                if seg.start < day_end && seg_end > day_start {
                    match seg.state {
                        RunState::Normal => normal_runs += 1,
                        RunState::Degraded => degraded_runs += 1,
                    }
                }
            }
        }
        let status = match (normal_runs, degraded_runs) {
            (0, 0) => "none",
            (_, 0) => "normal",
            (0, _) => "degraded",
            (n, d) if d >= n => "degraded",
            _ => "mixed",
        };
        let plan_type = st
            .filter(|d| !d.plan.is_empty())
            .map(|d| d.plan.clone())
            .unwrap_or_else(|| profile.plan_on_date(cur));
        cells.push(DailyHealthCell {
            date: key,
            label,
            plan_type,
            status: status.into(),
            normal_runs,
            degraded_runs,
            usd: st.map_or(0.0, |d| d.usd),
            requests: st.map_or(0, |d| d.requests),
        });
        cur += Duration::days(1);
    }
    cells
}

pub fn build_plan_journey(profile: &LifecycleProfile, now_ms: u64) -> Vec<PlanStageSummary> {
    let end_anchor = if profile.stage == LifecycleStage::Archived {
        profile
            .archived_at
            .unwrap_or(profile.last_seen_at)
            .max(profile.first_seen_at)
    } else {
        now_ms.max(profile.first_seen_at)
    };
    let steps = if !profile.plan_history.is_empty() {
        profile.plan_history.clone()
    } else if !profile.current_plan.is_empty() && profile.current_plan != "unknown" {
        vec![PlanStep {
            plan: profile.current_plan.clone(),
            at: profile.first_seen_at,
            source: "auto".into(),
            note: String::new(),
        }]
    } else {
        Vec::new()
    };
    let len = steps.len();
    steps
        .into_iter()
        .enumerate()
        .map(|(i, step)| {
            let next_at = if i + 1 < len {
                Some(profile.plan_history.get(i + 1).map_or(end_anchor, |n| n.at))
            } else if profile.stage == LifecycleStage::Archived {
                profile.archived_at
            } else {
                None
            };
            let stage_end = next_at.unwrap_or(end_anchor).max(step.at);
            let (mut output_usd, _, _, _, _) =
                sum_daily_in_window(&profile.daily_stats, step.at, stage_end);
            if len == 1 && profile.output.total_usd() > output_usd {
                output_usd = profile.output.total_usd();
            }
            PlanStageSummary {
                plan: step.plan,
                at: step.at,
                end: next_at,
                duration_ms: stage_end.saturating_sub(step.at),
                output_usd,
                source: step.source,
                note: step.note,
                is_current: i + 1 == len && profile.stage == LifecycleStage::Active,
            }
        })
        .collect()
}

pub fn resolve_range_window(
    profile: &LifecycleProfile,
    range: &str,
    custom_start: Option<u64>,
    custom_end: Option<u64>,
    now_ms: u64,
) -> (String, u64, u64) {
    let today = naive_date_shanghai(now_ms);
    let today_start = shanghai_midnight_ms(today).unwrap_or(0).max(0) as u64;
    match range {
        "today" => ("today".into(), today_start, now_ms),
        "7d" => (
            "7d".into(),
            shanghai_midnight_ms(today - Duration::days(6))
                .unwrap_or(0)
                .max(0) as u64,
            now_ms,
        ),
        "30d" => (
            "30d".into(),
            shanghai_midnight_ms(today - Duration::days(29))
                .unwrap_or(0)
                .max(0) as u64,
            now_ms,
        ),
        "custom" => {
            let s = custom_start.unwrap_or(profile.first_seen_at);
            let e = custom_end.unwrap_or(now_ms).max(s);
            ("custom".into(), s, e)
        }
        _ => ("all".into(), profile.first_seen_at.min(now_ms), now_ms),
    }
}

pub fn build_range_stats(
    profile: &LifecycleProfile,
    range: &str,
    start_ms: u64,
    end_ms: u64,
    cpr: &AccountUsageWindow,
) -> RangeStatsView {
    let start_key = date_key_shanghai(start_ms);
    let end_key = date_key_shanghai(end_ms.saturating_sub(1).max(start_ms));
    let mut local = DailyLifecycleStat::default();
    for (day, st) in &profile.daily_stats {
        if range == "all"
            || (day.as_str() >= start_key.as_str() && day.as_str() <= end_key.as_str())
        {
            local.usd += st.usd;
            local.input_tokens = local.input_tokens.saturating_add(st.input_tokens);
            local.output_tokens = local.output_tokens.saturating_add(st.output_tokens);
            local.cached_tokens = local.cached_tokens.saturating_add(st.cached_tokens);
            local.cache_write_tokens = local
                .cache_write_tokens
                .saturating_add(st.cache_write_tokens);
            local.total_tokens = local.total_tokens.saturating_add(st.total_tokens);
            local.requests = local.requests.saturating_add(st.requests);
            local.succeeded = local.succeeded.saturating_add(st.succeeded);
            local.failed = local.failed.saturating_add(st.failed);
            local.cancelled = local.cancelled.saturating_add(st.cancelled);
            local.err_401 = local.err_401.saturating_add(st.err_401);
            local.err_403 = local.err_403.saturating_add(st.err_403);
            local.err_429 = local.err_429.saturating_add(st.err_429);
            local.err_503 = local.err_503.saturating_add(st.err_503);
            local.err_5xx = local.err_5xx.saturating_add(st.err_5xx);
            local.err_other = local.err_other.saturating_add(st.err_other);
            local.ttft_ms_sum = local.ttft_ms_sum.saturating_add(st.ttft_ms_sum);
            local.ttft_samples = local.ttft_samples.saturating_add(st.ttft_samples);
            local.latency_ms_sum = local.latency_ms_sum.saturating_add(st.latency_ms_sum);
            local.latency_samples = local.latency_samples.saturating_add(st.latency_samples);
            local.decode_ms_sum = local.decode_ms_sum.saturating_add(st.decode_ms_sum);
            local.decode_output_tokens = local
                .decode_output_tokens
                .saturating_add(st.decode_output_tokens);
        }
    }

    let migrated_usd = if range == "all" {
        profile.output.migrated_usd
    } else {
        0.0
    };
    let migrated_tokens = if range == "all" {
        profile.output.migrated_tokens
    } else {
        0
    };
    let migrated_requests = if range == "all" {
        profile.output.migrated_requests
    } else {
        0
    };

    let (
        usd,
        input_tokens,
        output_tokens,
        cached_tokens,
        cache_write_tokens,
        total_tokens,
        requests,
        succeeded,
        failed,
        cancelled,
        source,
    ) = if cpr.available {
        let mut u = cpr.usd.max(local.usd) + migrated_usd;
        let mut tot = cpr.total_tokens.max(local.total_tokens) + migrated_tokens;
        let mut req = cpr.requests.max(local.requests) + migrated_requests;
        if range == "all" {
            u = u.max(profile.output.total_usd());
            tot = tot.max(profile.output.total_tokens());
            req = req.max(profile.output.total_requests());
        }
        (
            u,
            cpr.input_tokens.max(local.input_tokens),
            cpr.output_tokens.max(local.output_tokens),
            cpr.cached_tokens.max(local.cached_tokens),
            cpr.cache_write_tokens.max(local.cache_write_tokens),
            tot,
            req,
            cpr.succeeded.max(local.succeeded),
            cpr.failed.max(local.failed),
            cpr.cancelled.max(local.cancelled),
            if migrated_usd > 0.0 || local.requests > 0 {
                "merged".into()
            } else {
                "cpr".into()
            },
        )
    } else {
        let mut u = local.usd + migrated_usd;
        let mut tot = local.total_tokens + migrated_tokens;
        let mut req = local.requests + migrated_requests;
        if range == "all" {
            u = u.max(profile.output.total_usd());
            tot = tot.max(profile.output.total_tokens());
            req = req.max(profile.output.total_requests());
        }
        (
            u,
            local.input_tokens,
            local.output_tokens,
            local.cached_tokens,
            local.cache_write_tokens,
            tot,
            req,
            local.succeeded,
            local.failed,
            local.cancelled,
            "local".into(),
        )
    };

    let cache_denom = input_tokens.max(cached_tokens);
    let cache_hit_rate =
        (cache_denom > 0).then(|| (cached_tokens as f64) * 100.0 / (cache_denom as f64));
    let total_success_rate = (requests > 0).then(|| (succeeded as f64) * 100.0 / (requests as f64));
    let eff_denom = requests.saturating_sub(local.err_429);
    let effective_success_rate =
        (eff_denom > 0).then(|| ((succeeded as f64) * 100.0 / (eff_denom as f64)).min(100.0));
    let avg_ttft_ms = (local.ttft_samples > 0).then(|| local.ttft_ms_sum / local.ttft_samples);
    let avg_latency_ms =
        (local.latency_samples > 0).then(|| local.latency_ms_sum / local.latency_samples);

    RangeStatsView {
        range: range.to_owned(),
        start_ms,
        end_ms,
        usd,
        input_tokens,
        output_tokens,
        cached_tokens,
        cache_write_tokens,
        total_tokens,
        cache_hit_rate,
        requests,
        succeeded,
        failed,
        cancelled,
        effective_success_rate,
        total_success_rate,
        avg_ttft_ms,
        avg_latency_ms,
        errors: ErrorBreakdown {
            e401: local.err_401,
            e403: local.err_403,
            e429: local.err_429,
            e503: local.err_503,
            e5xx: local.err_5xx,
            other: local.err_other,
        },
        source,
    }
}

#[derive(Clone, Default, Debug)]
pub struct PendingDayUsage {
    pub stat: DailyLifecycleStat,
    pub first_at: u64,
    pub last_at: u64,
}

/// Lock-light in-memory buffer for `observer` `RequestCompleted` events,
/// periodically flushed to `LifecycleStore` during maintenance or reads.
#[derive(Default)]
pub struct UsageAccumulator {
    pending: Mutex<BTreeMap<String, BTreeMap<String, PendingDayUsage>>>,
}

impl UsageAccumulator {
    pub fn record(&self, event: &RequestCompleted) {
        let Some(account_id) = event.account_id.as_deref().filter(|s| !s.is_empty()) else {
            return;
        };
        let ts = event.completed_at_ms;
        let day = date_key_shanghai(ts);
        let usd = event
            .usage
            .cost
            .as_ref()
            .and_then(|c| c.total.as_ref())
            .filter(|m| m.currency.eq_ignore_ascii_case("USD"))
            .and_then(|m| m.amount.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0);

        let mut map = self.pending.lock().unwrap();
        let per_account = map.entry(account_id.to_owned()).or_default();
        let entry = per_account.entry(day).or_insert_with(|| PendingDayUsage {
            stat: DailyLifecycleStat::default(),
            first_at: ts,
            last_at: ts,
        });
        entry.first_at = entry.first_at.min(ts);
        entry.last_at = entry.last_at.max(ts);
        let st = &mut entry.stat;
        st.requests = st.requests.saturating_add(1);
        match event.terminal.outcome {
            RequestOutcome::Succeeded => {
                st.succeeded = st.succeeded.saturating_add(1);
                st.usd += usd;
                st.input_tokens = st
                    .input_tokens
                    .saturating_add(event.usage.input_tokens.unwrap_or(0));
                st.output_tokens = st
                    .output_tokens
                    .saturating_add(event.usage.output_tokens.unwrap_or(0));
                st.cached_tokens = st
                    .cached_tokens
                    .saturating_add(event.usage.cached_tokens.unwrap_or(0));
                st.cache_write_tokens = st
                    .cache_write_tokens
                    .saturating_add(event.usage.cache_write_tokens.unwrap_or(0));
                st.total_tokens = st
                    .total_tokens
                    .saturating_add(event.usage.total_tokens.unwrap_or(0));
            }
            RequestOutcome::Cancelled => {
                st.cancelled = st.cancelled.saturating_add(1);
            }
            RequestOutcome::Failed | RequestOutcome::Incomplete | RequestOutcome::Rejected => {
                st.failed = st.failed.saturating_add(1);
                let code = event
                    .usage
                    .failure
                    .as_ref()
                    .and_then(|f| f.upstream_status_code.or(f.client_status_code))
                    .or(event.terminal.client_status_code)
                    .unwrap_or(0);
                match code {
                    401 => st.err_401 = st.err_401.saturating_add(1),
                    403 => st.err_403 = st.err_403.saturating_add(1),
                    429 => st.err_429 = st.err_429.saturating_add(1),
                    503 | 529 => st.err_503 = st.err_503.saturating_add(1),
                    500..=599 => st.err_5xx = st.err_5xx.saturating_add(1),
                    _ => st.err_other = st.err_other.saturating_add(1),
                }
            }
        }
        if let Some(t) = &event.usage.timings {
            if let Some(ttft) = t.first_token_ms.or(t.first_text_ms).or(t.first_event_ms) {
                st.ttft_ms_sum = st.ttft_ms_sum.saturating_add(ttft);
                st.ttft_samples = st.ttft_samples.saturating_add(1);
            }
            if let Some(lat) = t.latency_ms {
                st.latency_ms_sum = st.latency_ms_sum.saturating_add(lat);
                st.latency_samples = st.latency_samples.saturating_add(1);
            }
            if event.terminal.outcome == RequestOutcome::Succeeded
                && let Some(out) = event.usage.output_tokens.filter(|&v| v > 0)
                && let Some(dec) = crate::metrics::compute_decode_ms(t)
            {
                st.decode_ms_sum = st.decode_ms_sum.saturating_add(dec);
                st.decode_output_tokens = st.decode_output_tokens.saturating_add(out);
            }
        }
    }

    pub fn peek_day(&self, account_id: &str, day: &str) -> Option<DailyLifecycleStat> {
        let map = self.pending.lock().unwrap();
        map.get(account_id)
            .and_then(|days| days.get(day))
            .map(|p| p.stat.clone())
    }

    pub fn take(&self) -> BTreeMap<String, BTreeMap<String, PendingDayUsage>> {
        let mut map = self.pending.lock().unwrap();
        std::mem::take(&mut *map)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BillingCyclePatch {
    pub id: Option<String>,
    pub plan: String,
    #[serde(default)]
    pub region: String,
    pub start_at: u64,
    pub end_at: u64,
    pub cost: Option<f64>,
    #[serde(default = "default_currency")]
    pub cost_currency: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileUpdatePatch {
    pub id: String,
    pub notes: Option<String>,
    pub source_batch: Option<String>,
    pub archive_reason: Option<String>,
    pub billing_region: Option<Option<String>>,
    pub registered_at: Option<Option<u64>>,
    pub monthly_cost: Option<Option<f64>>,
    pub monthly_cost_currency: Option<String>,
    pub subscription_expires_at: Option<Option<String>>,
    pub stage: Option<LifecycleStage>,
    pub add_plan_step: Option<ManualPlanStep>,
    pub replace_plan_history: Option<Vec<ManualPlanStep>>,
    pub upsert_cycle: Option<BillingCyclePatch>,
    pub delete_cycle_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualPlanStep {
    pub plan: String,
    pub at: Option<u64>,
    #[serde(default)]
    pub note: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationBundle {
    pub format: String,
    pub version: u32,
    #[serde(default)]
    pub probe_cases: Vec<ProbeCase>,
    #[serde(default)]
    pub accounts: Vec<MigratedAccount>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MigratedAccount {
    pub legacy_id: Option<String>,
    pub upstream_account_id: Option<String>,
    pub email: Option<String>,
    pub account_name: String,
    pub current_plan: Option<String>,
    pub stage: Option<LifecycleStage>,
    pub archive_reason: Option<String>,
    pub source_batch: Option<String>,
    pub notes: Option<String>,
    pub billing_region: Option<String>,
    pub monthly_cost: Option<f64>,
    pub monthly_cost_currency: Option<String>,
    pub subscription_expires_at: Option<String>,
    pub subscription_will_renew: Option<bool>,
    pub first_seen_at: Option<u64>,
    pub archived_at: Option<u64>,
    pub plan_history: Vec<PlanStep>,
    pub segments: Vec<TimelineSegment>,
    pub migrated_usd: f64,
    pub migrated_tokens: u64,
    pub migrated_requests: u64,
    pub timeline_runs: Vec<TimelineRun>,
    pub bars: BTreeMap<String, Vec<ProbeBar>>,
    pub bar_names: BTreeMap<String, String>,
    pub events: Vec<LifecycleEvent>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconcileStats {
    pub total: usize,
    pub active: usize,
    pub archived: usize,
    pub newly_archived: usize,
    pub restored_active: usize,
    pub merged_duplicates: usize,
    pub created_active: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FullSnapshot {
    pub format: String,
    pub version: u32,
    pub exported_at: u64,
    pub config: Config,
    pub health: BTreeMap<String, AccountHealthRecord>,
    pub lifecycle: BTreeMap<String, LifecycleProfile>,
}

#[derive(Default, Serialize, Deserialize)]
struct LifecycleIndex {
    shards: BTreeSet<usize>,
}

#[derive(Default)]
struct ShardBucket {
    entries: BTreeMap<String, LifecycleProfile>,
    version: Option<u64>,
    dirty: bool,
}

pub struct LifecycleStore {
    index: LifecycleIndex,
    index_version: Option<u64>,
    index_dirty: bool,
    shards: Vec<ShardBucket>,
    loaded: bool,
}

impl Default for LifecycleStore {
    fn default() -> Self {
        Self {
            index: LifecycleIndex::default(),
            index_version: None,
            index_dirty: false,
            shards: (0..SHARDS).map(|_| ShardBucket::default()).collect(),
            loaded: false,
        }
    }
}

impl LifecycleStore {
    pub fn invalidate(&mut self) {
        self.loaded = false;
    }

    pub async fn load(&mut self, host: &HostClient) -> Result<(), PluginFault> {
        if self.loaded {
            return Ok(());
        }
        self.index = LifecycleIndex::default();
        self.index_version = None;
        self.index_dirty = false;
        for bucket in &mut self.shards {
            bucket.entries.clear();
            bucket.version = None;
            bucket.dirty = false;
        }
        if let Some(record) = host::state_get(host, "lifecycle", INDEX_KEY).await? {
            self.index =
                serde_json::from_value(record.value).map_err(|_| fault("生命周期索引格式错误"))?;
            self.index_version = Some(record.version);
        }
        for &shard in &self.index.shards {
            if shard >= SHARDS {
                continue;
            }
            if let Some(record) =
                host::state_get(host, "lifecycle", &format!("shard-{shard}")).await?
            {
                let bucket = &mut self.shards[shard];
                bucket.entries = serde_json::from_value(record.value)
                    .map_err(|_| fault("生命周期分片格式错误"))?;
                bucket.version = Some(record.version);
            }
        }
        self.loaded = true;
        Ok(())
    }

    pub fn profile_of(&self, id: &str) -> Option<&LifecycleProfile> {
        let shard = shard_of(id);
        self.shards[shard].entries.get(id)
    }

    fn find_key_by_identity(
        &self,
        cpr_id: Option<&str>,
        upstream_id: Option<&str>,
        email: Option<&str>,
    ) -> Option<String> {
        let email_norm = email
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let upstream_norm = upstream_id.map(str::trim).filter(|s| !s.is_empty());
        if let Some(cid) = cpr_id {
            let shard = shard_of(cid);
            if self.shards[shard].entries.contains_key(cid) {
                return Some(cid.to_owned());
            }
            for bucket in &self.shards {
                if let Some((k, _)) = bucket
                    .entries
                    .iter()
                    .find(|(_, p)| p.cpr_account_id.as_deref() == Some(cid))
                {
                    return Some(k.clone());
                }
            }
        }
        if let Some(uid) = upstream_norm {
            for bucket in &self.shards {
                if let Some((k, _)) = bucket
                    .entries
                    .iter()
                    .find(|(_, p)| p.upstream_account_id.as_deref() == Some(uid))
                {
                    return Some(k.clone());
                }
            }
        }
        if let Some(em) = email_norm.as_deref() {
            for bucket in &self.shards {
                if let Some((k, _)) = bucket.entries.iter().find(|(_, p)| {
                    p.email
                        .as_deref()
                        .is_some_and(|e| e.trim().eq_ignore_ascii_case(em))
                }) {
                    return Some(k.clone());
                }
            }
        }
        None
    }

    pub async fn flush_usage(
        &mut self,
        host: &HostClient,
        deltas: BTreeMap<String, BTreeMap<String, PendingDayUsage>>,
        now_ms: u64,
    ) -> Result<(), PluginFault> {
        if deltas.is_empty() {
            return Ok(());
        }
        self.load(host).await?;
        for (cpr_id, days) in deltas {
            let key = self
                .find_key_by_identity(Some(&cpr_id), None, None)
                .unwrap_or_else(|| cpr_id.clone());
            let shard = shard_of(&key);
            let bucket = &mut self.shards[shard];
            let profile = bucket.entries.entry(key.clone()).or_insert_with(|| {
                let mut p = LifecycleProfile {
                    id: key.clone(),
                    cpr_account_id: Some(cpr_id.clone()),
                    account_name: cpr_id.clone(),
                    provider: "openai".into(),
                    stage: LifecycleStage::Active,
                    current_plan: "unknown".into(),
                    first_seen_at: now_ms,
                    last_seen_at: now_ms,
                    monthly_cost_currency: default_currency(),
                    ..Default::default()
                };
                p.push_event(now_ms, "discovered", "首次接入观测", "");
                p
            });
            for (day, delta) in days {
                let st = &delta.stat;
                profile.output.observed_usd += st.usd;
                profile.output.observed_tokens = profile
                    .output
                    .observed_tokens
                    .saturating_add(st.total_tokens);
                profile.output.observed_requests = profile
                    .output
                    .observed_requests
                    .saturating_add(st.succeeded);
                profile.first_used_at = Some(
                    profile
                        .first_used_at
                        .map_or(delta.first_at, |p| p.min(delta.first_at)),
                );
                profile.last_used_at = Some(
                    profile
                        .last_used_at
                        .map_or(delta.last_at, |p| p.max(delta.last_at)),
                );
                let plan_now = profile.current_plan.clone();
                let dst = profile.daily_stats.entry(day).or_default();
                dst.usd += st.usd;
                dst.input_tokens = dst.input_tokens.saturating_add(st.input_tokens);
                dst.output_tokens = dst.output_tokens.saturating_add(st.output_tokens);
                dst.cached_tokens = dst.cached_tokens.saturating_add(st.cached_tokens);
                dst.cache_write_tokens =
                    dst.cache_write_tokens.saturating_add(st.cache_write_tokens);
                dst.total_tokens = dst.total_tokens.saturating_add(st.total_tokens);
                dst.requests = dst.requests.saturating_add(st.requests);
                dst.succeeded = dst.succeeded.saturating_add(st.succeeded);
                dst.failed = dst.failed.saturating_add(st.failed);
                dst.cancelled = dst.cancelled.saturating_add(st.cancelled);
                dst.err_401 = dst.err_401.saturating_add(st.err_401);
                dst.err_403 = dst.err_403.saturating_add(st.err_403);
                dst.err_429 = dst.err_429.saturating_add(st.err_429);
                dst.err_503 = dst.err_503.saturating_add(st.err_503);
                dst.err_5xx = dst.err_5xx.saturating_add(st.err_5xx);
                dst.err_other = dst.err_other.saturating_add(st.err_other);
                dst.ttft_ms_sum = dst.ttft_ms_sum.saturating_add(st.ttft_ms_sum);
                dst.ttft_samples = dst.ttft_samples.saturating_add(st.ttft_samples);
                dst.latency_ms_sum = dst.latency_ms_sum.saturating_add(st.latency_ms_sum);
                dst.latency_samples = dst.latency_samples.saturating_add(st.latency_samples);
                dst.decode_ms_sum = dst.decode_ms_sum.saturating_add(st.decode_ms_sum);
                dst.decode_output_tokens = dst
                    .decode_output_tokens
                    .saturating_add(st.decode_output_tokens);
                if dst.plan.is_empty() && !plan_now.is_empty() && plan_now != "unknown" {
                    dst.plan = plan_now;
                }
            }
            profile.trim_daily_stats(MAX_DAILY_STATS);
            profile.ensure_billing_cycles(now_ms);
            profile.last_seen_at = profile.last_seen_at.max(now_ms);
            bucket.dirty = true;
            if self.index.shards.insert(shard) {
                self.index_dirty = true;
            }
        }
        self.save_dirty(host).await
    }

    /// Hydrates today's persisted + pending TPS & error-rate onto accounts that do
    /// not yet have live 1-hour in-memory observer samples (e.g. right after restart).
    pub fn enrich_today_perf_fallback(
        &self,
        accounts: &mut [Account],
        usage_acc: &UsageAccumulator,
        now_ms: u64,
    ) {
        let today = date_key_shanghai(now_ms);
        let mut by_cpr_id: BTreeMap<&str, &DailyLifecycleStat> = BTreeMap::new();
        for bucket in &self.shards {
            for profile in bucket.entries.values() {
                if let Some(cid) = profile.cpr_account_id.as_deref()
                    && let Some(st) = profile.daily_stats.get(&today)
                {
                    by_cpr_id.insert(cid, st);
                }
            }
        }
        for acct in accounts.iter_mut() {
            if acct.stats_requests.unwrap_or(0) > 0 || acct.avg_tps.is_some() {
                continue;
            }
            let persisted = by_cpr_id.get(acct.id.as_str()).copied();
            let pending = usage_acc.peek_day(&acct.id, &today);
            if persisted.is_none() && pending.is_none() {
                continue;
            }
            let mut succeeded = 0u64;
            let mut failed = 0u64;
            let mut decode_tokens = 0u64;
            let mut decode_ms = 0u64;
            let mut fallback_out = 0u64;
            let mut fallback_lat = 0u64;
            let mut fallback_ttft = 0u64;
            for st in persisted.into_iter().chain(pending.as_ref()) {
                succeeded = succeeded.saturating_add(st.succeeded);
                failed = failed.saturating_add(st.failed);
                decode_tokens = decode_tokens.saturating_add(st.decode_output_tokens);
                decode_ms = decode_ms.saturating_add(st.decode_ms_sum);
                fallback_out = fallback_out.saturating_add(st.output_tokens);
                fallback_lat = fallback_lat.saturating_add(st.latency_ms_sum);
                fallback_ttft = fallback_ttft.saturating_add(st.ttft_ms_sum);
            }
            let eligible = succeeded.saturating_add(failed);
            let avg_tps = if decode_tokens > 0 && decode_ms > 0 {
                Some(((decode_tokens as f64) * 1000.0 / (decode_ms as f64) * 10.0).round() / 10.0)
            } else if fallback_out > 0 && fallback_lat > 0 {
                let est_ms = fallback_lat
                    .saturating_sub(fallback_ttft)
                    .max(fallback_lat / 2)
                    .max(1);
                Some(((fallback_out as f64) * 1000.0 / (est_ms as f64) * 10.0).round() / 10.0)
            } else {
                None
            };
            let error_rate = if eligible > 0 {
                Some(((failed as f64) * 100.0 / (eligible as f64) * 10.0).round() / 10.0)
            } else {
                None
            };
            if eligible > 0 || avg_tps.is_some() {
                acct.avg_tps = avg_tps;
                acct.error_rate = error_rate;
                acct.stats_requests = Some(eligible.min(u32::MAX as u64) as u32);
                acct.stats_failed = Some(failed.min(u32::MAX as u64) as u32);
                acct.stats_window = Some("today".into());
            }
        }
    }

    fn find_duplicate_keys_for_account(
        &self,
        canonical_key: &str,
        cpr_id: &str,
        upstream_id: Option<&str>,
        email: Option<&str>,
    ) -> Vec<String> {
        let email_norm = email
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let upstream_norm = upstream_id.map(str::trim).filter(|s| !s.is_empty());
        let mut dups = Vec::new();
        for bucket in &self.shards {
            for (k, p) in &bucket.entries {
                if k == canonical_key {
                    continue;
                }
                let matches_cpr = p.cpr_account_id.as_deref() == Some(cpr_id);
                let matches_upstream = upstream_norm.is_some()
                    && p.upstream_account_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        == upstream_norm;
                let matches_email = email_norm.as_deref().is_some_and(|em| {
                    p.email
                        .as_deref()
                        .is_some_and(|e| e.trim().eq_ignore_ascii_case(em))
                }) && match (
                    upstream_norm,
                    p.upstream_account_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty()),
                ) {
                    (Some(a), Some(b)) => a == b,
                    _ => true,
                };
                if matches_cpr || matches_upstream || matches_email {
                    dups.push(k.clone());
                }
            }
        }
        dups
    }

    fn take_profile(&mut self, key: &str) -> Option<LifecycleProfile> {
        let shard = shard_of(key);
        let bucket = &mut self.shards[shard];
        let removed = bucket.entries.remove(key);
        if removed.is_some() {
            bucket.dirty = true;
            if self.index.shards.insert(shard) {
                self.index_dirty = true;
            }
        }
        removed
    }

    pub fn reconcile_in_memory(
        &mut self,
        accounts: &[Account],
        health: &HealthStore,
        timeline_cfg: &TimelineConfig,
        now_ms: u64,
    ) -> ReconcileStats {
        let mut stats = ReconcileStats::default();
        let mut active_keys = BTreeSet::new();

        for acct in accounts.iter().filter(|a| a.supported) {
            let key = self
                .find_key_by_identity(
                    Some(&acct.id),
                    acct.upstream_account_id.as_deref(),
                    acct.email.as_deref(),
                )
                .unwrap_or_else(|| acct.id.clone());
            let dup_keys = self.find_duplicate_keys_for_account(
                &key,
                &acct.id,
                acct.upstream_account_id.as_deref(),
                acct.email.as_deref(),
            );
            let mut dups = Vec::with_capacity(dup_keys.len());
            for dk in dup_keys {
                if let Some(d) = self.take_profile(&dk) {
                    dups.push(d);
                }
            }

            active_keys.insert(key.clone());
            let shard = shard_of(&key);
            let bucket = &mut self.shards[shard];
            let existed = bucket.entries.contains_key(&key);
            if !existed {
                stats.created_active += 1;
            }
            let profile = bucket.entries.entry(key.clone()).or_insert_with(|| {
                let mut p = LifecycleProfile {
                    id: key.clone(),
                    cpr_account_id: Some(acct.id.clone()),
                    upstream_account_id: acct.upstream_account_id.clone(),
                    email: acct.email.clone(),
                    account_name: acct.name.clone(),
                    provider: acct.provider.clone(),
                    stage: LifecycleStage::Active,
                    current_plan: String::new(),
                    first_seen_at: now_ms,
                    last_seen_at: now_ms,
                    monthly_cost_currency: default_currency(),
                    ..Default::default()
                };
                p.push_event(now_ms, "discovered", "同步进入 CPR 生命周期档案", "");
                p
            });
            let mut changed = !existed;
            for dup in dups {
                merge_profile_into(profile, dup);
                stats.merged_duplicates += 1;
                changed = true;
            }
            if profile.cpr_account_id.as_deref() != Some(acct.id.as_str()) {
                profile.cpr_account_id = Some(acct.id.clone());
                changed = true;
            }
            if acct.upstream_account_id.is_some()
                && profile.upstream_account_id != acct.upstream_account_id
            {
                profile.upstream_account_id = acct.upstream_account_id.clone();
                changed = true;
            }
            if acct.email.is_some() && profile.email != acct.email {
                profile.email = acct.email.clone();
                changed = true;
            }
            if !acct.name.is_empty() && profile.account_name != acct.name {
                profile.account_name = acct.name.clone();
                changed = true;
            }
            let proxy_snap = acct
                .outbound_proxy_name
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_default();
            if profile.snapshot_proxy_name != proxy_snap {
                profile.snapshot_proxy_name = proxy_snap;
                changed = true;
            }
            let grp_snap: Vec<String> = acct.groups.iter().map(|g| g.name.clone()).collect();
            if profile.snapshot_groups != grp_snap {
                profile.snapshot_groups = grp_snap;
                changed = true;
            }
            if profile.stage == LifecycleStage::Archived {
                profile.stage = LifecycleStage::Active;
                profile.archived_at = None;
                if matches!(
                    profile.archive_reason.as_str(),
                    "已从 CPR 删除" | "不在当前 CPR 账户池"
                ) {
                    profile.archive_reason.clear();
                }
                profile.push_event(now_ms, "restored", "账号重新出现在 CPR 中", "");
                stats.restored_active += 1;
                changed = true;
            }
            if profile.record_plan(acct.plan_type.as_deref(), now_ms, "auto", "") {
                changed = true;
            }
            if let Some(usd) = acct.usage_cost_usd
                && usd > profile.output.cpr_usd
            {
                profile.output.cpr_usd = usd;
                changed = true;
            }
            if let Some(toks) = acct.usage_tokens
                && toks > profile.output.cpr_tokens
            {
                profile.output.cpr_tokens = toks;
                changed = true;
            }
            if let Some(reqs) = acct.usage_requests
                && reqs > profile.output.cpr_requests
            {
                profile.output.cpr_requests = reqs;
                changed = true;
            }
            if let Some(hrec) = health.record_of(&acct.id) {
                let (mut segs, _) = project_timeline(&hrec.runs, timeline_cfg);
                if segs.len() > MAX_SEGMENTS {
                    let cut = segs.len() - MAX_SEGMENTS;
                    segs.drain(..cut);
                }
                if !segs.is_empty() && segs != profile.segments {
                    profile.set_segments(segs);
                    changed = true;
                }
                // Snapshot per-day probe counts from health runs so deleted accounts keep full dual-track calendar.
                if !hrec.runs.is_empty() {
                    let mut per_day: BTreeMap<String, (u32, u32)> = BTreeMap::new();
                    for run in &hrec.runs {
                        let d_start = naive_date_shanghai(run.start);
                        let d_end = naive_date_shanghai(run.last.max(run.start));
                        if d_start == d_end {
                            let e = per_day
                                .entry(d_start.format("%Y-%m-%d").to_string())
                                .or_insert((0, 0));
                            match run.state {
                                RunState::Normal => e.0 = e.0.saturating_add(run.count),
                                RunState::Degraded => e.1 = e.1.saturating_add(run.count),
                            }
                        } else {
                            let days = (d_end - d_start).num_days().max(1) as u32 + 1;
                            let per = (run.count / days).max(1);
                            let mut cur = d_start;
                            while cur <= d_end {
                                let e = per_day
                                    .entry(cur.format("%Y-%m-%d").to_string())
                                    .or_insert((0, 0));
                                match run.state {
                                    RunState::Normal => e.0 = e.0.saturating_add(per),
                                    RunState::Degraded => e.1 = e.1.saturating_add(per),
                                }
                                cur += Duration::days(1);
                            }
                        }
                    }
                    for (day, (n, d)) in per_day {
                        let st = profile.daily_stats.entry(day).or_default();
                        if st.probe_normal != n || st.probe_degraded != d {
                            st.probe_normal = st.probe_normal.max(n);
                            st.probe_degraded = st.probe_degraded.max(d);
                            changed = true;
                        }
                        if st.plan.is_empty()
                            && !profile.current_plan.is_empty()
                            && profile.current_plan != "unknown"
                        {
                            st.plan = profile.current_plan.clone();
                        }
                    }
                    profile.trim_daily_stats(MAX_DAILY_STATS);
                }
                // Snapshot most informative 30-bar series.
                if let Some((_, bars)) = hrec.bars.iter().max_by_key(|(_, v)| v.len()) {
                    let slice = if bars.len() > MAX_RECENT_BARS {
                        &bars[bars.len() - MAX_RECENT_BARS..]
                    } else {
                        &bars[..]
                    };
                    if profile.recent_bars != slice {
                        profile.recent_bars = slice.to_vec();
                        changed = true;
                    }
                }
                if let Some(sub) = &hrec.subscription {
                    if sub.expires_at.is_some() && profile.subscription_expires_at != sub.expires_at
                    {
                        profile.subscription_expires_at = sub.expires_at.clone();
                        changed = true;
                    }
                    if sub.billing_period.is_some() && profile.billing_period != sub.billing_period
                    {
                        profile.billing_period = sub.billing_period.clone();
                        changed = true;
                    }
                }
                let effective_region = hrec.region_override.clone().or_else(|| {
                    hrec.subscription
                        .as_ref()
                        .and_then(|s| s.billing_currency.as_deref())
                        .and_then(currency_to_region)
                        .map(str::to_owned)
                });
                if effective_region.is_some() && profile.billing_region != effective_region {
                    profile.billing_region = effective_region;
                    changed = true;
                }
                let effective_renew = hrec
                    .renew_override
                    .or_else(|| hrec.subscription.as_ref().and_then(|s| s.will_renew));
                if effective_renew.is_some() && profile.subscription_will_renew != effective_renew {
                    profile.subscription_will_renew = effective_renew;
                    changed = true;
                }
            }
            if profile.ensure_billing_cycles(now_ms) {
                changed = true;
            }
            if changed {
                profile.last_seen_at = now_ms;
                bucket.dirty = true;
                if self.index.shards.insert(shard) {
                    self.index_dirty = true;
                }
            }
        }

        // Preserve any existing profile whose account still exists in CPR even if non-OpenAI (e.g. Gemini/Antigravity).
        for acct in accounts.iter().filter(|a| !a.supported) {
            if let Some(key) = self.find_key_by_identity(
                Some(&acct.id),
                acct.upstream_account_id.as_deref(),
                acct.email.as_deref(),
            ) {
                active_keys.insert(key);
            }
        }

        // Any profile missing from the live CPR directory is archived permanently — NEVER deleted.
        for (shard_idx, bucket) in self.shards.iter_mut().enumerate() {
            for (key, profile) in &mut bucket.entries {
                if !active_keys.contains(key) {
                    let had_cpr = profile.cpr_account_id.is_some();
                    if profile.stage != LifecycleStage::Archived {
                        profile.stage = LifecycleStage::Archived;
                        profile.cpr_account_id = None;
                        profile.archived_at = profile.archived_at.or(Some(now_ms));
                        if profile.archive_reason.trim().is_empty() {
                            profile.archive_reason = if had_cpr {
                                "已从 CPR 删除"
                            } else {
                                "不在当前 CPR 账户池"
                            }
                            .into();
                        }
                        let reason = profile.archive_reason.clone();
                        profile.push_event(
                            now_ms,
                            "archived",
                            "未在当前 CPR 账户池中，自动永久归档",
                            reason,
                        );
                        stats.newly_archived += 1;
                        bucket.dirty = true;
                        if self.index.shards.insert(shard_idx) {
                            self.index_dirty = true;
                        }
                    } else if had_cpr {
                        profile.cpr_account_id = None;
                        bucket.dirty = true;
                        if self.index.shards.insert(shard_idx) {
                            self.index_dirty = true;
                        }
                    }
                }
            }
        }

        for bucket in &self.shards {
            for p in bucket.entries.values() {
                stats.total += 1;
                if p.stage == LifecycleStage::Active {
                    stats.active += 1;
                } else {
                    stats.archived += 1;
                }
            }
        }
        stats
    }

    pub async fn sync_accounts(
        &mut self,
        host: &HostClient,
        accounts: &[Account],
        health: &HealthStore,
        timeline_cfg: &TimelineConfig,
        now_ms: u64,
    ) -> Result<ReconcileStats, PluginFault> {
        self.load(host).await?;
        let stats = self.reconcile_in_memory(accounts, health, timeline_cfg, now_ms);
        self.save_dirty(host).await?;
        Ok(stats)
    }

    pub fn delete_in_memory(&mut self, ids: &[String]) -> usize {
        let mut seen = BTreeSet::new();
        let mut deleted = 0usize;
        for raw in ids {
            let key = raw.trim();
            if key.is_empty() || !seen.insert(key.to_owned()) {
                continue;
            }
            if self.take_profile(key).is_some() {
                deleted += 1;
            }
        }
        deleted
    }

    pub async fn delete_profiles(
        &mut self,
        host: &HostClient,
        ids: &[String],
    ) -> Result<usize, PluginFault> {
        if ids.is_empty() {
            return Err(fault("请选择要删除的生命周期档案"));
        }
        if ids.len() > 500 {
            return Err(fault("单次最多删除 500 个生命周期档案"));
        }
        self.load(host).await?;
        let deleted = self.delete_in_memory(ids);
        if deleted > 0 {
            self.save_dirty(host).await?;
        }
        Ok(deleted)
    }

    pub fn clear_in_memory(&mut self) -> usize {
        let mut cleared = 0usize;
        for (shard_idx, bucket) in self.shards.iter_mut().enumerate() {
            if !bucket.entries.is_empty() {
                cleared += bucket.entries.len();
                bucket.entries.clear();
                bucket.dirty = true;
                if self.index.shards.insert(shard_idx) {
                    self.index_dirty = true;
                }
            }
        }
        cleared
    }

    pub async fn reset_all(
        &mut self,
        host: &HostClient,
        accounts: &[Account],
        health: &HealthStore,
        timeline_cfg: &TimelineConfig,
        now_ms: u64,
    ) -> Result<(usize, ReconcileStats), PluginFault> {
        self.load(host).await?;
        let cleared = self.clear_in_memory();
        let stats = self.reconcile_in_memory(accounts, health, timeline_cfg, now_ms);
        self.save_dirty(host).await?;
        Ok((cleared, stats))
    }

    /// Immediately snapshots and archives CPR accounts that were just deleted by the user,
    /// preserving all lifetime usage, plan history, and health trajectories.
    pub async fn archive_deleted_accounts(
        &mut self,
        host: &HostClient,
        deleted_accounts: &[Account],
        health: &HealthStore,
        timeline_cfg: &TimelineConfig,
        reason: &str,
        now_ms: u64,
    ) -> Result<(), PluginFault> {
        if deleted_accounts.is_empty() {
            return Ok(());
        }
        self.load(host).await?;
        let clean_reason = reason.trim();
        for acct in deleted_accounts {
            let key = self
                .find_key_by_identity(
                    Some(&acct.id),
                    acct.upstream_account_id.as_deref(),
                    acct.email.as_deref(),
                )
                .unwrap_or_else(|| acct.id.clone());
            let shard = shard_of(&key);
            let bucket = &mut self.shards[shard];
            let profile = bucket
                .entries
                .entry(key.clone())
                .or_insert_with(|| LifecycleProfile {
                    id: key.clone(),
                    cpr_account_id: Some(acct.id.clone()),
                    upstream_account_id: acct.upstream_account_id.clone(),
                    email: acct.email.clone(),
                    account_name: acct.name.clone(),
                    provider: acct.provider.clone(),
                    stage: LifecycleStage::Active,
                    current_plan: String::new(),
                    first_seen_at: now_ms,
                    last_seen_at: now_ms,
                    monthly_cost_currency: default_currency(),
                    ..Default::default()
                });
            if acct.upstream_account_id.is_some() {
                profile.upstream_account_id = acct.upstream_account_id.clone();
            }
            if acct.email.is_some() {
                profile.email = acct.email.clone();
            }
            if !acct.name.is_empty() {
                profile.account_name = acct.name.clone();
            }
            if let Some(proxy) = acct
                .outbound_proxy_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                profile.snapshot_proxy_name = proxy.to_owned();
            }
            if !acct.groups.is_empty() {
                profile.snapshot_groups = acct.groups.iter().map(|g| g.name.clone()).collect();
            }
            profile.record_plan(acct.plan_type.as_deref(), now_ms, "auto", "");
            if let Some(usd) = acct.usage_cost_usd {
                profile.output.cpr_usd = profile.output.cpr_usd.max(usd);
            }
            if let Some(toks) = acct.usage_tokens {
                profile.output.cpr_tokens = profile.output.cpr_tokens.max(toks);
            }
            if let Some(reqs) = acct.usage_requests {
                profile.output.cpr_requests = profile.output.cpr_requests.max(reqs);
            }
            if let Some(hrec) = health.record_of(&acct.id) {
                let (segs, _) = project_timeline(&hrec.runs, timeline_cfg);
                if !segs.is_empty() {
                    profile.set_segments(segs);
                }
                if let Some(sub) = &hrec.subscription
                    && sub.expires_at.is_some()
                {
                    profile.subscription_expires_at = sub.expires_at.clone();
                }
                if let Some(reg) = &hrec.region_override {
                    profile.billing_region = Some(reg.clone());
                }
            }
            profile.cpr_account_id = None;
            profile.stage = LifecycleStage::Archived;
            profile.archived_at = Some(now_ms);
            profile.archive_reason = if !clean_reason.is_empty() {
                clean_reason.to_owned()
            } else if profile.archive_reason.is_empty() {
                "手动从 CPR 删除".into()
            } else {
                profile.archive_reason.clone()
            };
            let ev_reason = profile.archive_reason.clone();
            profile.push_event(now_ms, "archived", "已从 CPR 删除并永久归档", ev_reason);
            profile.last_seen_at = now_ms;
            bucket.dirty = true;
            if self.index.shards.insert(shard) {
                self.index_dirty = true;
            }
        }
        self.save_dirty(host).await
    }

    /// Queries CPR usage statistics for all billing cycles of one profile and persists improvements.
    pub async fn refresh_profile_cycles(
        &mut self,
        host: &HostClient,
        profile_id: &str,
        now_ms: u64,
    ) -> Result<(), PluginFault> {
        self.load(host).await?;
        let Some(p) = self.profile_of(profile_id) else {
            return Ok(());
        };
        let Some(cpr_id) = p.cpr_account_id.clone().filter(|s| !s.is_empty()) else {
            return Ok(());
        };
        let windows: Vec<(String, i64, i64)> = p
            .billing_cycles
            .iter()
            .map(|c| {
                (
                    c.id.clone(),
                    c.start_at as i64,
                    c.end_at.min(now_ms.max(c.start_at)) as i64,
                )
            })
            .collect();
        if windows.is_empty() {
            return Ok(());
        }
        let mut results = Vec::with_capacity(windows.len());
        for (cid, start_ms, end_ms) in windows {
            if end_ms > start_ms {
                let stats = query_account_usage(host, &cpr_id, start_ms, end_ms).await;
                results.push((cid, stats));
            }
        }
        let shard = shard_of(profile_id);
        let bucket = &mut self.shards[shard];
        let mut dirty = false;
        if let Some(profile) = bucket.entries.get_mut(profile_id) {
            for (cid, stats) in results {
                if !stats.available {
                    continue;
                }
                if let Some(c) = profile.billing_cycles.iter_mut().find(|c| c.id == cid) {
                    if stats.usd > c.output_usd + 1e-6 {
                        c.output_usd = stats.usd;
                    }
                    if stats.total_tokens > c.tokens {
                        c.tokens = stats.total_tokens;
                    }
                    if stats.requests > c.requests {
                        c.requests = stats.requests;
                    }
                    if stats.succeeded > c.succeeded_requests {
                        c.succeeded_requests = stats.succeeded;
                    }
                    if stats.failed > c.failed_requests {
                        c.failed_requests = stats.failed;
                    }
                    c.synced_at = Some(now_ms);
                    dirty = true;
                }
            }
        }
        if dirty {
            bucket.dirty = true;
            self.save_dirty(host).await?;
        }
        Ok(())
    }

    /// Refreshes the latest/current billing cycle usage for all active profiles (bounded concurrency).
    pub async fn refresh_active_current_cycles(
        &mut self,
        host: &HostClient,
        now_ms: u64,
    ) -> Result<(), PluginFault> {
        self.load(host).await?;
        let jobs: Vec<(String, String, String, i64, i64)> = self
            .shards
            .iter()
            .flat_map(|b| b.entries.values())
            .filter(|p| p.stage == LifecycleStage::Active)
            .filter_map(|p| {
                let cpr_id = p.cpr_account_id.as_ref().filter(|s| !s.is_empty())?;
                let cycle = p.billing_cycles.last()?;
                let end_ms = cycle.end_at.min(now_ms.max(cycle.start_at)) as i64;
                let start_ms = cycle.start_at as i64;
                (end_ms > start_ms).then(|| {
                    (
                        p.id.clone(),
                        cpr_id.clone(),
                        cycle.id.clone(),
                        start_ms,
                        end_ms,
                    )
                })
            })
            .collect();
        if jobs.is_empty() {
            return Ok(());
        }
        let mut updates = Vec::with_capacity(jobs.len());
        for chunk in jobs.chunks(6) {
            let mut set = tokio::task::JoinSet::new();
            for (pid, cpr_id, cid, start_ms, end_ms) in chunk.iter().cloned() {
                let h = host.clone();
                set.spawn(async move {
                    let st = query_account_usage(&h, &cpr_id, start_ms, end_ms).await;
                    (pid, cid, st)
                });
            }
            while let Some(Ok(item)) = set.join_next().await {
                updates.push(item);
            }
        }
        for (pid, cid, st) in updates {
            if !st.available {
                continue;
            }
            let shard = shard_of(&pid);
            let bucket = &mut self.shards[shard];
            if let Some(profile) = bucket.entries.get_mut(&pid)
                && let Some(c) = profile.billing_cycles.iter_mut().find(|c| c.id == cid)
            {
                c.output_usd = c.output_usd.max(st.usd);
                c.tokens = c.tokens.max(st.total_tokens);
                c.requests = c.requests.max(st.requests);
                c.succeeded_requests = c.succeeded_requests.max(st.succeeded);
                c.failed_requests = c.failed_requests.max(st.failed);
                c.synced_at = Some(now_ms);
                bucket.dirty = true;
            }
        }
        self.save_dirty(host).await
    }

    pub async fn detail(
        &mut self,
        host: &HostClient,
        health: &HealthStore,
        req: LifecycleDetailRequest,
        now_ms: u64,
    ) -> Result<Value, PluginFault> {
        self.load(host).await?;
        let key = self
            .profile_of(&req.id)
            .map(|p| p.id.clone())
            .or_else(|| self.find_key_by_identity(Some(&req.id), None, None))
            .ok_or_else(|| fault("生命周期档案不存在"))?;

        if req.refresh_cycles {
            let _ = self.refresh_profile_cycles(host, &key, now_ms).await;
        }

        let profile = self
            .profile_of(&key)
            .cloned()
            .ok_or_else(|| fault("生命周期档案不存在"))?;
        let range_key = req.range.as_deref().unwrap_or("all");
        let (range_name, start_ms, end_ms) =
            resolve_range_window(&profile, range_key, req.start_ms, req.end_ms, now_ms);
        let cpr_window = if let Some(cpr_id) = profile.cpr_account_id.as_deref() {
            query_account_usage(host, cpr_id, start_ms as i64, end_ms as i64).await
        } else {
            AccountUsageWindow::default()
        };

        let hrec = profile
            .cpr_account_id
            .as_deref()
            .and_then(|cid| health.record_of(cid));
        let view = build_profile_view(&profile, hrec, now_ms);
        let daily_health = build_daily_health(&profile, now_ms);
        let merged_segments = merge_mainline_segments(&profile.segments, now_ms);
        let plan_journey = build_plan_journey(&profile, now_ms);
        let cycles = build_cycle_summaries(&profile.billing_cycles, profile.stage, now_ms);
        let range_stats = build_range_stats(&profile, &range_name, start_ms, end_ms, &cpr_window);

        let email_norm = profile
            .email
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let related_profiles: Vec<RelatedProfileSummary> = if let Some(em) = email_norm.as_deref() {
            self.shards
                .iter()
                .flat_map(|b| b.entries.values())
                .filter(|other| {
                    other.id != profile.id
                        && other
                            .email
                            .as_deref()
                            .is_some_and(|e| e.trim().eq_ignore_ascii_case(em))
                })
                .map(|other| {
                    let ov = build_profile_view(other, None, now_ms);
                    RelatedProfileSummary {
                        id: other.id.clone(),
                        account_name: other.account_name.clone(),
                        stage: other.stage,
                        archive_reason: other.archive_reason.clone(),
                        current_plan: other.current_plan.clone(),
                        survival_days: ov.survival_days,
                        total_usd: ov.total_usd,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };

        Ok(json!({
            "profile": view,
            "dailyHealth": daily_health,
            "mergedSegments": merged_segments,
            "rawSegments": profile.segments,
            "planJourney": plan_journey,
            "cycles": cycles,
            "rangeStats": range_stats,
            "relatedProfiles": related_profiles,
            "cnyPerUsd": DEFAULT_CNY_PER_USD,
        }))
    }

    pub async fn set_subscription_renew(
        &mut self,
        host: &HostClient,
        cpr_account_id: &str,
        will_renew: Option<bool>,
    ) -> Result<(), PluginFault> {
        self.load(host).await?;
        let Some(key) = self.find_key_by_identity(Some(cpr_account_id), None, None) else {
            return Ok(());
        };
        let shard = shard_of(&key);
        let bucket = &mut self.shards[shard];
        if let Some(profile) = bucket.entries.get_mut(&key)
            && profile.subscription_will_renew != will_renew
        {
            profile.subscription_will_renew = will_renew;
            bucket.dirty = true;
            self.save_dirty(host).await?;
        }
        Ok(())
    }

    pub async fn set_billing_regions(
        &mut self,
        host: &HostClient,
        cpr_account_ids: &[String],
        region: Option<String>,
    ) -> Result<(), PluginFault> {
        self.load(host).await?;
        let mut any = false;
        for cid in cpr_account_ids {
            let Some(key) = self.find_key_by_identity(Some(cid), None, None) else {
                continue;
            };
            let shard = shard_of(&key);
            let bucket = &mut self.shards[shard];
            if let Some(profile) = bucket.entries.get_mut(&key) {
                profile.billing_region = region.clone();
                if let Some(last_cycle) = profile.billing_cycles.last_mut()
                    && let Some(reg) = &region
                {
                    last_cycle.region = reg.clone();
                }
                bucket.dirty = true;
                any = true;
            }
        }
        if any {
            self.save_dirty(host).await?;
        }
        Ok(())
    }

    pub async fn record_manual_event(
        &mut self,
        host: &HostClient,
        cpr_account_id: &str,
        kind: &str,
        title: &str,
        detail: &str,
        at: u64,
    ) -> Result<(), PluginFault> {
        self.load(host).await?;
        let key = self
            .find_key_by_identity(Some(cpr_account_id), None, None)
            .unwrap_or_else(|| cpr_account_id.to_owned());
        let shard = shard_of(&key);
        let bucket = &mut self.shards[shard];
        let profile = bucket
            .entries
            .entry(key.clone())
            .or_insert_with(|| LifecycleProfile {
                id: key.clone(),
                cpr_account_id: Some(cpr_account_id.to_owned()),
                account_name: cpr_account_id.to_owned(),
                provider: "openai".into(),
                stage: LifecycleStage::Active,
                current_plan: "unknown".into(),
                first_seen_at: at,
                last_seen_at: at,
                monthly_cost_currency: default_currency(),
                ..Default::default()
            });
        profile.push_event(at, kind, title, detail);
        profile.last_seen_at = profile.last_seen_at.max(at);
        bucket.dirty = true;
        if self.index.shards.insert(shard) {
            self.index_dirty = true;
        }
        self.save_dirty(host).await
    }

    pub async fn record_phase_transition(
        &mut self,
        host: &HostClient,
        cpr_account_id: &str,
        outcome: RecoveryOutcome,
        segments: Vec<TimelineSegment>,
        at: u64,
    ) -> Result<(), PluginFault> {
        self.load(host).await?;
        let key = self
            .find_key_by_identity(Some(cpr_account_id), None, None)
            .unwrap_or_else(|| cpr_account_id.to_owned());
        let shard = shard_of(&key);
        let bucket = &mut self.shards[shard];
        let profile = bucket
            .entries
            .entry(key.clone())
            .or_insert_with(|| LifecycleProfile {
                id: key.clone(),
                cpr_account_id: Some(cpr_account_id.to_owned()),
                account_name: cpr_account_id.to_owned(),
                provider: "openai".into(),
                stage: LifecycleStage::Active,
                current_plan: "unknown".into(),
                first_seen_at: at,
                last_seen_at: at,
                monthly_cost_currency: default_currency(),
                ..Default::default()
            });
        if !segments.is_empty() {
            profile.set_segments(segments);
        }
        match outcome {
            RecoveryOutcome::EnteredDegraded => {
                profile.push_event(at, "degraded", "确认降智，进入降智隔离", "");
            }
            RecoveryOutcome::EnteredRecovering => {
                profile.push_event(at, "recovering", "复测正常，进入复活观察期", "");
            }
            RecoveryOutcome::GraduatedToNormal => {
                profile.push_event(at, "restored", "满观察期正式回归正常", "");
            }
            RecoveryOutcome::RelapsedToDegraded => {
                profile.push_event(at, "degraded", "观察期内复发降智，退回降智隔离", "");
            }
            RecoveryOutcome::Unchanged | RecoveryOutcome::ProgressedRecovering => {}
        }
        profile.last_seen_at = profile.last_seen_at.max(at);
        bucket.dirty = true;
        if self.index.shards.insert(shard) {
            self.index_dirty = true;
        }
        self.save_dirty(host).await
    }

    pub async fn update_profile(
        &mut self,
        host: &HostClient,
        patch: ProfileUpdatePatch,
        now_ms: u64,
    ) -> Result<LifecycleProfileView, PluginFault> {
        self.load(host).await?;
        let shard = shard_of(&patch.id);
        let bucket = &mut self.shards[shard];
        let Some(profile) = bucket.entries.get_mut(&patch.id) else {
            return Err(fault("生命周期档案不存在"));
        };
        if let Some(notes) = patch.notes {
            if notes.len() > 4096 {
                return Err(fault("备注不能超过 4096 字节"));
            }
            profile.notes = notes;
        }
        if let Some(batch) = patch.source_batch {
            if batch.chars().count() > 64 {
                return Err(fault("来源批次不能超过 64 字符"));
            }
            profile.source_batch = batch.trim().to_owned();
        }
        if let Some(reason) = patch.archive_reason {
            if reason.chars().count() > 128 {
                return Err(fault("归档原因不能超过 128 字符"));
            }
            profile.archive_reason = reason.trim().to_owned();
        }
        if let Some(reg_opt) = patch.billing_region {
            let clean = reg_opt
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
            if let Some(r) = &clean
                && r.chars().count() > 20
            {
                return Err(fault("账单地区不能超过 20 字符"));
            }
            profile.billing_region = clean;
        }
        if let Some(reg_at) = patch.registered_at {
            profile.registered_at = reg_at;
        }
        if let Some(cost_opt) = patch.monthly_cost {
            if let Some(cost) = cost_opt
                && (!cost.is_finite() || cost < 0.0 || cost > 1_000_000.0)
            {
                return Err(fault("月费数值无效"));
            }
            profile.monthly_cost = cost_opt;
        }
        if let Some(cur) = patch.monthly_cost_currency {
            let c = cur.trim().to_ascii_uppercase();
            if !matches!(c.as_str(), "CNY" | "USD") {
                return Err(fault("月费币种须为 CNY 或 USD"));
            }
            profile.monthly_cost_currency = c;
        }
        if let Some(exp) = patch.subscription_expires_at {
            profile.subscription_expires_at =
                exp.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        }
        if let Some(stage) = patch.stage
            && profile.stage != stage
        {
            profile.stage = stage;
            match stage {
                LifecycleStage::Archived => {
                    profile.archived_at = Some(now_ms);
                    let reason = profile.archive_reason.clone();
                    profile.push_event(now_ms, "archived", "手动归档档案", reason);
                }
                LifecycleStage::Active => {
                    profile.archived_at = None;
                    profile.push_event(now_ms, "restored", "手动恢复活跃档案", "");
                }
            }
        }
        if let Some(steps) = patch.replace_plan_history {
            if steps.len() > 32 {
                return Err(fault("套餐历程最多记录 32 个阶段"));
            }
            let mut next = Vec::with_capacity(steps.len());
            for s in steps {
                let plan = normalize_plan_key(Some(&s.plan));
                next.push(PlanStep {
                    plan,
                    at: s.at.unwrap_or(now_ms),
                    source: "manual".into(),
                    note: s.note.trim().to_owned(),
                });
            }
            next.sort_by_key(|s| s.at);
            if let Some(last) = next.last() {
                profile.current_plan = last.plan.clone();
            }
            profile.plan_history = next;
            profile.push_event(now_ms, "plan_changed", "已更新套餐升级历程", "");
        } else if let Some(step) = patch.add_plan_step {
            let plan = normalize_plan_key(Some(&step.plan));
            let at = step.at.unwrap_or(now_ms);
            profile.plan_history.push(PlanStep {
                plan: plan.clone(),
                at,
                source: "manual".into(),
                note: step.note.trim().to_owned(),
            });
            profile.plan_history.sort_by_key(|s| s.at);
            if let Some(last) = profile.plan_history.last() {
                profile.current_plan = last.plan.clone();
            }
            profile.push_event(
                at,
                "plan_changed",
                format!("手工补录套餐阶段：{plan}"),
                step.note.trim(),
            );
        }
        if let Some(cp) = patch.upsert_cycle {
            if cp.end_at <= cp.start_at {
                return Err(fault("充值周期结束时间必须晚于开始时间"));
            }
            if let Some(cost) = cp.cost
                && (!cost.is_finite() || cost < 0.0 || cost > 1_000_000.0)
            {
                return Err(fault("周期成本数值无效"));
            }
            let cur = cp.cost_currency.trim().to_ascii_uppercase();
            if !matches!(cur.as_str(), "CNY" | "USD") {
                return Err(fault("周期成本币种须为 CNY 或 USD"));
            }
            let plan = normalize_plan_key(Some(&cp.plan));
            let region = cp.region.trim().to_owned();
            let note = cp.note.trim().to_owned();
            if let Some(cid) = cp.id.as_deref().filter(|s| !s.is_empty())
                && let Some(existing) = profile.billing_cycles.iter_mut().find(|c| c.id == cid)
            {
                existing.plan = plan;
                existing.region = region;
                existing.start_at = cp.start_at;
                existing.end_at = cp.end_at;
                existing.cost = cp.cost;
                existing.cost_currency = cur;
                existing.note = note;
                existing.auto = false;
            } else {
                let new_id = format!("manual-{}", uuid::Uuid::new_v4().simple());
                profile.billing_cycles.push(BillingCycle {
                    id: new_id,
                    plan: plan.clone(),
                    region,
                    start_at: cp.start_at,
                    end_at: cp.end_at,
                    cost: cp.cost,
                    cost_currency: cur,
                    output_usd: 0.0,
                    tokens: 0,
                    requests: 0,
                    succeeded_requests: 0,
                    failed_requests: 0,
                    note,
                    auto: false,
                    synced_at: None,
                });
                profile.push_event(
                    now_ms,
                    "cycle",
                    format!("新增充值周期（{plan}）"),
                    format!(
                        "{} ~ {}",
                        date_key_shanghai(cp.start_at),
                        date_key_shanghai(cp.end_at)
                    ),
                );
            }
            profile
                .billing_cycles
                .sort_by_key(|c| (c.start_at, c.end_at));
            if profile.billing_cycles.len() > MAX_CYCLES {
                let cut = profile.billing_cycles.len() - MAX_CYCLES;
                profile.billing_cycles.drain(..cut);
            }
        }
        if let Some(del_id) = patch.delete_cycle_id.as_deref().filter(|s| !s.is_empty()) {
            profile.billing_cycles.retain(|c| c.id != del_id);
        }
        profile.ensure_billing_cycles(now_ms);
        let view = build_profile_view(profile, None, now_ms);
        bucket.dirty = true;
        self.save_dirty(host).await?;
        Ok(view)
    }

    pub fn preview_migration(bundle: &MigrationBundle, cpr_accounts: &[Account]) -> Value {
        let mut matched_active = 0u32;
        let mut archived_only = 0u32;
        let mut total_migrated_usd = 0.0f64;
        let mut samples = Vec::<Value>::new();
        for item in &bundle.accounts {
            total_migrated_usd += item.migrated_usd.max(0.0);
            let matched = match_cpr_account(item, cpr_accounts);
            if matched.is_some() {
                matched_active += 1;
            } else {
                archived_only += 1;
            }
            if samples.len() < 12 {
                samples.push(json!({
                    "email": item.email,
                    "accountName": item.account_name,
                    "upstreamAccountId": item.upstream_account_id,
                    "matchedCprId": matched.map(|a| a.id.as_str()),
                    "migratedUsd": item.migrated_usd,
                    "plan": item.current_plan,
                }));
            }
        }
        json!({
            "totalAccounts": bundle.accounts.len(),
            "matchedActive": matched_active,
            "archivedOnly": archived_only,
            "probeCasesCount": bundle.probe_cases.len(),
            "totalMigratedUsd": total_migrated_usd,
            "samples": samples,
        })
    }

    pub async fn apply_migration(
        &mut self,
        host: &HostClient,
        bundle: MigrationBundle,
        cpr_accounts: &[Account],
        health: &mut HealthStore,
        config: &mut Config,
        now_ms: u64,
    ) -> Result<Value, PluginFault> {
        if bundle.format != "sentinel-migration-v1" || bundle.version != 1 {
            return Err(fault(
                "迁移文件格式或版本不受支持（需要 sentinel-migration-v1）",
            ));
        }
        self.load(host).await?;
        let mut matched_active = 0u32;
        let mut archived_only = 0u32;
        let mut imported_cases = 0u32;
        let mut health_updates = BTreeMap::<String, AccountHealthRecord>::new();

        for case in bundle.probe_cases {
            if config.probe_cases.len() < crate::probe::MAX_PROBE_CASES
                && !config.probe_cases.iter().any(|c| c.id == case.id)
                && crate::probe::validate_cases(std::slice::from_ref(&case), false).is_ok()
            {
                config.probe_cases.push(case);
                imported_cases += 1;
            }
        }

        for item in bundle.accounts {
            let matched = match_cpr_account(&item, cpr_accounts);
            let key = if let Some(acct) = matched {
                matched_active += 1;
                self.find_key_by_identity(
                    Some(&acct.id),
                    acct.upstream_account_id.as_deref(),
                    acct.email.as_deref(),
                )
                .unwrap_or_else(|| acct.id.clone())
            } else {
                archived_only += 1;
                self.find_key_by_identity(
                    None,
                    item.upstream_account_id.as_deref(),
                    item.email.as_deref(),
                )
                .unwrap_or_else(|| {
                    let seed = item
                        .upstream_account_id
                        .as_deref()
                        .or(item.email.as_deref())
                        .or(item.legacy_id.as_deref())
                        .unwrap_or(&item.account_name);
                    format!("archive:{}", &banks::hash(seed.as_bytes())[..16])
                })
            };

            let shard = shard_of(&key);
            let bucket = &mut self.shards[shard];
            let profile = bucket
                .entries
                .entry(key.clone())
                .or_insert_with(|| LifecycleProfile {
                    id: key.clone(),
                    first_seen_at: item.first_seen_at.unwrap_or(now_ms),
                    last_seen_at: now_ms,
                    monthly_cost_currency: default_currency(),
                    provider: "openai".into(),
                    ..Default::default()
                });

            if let Some(acct) = matched {
                profile.cpr_account_id = Some(acct.id.clone());
                profile.account_name = acct.name.clone();
                profile.stage = LifecycleStage::Active;
                profile.archived_at = None;
                if matches!(
                    profile.archive_reason.as_str(),
                    "已从 CPR 删除" | "不在当前 CPR 账户池"
                ) {
                    profile.archive_reason.clear();
                }
            } else {
                profile.cpr_account_id = None;
                if profile.account_name.is_empty() {
                    profile.account_name = item.account_name.clone();
                }
                // Any account not present in CPR is always treated as archived (never active in CPR).
                profile.stage = LifecycleStage::Archived;
                profile.archived_at = item.archived_at.or(Some(now_ms));
                if profile.archive_reason.trim().is_empty()
                    && item
                        .archive_reason
                        .as_deref()
                        .map(str::trim)
                        .unwrap_or("")
                        .is_empty()
                {
                    profile.archive_reason = "不在当前 CPR 账户池".into();
                }
            }
            if item.upstream_account_id.is_some() {
                profile.upstream_account_id = item.upstream_account_id.clone();
            }
            if item.email.is_some() {
                profile.email = item.email.clone();
            }
            if let Some(first) = item.first_seen_at {
                profile.first_seen_at = profile.first_seen_at.min(first);
            }
            if let Some(reason) = item.archive_reason.filter(|s| !s.is_empty()) {
                profile.archive_reason = reason;
            }
            if let Some(batch) = item.source_batch.filter(|s| !s.is_empty()) {
                profile.source_batch = batch;
            }
            if let Some(notes) = item.notes.filter(|s| !s.is_empty()) {
                profile.notes = notes;
            }
            if let Some(reg) = item.billing_region.filter(|s| !s.is_empty()) {
                profile.billing_region = Some(reg);
            }
            if item.monthly_cost.is_some() {
                profile.monthly_cost = item.monthly_cost;
            }
            if let Some(cur) = item.monthly_cost_currency.filter(|s| !s.is_empty()) {
                profile.monthly_cost_currency = cur;
            }
            if item.subscription_expires_at.is_some() {
                profile.subscription_expires_at = item.subscription_expires_at.clone();
            }
            if item.subscription_will_renew.is_some() {
                profile.subscription_will_renew = item.subscription_will_renew;
            }
            // Idempotent baseline replacement: repeated migration never double-counts!
            profile.output.migrated_usd = item.migrated_usd.max(0.0);
            profile.output.migrated_tokens = item.migrated_tokens;
            profile.output.migrated_requests = item.migrated_requests;

            if !item.plan_history.is_empty() {
                profile.plan_history = item.plan_history;
                profile.plan_history.sort_by_key(|s| s.at);
                if let Some(last) = profile.plan_history.last() {
                    profile.current_plan = last.plan.clone();
                }
            } else if let Some(plan) = item.current_plan.as_deref() {
                profile.record_plan(
                    Some(plan),
                    profile.first_seen_at,
                    "migrated",
                    "从旧系统迁入",
                );
            }
            if !item.segments.is_empty() {
                profile.set_segments(item.segments);
            }
            for ev in item.events {
                if !profile
                    .events
                    .iter()
                    .any(|e| e.at == ev.at && e.kind == ev.kind && e.title == ev.title)
                {
                    profile.push_event(ev.at, &ev.kind, ev.title, ev.detail);
                }
            }
            profile.push_event(
                now_ms,
                "migrated",
                "已从 sub2api / account-monitor 迁入历史数据",
                format!("历史产出 ${:.2}", profile.output.migrated_usd),
            );
            profile.ensure_billing_cycles(now_ms);
            bucket.dirty = true;
            if self.index.shards.insert(shard) {
                self.index_dirty = true;
            }

            if let Some(acct) = matched
                && (!item.timeline_runs.is_empty()
                    || !item.bars.is_empty()
                    || item.subscription_expires_at.is_some())
            {
                let mut hrec = health.record_of(&acct.id).cloned().unwrap_or_default();
                if hrec.runs.is_empty() && !item.timeline_runs.is_empty() {
                    hrec.runs = item.timeline_runs;
                }
                for (k, v) in item.bars {
                    hrec.bars.entry(k).or_insert(v);
                }
                for (k, v) in item.bar_names {
                    hrec.bar_names.entry(k).or_insert(v);
                }
                if hrec.subscription.is_none() && item.subscription_expires_at.is_some() {
                    hrec.subscription = Some(SubscriptionCache {
                        expires_at: item.subscription_expires_at,
                        will_renew: item.subscription_will_renew,
                        billing_period: None,
                        billing_currency: None,
                        checked_at: now_ms,
                    });
                }
                health_updates.insert(acct.id.clone(), hrec);
            }
        }
        self.save_dirty(host).await?;
        health.upsert_records(host, health_updates).await?;
        Ok(json!({
            "matchedActive": matched_active,
            "archivedOnly": archived_only,
            "importedCases": imported_cases,
        }))
    }

    pub fn export_all(&self) -> BTreeMap<String, LifecycleProfile> {
        let mut out = BTreeMap::new();
        for bucket in &self.shards {
            for (k, v) in &bucket.entries {
                out.insert(k.clone(), v.clone());
            }
        }
        out
    }

    pub async fn replace_all(
        &mut self,
        host: &HostClient,
        profiles: BTreeMap<String, LifecycleProfile>,
    ) -> Result<(), PluginFault> {
        self.load(host).await?;
        for (id, profile) in profiles {
            let shard = shard_of(&id);
            let bucket = &mut self.shards[shard];
            bucket.entries.insert(id, profile);
            bucket.dirty = true;
            if self.index.shards.insert(shard) {
                self.index_dirty = true;
            }
        }
        self.save_dirty(host).await
    }

    pub fn snapshot(&self, health: Option<&HealthStore>, now_ms: u64) -> Value {
        let mut profiles: Vec<LifecycleProfileView> = self
            .shards
            .iter()
            .flat_map(|b| b.entries.values())
            .map(|p| {
                let hrec = health
                    .and_then(|hs| p.cpr_account_id.as_deref().and_then(|id| hs.record_of(id)));
                build_profile_view(p, hrec, now_ms)
            })
            .collect();
        profiles.sort_by(|a, b| {
            (a.profile.stage == LifecycleStage::Archived)
                .cmp(&(b.profile.stage == LifecycleStage::Archived))
                .then_with(|| b.total_usd.total_cmp(&a.total_usd))
                .then_with(|| b.profile.last_seen_at.cmp(&a.profile.last_seen_at))
        });
        let active = profiles
            .iter()
            .filter(|p| p.profile.stage == LifecycleStage::Active)
            .count();
        let archived = profiles.len().saturating_sub(active);
        let total_output_usd: f64 = profiles.iter().map(|p| p.total_usd).sum();
        let total_cost_usd: f64 = profiles.iter().map(|p| p.total_cost_usd).sum();
        let overall_roi = (total_cost_usd > 0.0).then(|| total_output_usd / total_cost_usd);
        let total_tokens: u64 = profiles.iter().map(|p| p.total_tokens).sum();
        let total_requests: u64 = profiles.iter().map(|p| p.total_requests).sum();
        let (ratio_sum, ratio_count) = profiles.iter().fold((0.0f64, 0u32), |(sum, cnt), p| {
            if let Some(r) = p.normal_ratio {
                (sum + r, cnt + 1)
            } else {
                (sum, cnt)
            }
        });
        let avg_normal_ratio = (ratio_count > 0).then(|| ratio_sum / f64::from(ratio_count));
        json!({
            "profiles": profiles,
            "summary": {
                "total": profiles.len(),
                "active": active,
                "archived": archived,
                "totalOutputUsd": total_output_usd,
                "totalCostUsd": total_cost_usd,
                "overallRoi": overall_roi,
                "totalTokens": total_tokens,
                "totalRequests": total_requests,
                "avgNormalRatio": avg_normal_ratio,
            },
            "cnyPerUsd": DEFAULT_CNY_PER_USD,
        })
    }

    async fn save_dirty(&mut self, host: &HostClient) -> Result<(), PluginFault> {
        for (shard, bucket) in self
            .shards
            .iter_mut()
            .enumerate()
            .filter(|(_, bucket)| bucket.dirty)
        {
            while serde_json::to_vec(&bucket.entries).unwrap().len() > SHARD_BYTE_BUDGET {
                let trimmed = bucket.entries.values_mut().any(|p| {
                    if p.daily_stats.len() > 60 {
                        p.trim_daily_stats(60);
                        true
                    } else if p.events.len() > 15 {
                        let cut = p.events.len() / 2;
                        p.events.drain(..cut);
                        true
                    } else if p.segments.len() > 30 {
                        let cut = p.segments.len() / 2;
                        p.segments.drain(..cut);
                        true
                    } else if p.recent_bars.len() > 15 {
                        let cut = p.recent_bars.len() - 15;
                        p.recent_bars.drain(..cut);
                        true
                    } else {
                        false
                    }
                });
                if !trimmed {
                    break;
                }
            }
            bucket.version = Some(
                host::state_put(
                    host,
                    "lifecycle",
                    &format!("shard-{shard}"),
                    &bucket.entries,
                    bucket.version,
                )
                .await?,
            );
            bucket.dirty = false;
        }
        if self.index_dirty {
            self.index_version = Some(
                host::state_put(
                    host,
                    "lifecycle",
                    INDEX_KEY,
                    &self.index,
                    self.index_version,
                )
                .await?,
            );
            self.index_dirty = false;
        }
        Ok(())
    }
}

fn merge_profile_into(target: &mut LifecycleProfile, dup: LifecycleProfile) {
    if dup.first_seen_at > 0
        && (target.first_seen_at == 0 || dup.first_seen_at < target.first_seen_at)
    {
        target.first_seen_at = dup.first_seen_at;
    }
    target.last_seen_at = target.last_seen_at.max(dup.last_seen_at);
    if let Some(r) = dup.registered_at {
        target.registered_at = Some(target.registered_at.map_or(r, |cur| cur.min(r)));
    }
    if let Some(u) = dup.first_used_at {
        target.first_used_at = Some(target.first_used_at.map_or(u, |cur| cur.min(u)));
    }
    if let Some(u) = dup.last_used_at {
        target.last_used_at = Some(target.last_used_at.map_or(u, |cur| cur.max(u)));
    }
    target.output.migrated_usd = target.output.migrated_usd.max(dup.output.migrated_usd);
    target.output.migrated_tokens = target
        .output
        .migrated_tokens
        .max(dup.output.migrated_tokens);
    target.output.migrated_requests = target
        .output
        .migrated_requests
        .max(dup.output.migrated_requests);
    target.output.cpr_usd = target.output.cpr_usd.max(dup.output.cpr_usd);
    target.output.cpr_tokens = target.output.cpr_tokens.max(dup.output.cpr_tokens);
    target.output.cpr_requests = target.output.cpr_requests.max(dup.output.cpr_requests);
    target.output.observed_usd = target.output.observed_usd.max(dup.output.observed_usd);
    target.output.observed_tokens = target
        .output
        .observed_tokens
        .max(dup.output.observed_tokens);
    target.output.observed_requests = target
        .output
        .observed_requests
        .max(dup.output.observed_requests);

    if target.source_batch.is_empty() && !dup.source_batch.is_empty() {
        target.source_batch = dup.source_batch;
    }
    if !dup.notes.is_empty() {
        if target.notes.is_empty() {
            target.notes = dup.notes;
        } else if !target.notes.contains(&dup.notes) && target.notes.len() + dup.notes.len() < 4090
        {
            target.notes.push('\n');
            target.notes.push_str(&dup.notes);
        }
    }
    if target.billing_region.is_none() && dup.billing_region.is_some() {
        target.billing_region = dup.billing_region;
    }
    if target.monthly_cost.is_none() && dup.monthly_cost.is_some() {
        target.monthly_cost = dup.monthly_cost;
        if !dup.monthly_cost_currency.is_empty() {
            target.monthly_cost_currency = dup.monthly_cost_currency;
        }
    }
    if target.subscription_expires_at.is_none() && dup.subscription_expires_at.is_some() {
        target.subscription_expires_at = dup.subscription_expires_at;
    }
    if target.subscription_will_renew.is_none() && dup.subscription_will_renew.is_some() {
        target.subscription_will_renew = dup.subscription_will_renew;
    }
    if target.billing_period.is_none() && dup.billing_period.is_some() {
        target.billing_period = dup.billing_period;
    }
    if !dup.plan_history.is_empty() {
        for step in dup.plan_history {
            if !target
                .plan_history
                .iter()
                .any(|s| s.plan == step.plan && s.at == step.at)
            {
                target.plan_history.push(step);
            }
        }
        target.plan_history.sort_by_key(|s| s.at);
    }
    if target.segments.is_empty() && !dup.segments.is_empty() {
        target.set_segments(dup.segments);
    }
    if target.recent_bars.is_empty() && !dup.recent_bars.is_empty() {
        target.recent_bars = dup.recent_bars;
    }
    for (day, st) in dup.daily_stats {
        let dst = target.daily_stats.entry(day).or_default();
        dst.usd = dst.usd.max(st.usd);
        dst.input_tokens = dst.input_tokens.max(st.input_tokens);
        dst.output_tokens = dst.output_tokens.max(st.output_tokens);
        dst.cached_tokens = dst.cached_tokens.max(st.cached_tokens);
        dst.cache_write_tokens = dst.cache_write_tokens.max(st.cache_write_tokens);
        dst.total_tokens = dst.total_tokens.max(st.total_tokens);
        dst.requests = dst.requests.max(st.requests);
        dst.succeeded = dst.succeeded.max(st.succeeded);
        dst.failed = dst.failed.max(st.failed);
        dst.cancelled = dst.cancelled.max(st.cancelled);
        dst.probe_normal = dst.probe_normal.max(st.probe_normal);
        dst.probe_degraded = dst.probe_degraded.max(st.probe_degraded);
        if dst.plan.is_empty() && !st.plan.is_empty() {
            dst.plan = st.plan;
        }
    }
    target.trim_daily_stats(MAX_DAILY_STATS);
    for c in dup.billing_cycles {
        if !target
            .billing_cycles
            .iter()
            .any(|e| e.start_at == c.start_at && e.end_at == c.end_at)
        {
            target.billing_cycles.push(c);
        }
    }
    target
        .billing_cycles
        .sort_by_key(|c| (c.start_at, c.end_at));
    if target.billing_cycles.len() > MAX_CYCLES {
        let cut = target.billing_cycles.len() - MAX_CYCLES;
        target.billing_cycles.drain(..cut);
    }
    for ev in dup.events {
        if !target
            .events
            .iter()
            .any(|e| e.at == ev.at && e.kind == ev.kind && e.title == ev.title)
        {
            target.events.push(ev);
        }
    }
    target.events.sort_by_key(|e| e.at);
    if target.events.len() > MAX_EVENTS {
        let cut = target.events.len() - MAX_EVENTS;
        target.events.drain(..cut);
    }
}

fn match_cpr_account<'a>(item: &MigratedAccount, accounts: &'a [Account]) -> Option<&'a Account> {
    if let Some(uid) = item
        .upstream_account_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && let Some(found) = accounts
            .iter()
            .find(|a| a.supported && a.upstream_account_id.as_deref() == Some(uid))
    {
        return Some(found);
    }
    if let Some(email) = item
        .email
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return accounts.iter().find(|a| {
            a.supported
                && a.email
                    .as_deref()
                    .is_some_and(|e| e.trim().eq_ignore_ascii_case(email))
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_lifetime_output_and_normal_ratio() {
        let mut p = LifecycleProfile {
            id: "acct-1".into(),
            stage: LifecycleStage::Active,
            monthly_cost: Some(144.0),
            monthly_cost_currency: "CNY".into(),
            output: LifetimeOutput {
                migrated_usd: 100.5,
                migrated_tokens: 5_000_000,
                migrated_requests: 200,
                cpr_usd: 42.25,
                cpr_tokens: 2_000_000,
                cpr_requests: 80,
                observed_usd: 50.0,
                observed_tokens: 2_500_000,
                observed_requests: 95,
            },
            ..Default::default()
        };
        p.segments = vec![
            TimelineSegment {
                state: RunState::Normal,
                start: 0,
                end: Some(8 * 3_600_000),
                last: 8 * 3_600_000,
                rounds: 16,
                blips: 1,
            },
            TimelineSegment {
                state: RunState::Degraded,
                start: 8 * 3_600_000,
                end: Some(10 * 3_600_000),
                last: 10 * 3_600_000,
                rounds: 4,
                blips: 0,
            },
        ];
        let view = build_profile_view(&p, None, 10 * 3_600_000);
        assert!((view.total_usd - 150.5).abs() < 1e-9);
        assert_eq!(view.total_tokens, 7_500_000);
        assert_eq!(view.total_requests, 295);
        assert!((view.normal_ratio.unwrap() - 80.0).abs() < 1e-6);
        assert_eq!(view.switch_count, 1);
        assert!((view.total_cost_usd - 20.0).abs() < 1e-6);
        assert!((view.overall_roi.unwrap() - 7.525).abs() < 1e-6);
    }

    #[test]
    fn tracks_plan_evolution_without_duplicates() {
        let mut p = LifecycleProfile::default();
        assert!(p.record_plan(Some("free"), 1000, "auto", ""));
        assert!(!p.record_plan(Some("free"), 2000, "auto", ""));
        assert!(p.record_plan(Some("plus"), 3000, "auto", ""));
        assert!(p.record_plan(Some("pro200"), 4000, "auto", ""));
        // Plain "pro" from CPR aliases "pro200" and must not create "Pro 200 -> Pro 200"
        assert!(!p.record_plan(Some("pro"), 5000, "auto", ""));
        assert_eq!(
            p.plan_history
                .iter()
                .map(|s| s.plan.as_str())
                .collect::<Vec<_>>(),
            vec!["free", "plus", "pro200"]
        );
        assert_eq!(p.events.len(), 2);
    }

    #[test]
    fn auto_generates_and_advances_billing_cycles_with_roi() {
        let now_ms = DateTime::parse_from_rfc3339("2026-12-20T00:00:00Z")
            .unwrap()
            .timestamp_millis() as u64;
        let mut p = LifecycleProfile {
            id: "acct-roi".into(),
            stage: LifecycleStage::Active,
            current_plan: "plus".into(),
            billing_region: Some("土区".into()),
            monthly_cost: Some(144.0),
            monthly_cost_currency: "CNY".into(),
            subscription_expires_at: Some("2027-01-01T00:00:00Z".into()),
            first_seen_at: now_ms - 10 * DAY_MS,
            last_seen_at: now_ms,
            ..Default::default()
        };
        p.daily_stats.insert(
            "2026-12-18".into(),
            DailyLifecycleStat {
                usd: 35.0,
                total_tokens: 1_200_000,
                requests: 40,
                succeeded: 39,
                failed: 1,
                ..Default::default()
            },
        );
        assert!(p.ensure_billing_cycles(now_ms));
        assert_eq!(p.billing_cycles.len(), 1);
        assert!((p.billing_cycles[0].output_usd - 35.0).abs() < 1e-6);
        assert!((p.billing_cycles[0].roi_multiple().unwrap() - 1.75).abs() < 1e-6);

        // Renew to next month: old cycle stays intact, new cycle opens.
        p.subscription_expires_at = Some("2027-02-01T00:00:00Z".into());
        assert!(p.ensure_billing_cycles(now_ms + 15 * DAY_MS));
        assert_eq!(p.billing_cycles.len(), 2);
        assert!((p.billing_cycles[0].output_usd - 35.0).abs() < 1e-6);
        assert_eq!(p.billing_cycles[1].region, "土区");
    }

    #[test]
    fn merges_short_jitter_segments_and_builds_daily_health() {
        let base = DateTime::parse_from_rfc3339("2026-12-20T00:00:00Z")
            .unwrap()
            .timestamp_millis() as u64;
        let raw = vec![
            TimelineSegment {
                state: RunState::Normal,
                start: base,
                end: Some(base + 5 * HOUR_MS),
                last: base + 5 * HOUR_MS,
                rounds: 10,
                blips: 0,
            },
            TimelineSegment {
                state: RunState::Degraded,
                start: base + 5 * HOUR_MS,
                end: Some(base + 5 * HOUR_MS + 20 * 60_000),
                last: base + 5 * HOUR_MS + 20 * 60_000,
                rounds: 1,
                blips: 0,
            },
            TimelineSegment {
                state: RunState::Normal,
                start: base + 5 * HOUR_MS + 20 * 60_000,
                end: None,
                last: base + 12 * HOUR_MS,
                rounds: 14,
                blips: 0,
            },
        ];
        let merged = merge_mainline_segments(&raw, base + 12 * HOUR_MS);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].absorbed_jitters, 1);
        assert_eq!(merged[0].rounds, 25);

        let mut p = LifecycleProfile {
            id: "acct-cal".into(),
            current_plan: "pro200".into(),
            first_seen_at: base,
            last_seen_at: base + 2 * DAY_MS,
            segments: raw,
            ..Default::default()
        };
        p.daily_stats.insert(
            "2026-12-20".into(),
            DailyLifecycleStat {
                usd: 12.5,
                requests: 15,
                probe_normal: 10,
                probe_degraded: 1,
                ..Default::default()
            },
        );
        let cells = build_daily_health(&p, base + 2 * DAY_MS);
        assert_eq!(cells.len(), 3);
        assert_eq!(cells[0].status, "mixed");
        assert!((cells[0].usd - 12.5).abs() < 1e-6);
    }

    #[test]
    fn reconcile_archives_missing_cpr_accounts_and_merges_duplicates() {
        let now_ms = 1_798_558_000_000u64;
        let mut store = LifecycleStore {
            loaded: true,
            ..Default::default()
        };

        // 1) Active CPR account with an existing profile + a duplicate imported archive profile for same email
        let cpr_acct = Account {
            id: "cpr_1".into(),
            name: "0-2-pro200-keep@example.com".into(),
            provider: "openai".into(),
            email: Some("keep@example.com".into()),
            upstream_account_id: Some("up_keep".into()),
            plan_type: Some("pro200".into()),
            enabled: true,
            supported: true,
            ..Default::default()
        };
        let s1 = shard_of("cpr_1");
        store.shards[s1].entries.insert(
            "cpr_1".into(),
            LifecycleProfile {
                id: "cpr_1".into(),
                cpr_account_id: Some("cpr_1".into()),
                email: Some("keep@example.com".into()),
                account_name: "keep".into(),
                stage: LifecycleStage::Archived,
                archive_reason: "不在当前 CPR 账户池".into(),
                first_seen_at: now_ms - DAY_MS,
                last_seen_at: now_ms - DAY_MS,
                ..Default::default()
            },
        );
        let dup_key = "archive:dup001";
        let s_dup = shard_of(dup_key);
        store.shards[s_dup].entries.insert(
            dup_key.into(),
            LifecycleProfile {
                id: dup_key.into(),
                email: Some("keep@example.com".into()),
                account_name: "keep old".into(),
                stage: LifecycleStage::Active,
                output: LifetimeOutput {
                    migrated_usd: 1234.5,
                    migrated_tokens: 9_000_000,
                    migrated_requests: 500,
                    ..Default::default()
                },
                billing_region: Some("智利".into()),
                first_seen_at: now_ms - 10 * DAY_MS,
                last_seen_at: now_ms - DAY_MS,
                ..Default::default()
            },
        );

        // 2) Account imported as Active from sub2api that does NOT exist in CPR (e.g. "000 cpr")
        let ghost_key = "archive:ghost001";
        let s_ghost = shard_of(ghost_key);
        store.shards[s_ghost].entries.insert(
            ghost_key.into(),
            LifecycleProfile {
                id: ghost_key.into(),
                account_name: "000 cpr".into(),
                current_plan: "api".into(),
                stage: LifecycleStage::Active,
                output: LifetimeOutput {
                    migrated_usd: 5636.7,
                    ..Default::default()
                },
                first_seen_at: now_ms - 5 * DAY_MS,
                last_seen_at: now_ms - DAY_MS,
                ..Default::default()
            },
        );

        let health = HealthStore::default();
        let stats =
            store.reconcile_in_memory(&[cpr_acct], &health, &TimelineConfig::default(), now_ms);

        assert_eq!(stats.total, 2);
        assert_eq!(stats.active, 1);
        assert_eq!(stats.archived, 1);
        assert_eq!(stats.newly_archived, 1);
        assert_eq!(stats.restored_active, 1);
        assert_eq!(stats.merged_duplicates, 1);

        // Active profile restored, duplicate merged and removed
        let kept = store.profile_of("cpr_1").expect("active profile kept");
        assert_eq!(kept.stage, LifecycleStage::Active);
        assert_eq!(kept.archive_reason, "");
        assert!((kept.output.migrated_usd - 1234.5).abs() < 1e-6);
        assert_eq!(kept.billing_region.as_deref(), Some("智利"));
        assert!(store.profile_of(dup_key).is_none());

        // Missing CPR account archived permanently with history preserved
        let ghost = store.profile_of(ghost_key).expect("archived profile kept");
        assert_eq!(ghost.stage, LifecycleStage::Archived);
        assert_eq!(ghost.archive_reason, "不在当前 CPR 账户池");
        assert!((ghost.output.migrated_usd - 5636.7).abs() < 1e-6);
        assert!(ghost.archived_at.is_some());
    }

    #[test]
    fn delete_profiles_removes_selected_and_keeps_others() {
        let mut store = LifecycleStore {
            loaded: true,
            ..Default::default()
        };
        for id in ["archive:junk1", "archive:junk2", "cpr_keep"] {
            let s = shard_of(id);
            store.shards[s].entries.insert(
                id.into(),
                LifecycleProfile {
                    id: id.into(),
                    account_name: id.into(),
                    ..Default::default()
                },
            );
        }
        let deleted = store.delete_in_memory(&[
            "archive:junk1".into(),
            "archive:junk1".into(),
            "archive:missing".into(),
            "archive:junk2".into(),
        ]);
        assert_eq!(deleted, 2);
        assert!(store.profile_of("archive:junk1").is_none());
        assert!(store.profile_of("archive:junk2").is_none());
        assert!(store.profile_of("cpr_keep").is_some());
    }
}
