//! Enterprise WeChat (WeCom) group robot webhook notifications & multi-schedule digests.
use crate::{
    domain::{Account, Config, Schedule, next_due},
    health::{AccountHealthView, LifecyclePhase, RecoveryOutcome},
    host::fault,
    naming::normalize_plan_key,
};
use chrono::{Duration, LocalResult, TimeZone, Utc};
use chrono_tz::Tz;
use gateway_plugin_sdk::{
    PluginFault,
    call::{
        host::HttpRequest,
        services::usage::{
            QueryUsageStatistics, UsageGrouping, UsageMetric, UsageReadFilter, UsageReadItem,
            UsageRecordFilter,
        },
    },
    client::HostClient,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const MAX_MARKDOWN_BYTES: usize = 3950;
const MAX_DIGEST_SCHEDULES: usize = 12;

pub const PRESET_BRIEF: &str = r#"### CPR 哨兵 · {{slot_name}}（{{now_date}} {{now_time}}）

> {{usage_window_label}}：<font color="info">**{{usage_usd}}**</font>（{{usage_requests}} 次 · {{usage_tokens}}）
> Pro号：**{{pro_total}}**（正常 <font color="info">{{pro_normal}}</font> · 降智 <font color="warning">{{pro_degraded}}</font>）
> Plus号：**{{plus_total}}**（正常 <font color="info">{{plus_normal}}</font> · 降智 <font color="warning">{{plus_degraded}}</font>）
> 7天剩余可用（按限制）：<font color="info">**{{quota_remaining_limited}}**</font>（不限 {{quota_remaining_unlimited}}）"#;

pub const PRESET_STANDARD: &str = r#"### CPR 哨兵 · {{slot_name}}（{{now_date}} {{now_time}}）

**一、{{usage_window_label}}使用量**
> 消费金额：<font color="info">**{{usage_usd}}**</font> · 请求数：**{{usage_requests}}** · Token：**{{usage_tokens}}**

**二、当前付费号池状态**
> 付费总数：**{{paid_total}}**（正常率 <font color="info">**{{normal_rate}}**</font>）
> 正常：<font color="info">**{{normal_total}}**</font>（Plus {{plus_normal}} · Pro {{pro_normal}}）· 降智：<font color="warning">**{{degraded_total}}**</font>（Plus {{plus_degraded}} · Pro {{pro_degraded}}）
> 复活观察中：**{{recovering_total}}**（满3次正常计入正常）· 未检测：**{{unknown_total}}**

**三、7 天额度容量**
> 不限最大额度：**{{quota_max_unlimited}}** · 按限制最大额度：**{{quota_max_limited}}**
> 剩余可用（不限）：**{{quota_remaining_unlimited}}** · 剩余可用（按限制）：<font color="info">**{{quota_remaining_limited}}**</font>

**四、到期、续订与累计产出**
> {{expiring_days}}天内到期：<font color="warning">**{{expiring_count}}**</font> 个 · 续订：**{{renew_on_count}}** · 不续：**{{renew_off_count}}**
> 连续正常 ≥{{upgrade_days}}天 Plus：**{{upgrade_plus_count}}** 个 · 历史累计产额：<font color="info">**{{total_output_usd}}**</font>"#;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct WeComDigestSlot {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// `"daily"` or `"interval"`.
    pub kind: String,
    /// Daily send time in `"HH:MM"`.
    pub time: String,
    /// Interval in minutes when `kind == "interval"`.
    pub interval_minutes: u32,
    /// `"yesterday"`（昨日 00:00–24:00）or `"today"`（今日 00:00–当前）.
    pub usage_window: String,
    /// `"brief"` | `"standard"` | `"custom"`.
    pub report_mode: String,
    /// Optional per-slot custom template; falls back to global `custom_template` when empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub custom_template: String,
}

impl Default for WeComDigestSlot {
    fn default() -> Self {
        Self {
            id: "morning".into(),
            name: "早报 · 昨日总结".into(),
            enabled: true,
            kind: "daily".into(),
            time: "08:30".into(),
            interval_minutes: 360,
            usage_window: "yesterday".into(),
            report_mode: "standard".into(),
            custom_template: String::new(),
        }
    }
}

pub fn default_digest_schedules() -> Vec<WeComDigestSlot> {
    vec![
        WeComDigestSlot {
            id: "morning".into(),
            name: "早报 · 昨日总结".into(),
            enabled: true,
            kind: "daily".into(),
            time: "08:30".into(),
            interval_minutes: 360,
            usage_window: "yesterday".into(),
            report_mode: "standard".into(),
            custom_template: String::new(),
        },
        WeComDigestSlot {
            id: "evening".into(),
            name: "晚报 · 今日播报".into(),
            enabled: true,
            kind: "daily".into(),
            time: "19:30".into(),
            interval_minutes: 360,
            usage_window: "today".into(),
            report_mode: "standard".into(),
            custom_template: String::new(),
        },
    ]
}

impl WeComDigestSlot {
    pub fn as_schedule(&self, timezone: &str) -> Schedule {
        Schedule {
            enabled: self.enabled,
            kind: self.kind.clone(),
            interval_minutes: self.interval_minutes,
            time: self.time.clone(),
            timezone: timezone.to_owned(),
            ..Schedule::default()
        }
    }

    pub fn fingerprint(&self) -> (&str, bool, &str, &str, u32) {
        (
            self.id.as_str(),
            self.enabled,
            self.kind.as_str(),
            self.time.as_str(),
            self.interval_minutes,
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct WeComConfig {
    pub enabled: bool,
    pub webhook_url: String,
    pub notify_on_degraded: bool,
    pub notify_on_recovering: bool,
    pub notify_on_restored: bool,
    pub digest_enabled: bool,
    /// Legacy single-schedule fields kept for seamless backward compatibility.
    pub digest_kind: String,
    pub digest_time: String,
    pub digest_interval_minutes: u32,
    /// IANA timezone (default `"Asia/Shanghai"`).
    pub digest_timezone: String,
    /// `"brief"` | `"standard"` | `"custom"`.
    pub report_mode: String,
    /// Optional user-edited override for the built-in `brief` preset template.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub brief_template: String,
    /// Optional user-edited override for the built-in `standard` preset template.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub standard_template: String,
    pub custom_template: String,
    pub expiring_days: u32,
    pub upgrade_streak_days: u32,
    /// Multi-schedule digest slots (e.g. 08:30 yesterday + 19:30 today).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub digest_schedules: Vec<WeComDigestSlot>,
}

impl Default for WeComConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            webhook_url: String::new(),
            notify_on_degraded: true,
            notify_on_recovering: false,
            notify_on_restored: true,
            digest_enabled: false,
            digest_kind: "daily".into(),
            digest_time: "08:30".into(),
            digest_interval_minutes: 360,
            digest_timezone: "Asia/Shanghai".into(),
            report_mode: "standard".into(),
            brief_template: String::new(),
            standard_template: String::new(),
            custom_template: String::new(),
            expiring_days: 7,
            upgrade_streak_days: 7,
            digest_schedules: default_digest_schedules(),
        }
    }
}

impl WeComConfig {
    /// Returns explicit multi-schedule slots, or synthesizes one from legacy fields when empty.
    pub fn effective_schedules(&self) -> Vec<WeComDigestSlot> {
        if !self.digest_schedules.is_empty() {
            return self.digest_schedules.clone();
        }
        vec![WeComDigestSlot {
            id: "legacy".into(),
            name: "定时汇总".into(),
            enabled: true,
            kind: self.digest_kind.clone(),
            time: self.digest_time.clone(),
            interval_minutes: self.digest_interval_minutes,
            usage_window: "today".into(),
            report_mode: self.report_mode.clone(),
            custom_template: String::new(),
        }]
    }

    pub fn slot_by_id(&self, slot_id: Option<&str>) -> WeComDigestSlot {
        let slots = self.effective_schedules();
        if let Some(id) = slot_id.filter(|s| !s.is_empty())
            && let Some(found) = slots.iter().find(|s| s.id == id)
        {
            return found.clone();
        }
        slots
            .iter()
            .find(|s| s.enabled)
            .cloned()
            .unwrap_or_else(|| slots.into_iter().next().unwrap_or_default())
    }

    pub fn validate(&self) -> Result<(), String> {
        let url = self.webhook_url.trim();
        if self.enabled && url.is_empty() {
            return Err("开启企业微信通知前，请填写群机器人 Webhook 地址".into());
        }
        if !url.is_empty() {
            validate_webhook_url(url)?;
        }
        if !matches!(self.digest_kind.as_str(), "daily" | "interval") {
            return Err("定时通知周期方式须为 daily 或 interval".into());
        }
        if !(15..=43200).contains(&self.digest_interval_minutes) {
            return Err("定时通知间隔须为 15 至 43200 分钟".into());
        }
        if self.digest_timezone.parse::<Tz>().is_err() {
            return Err("企微定时通知的 IANA 时区无效".into());
        }
        parse_hhmm(&self.digest_time)?;
        if !matches!(self.report_mode.as_str(), "brief" | "standard" | "custom") {
            return Err("企微汇总模板模式无效".into());
        }
        if self.brief_template.chars().count() > 3500 {
            return Err("精简日报模板不能超过 3500 个字符".into());
        }
        if self.standard_template.chars().count() > 3500 {
            return Err("标准汇总模板不能超过 3500 个字符".into());
        }
        if self.custom_template.chars().count() > 3500 {
            return Err("自定义通知模板不能超过 3500 个字符".into());
        }
        if !(1..=365).contains(&self.expiring_days) {
            return Err("到期提醒天数须为 1 至 365 天".into());
        }
        if !(1..=365).contains(&self.upgrade_streak_days) {
            return Err("可升级连续正常天数须为 1 至 365 天".into());
        }
        if self.digest_schedules.len() > MAX_DIGEST_SCHEDULES {
            return Err(format!(
                "企微定时日报最多配置 {MAX_DIGEST_SCHEDULES} 条计划"
            ));
        }
        let mut seen = BTreeSet::new();
        for slot in &self.digest_schedules {
            let id = slot.id.trim();
            if id.is_empty() || id.len() > 64 || !seen.insert(id.to_owned()) {
                return Err("企微定时日报 ID 不能为空、超长或重复".into());
            }
            if slot.name.trim().is_empty() || slot.name.chars().count() > 40 {
                return Err("企微定时日报名称须为 1 至 40 个字符".into());
            }
            if !matches!(slot.kind.as_str(), "daily" | "interval") {
                return Err(format!("定时日报「{}」的周期方式无效", slot.name));
            }
            if !(15..=43200).contains(&slot.interval_minutes) {
                return Err(format!(
                    "定时日报「{}」的间隔须为 15 至 43200 分钟",
                    slot.name
                ));
            }
            parse_hhmm(&slot.time).map_err(|e| format!("定时日报「{}」：{e}", slot.name))?;
            if !matches!(slot.usage_window.as_str(), "yesterday" | "today") {
                return Err(format!("定时日报「{}」的使用量统计范围无效", slot.name));
            }
            if !matches!(slot.report_mode.as_str(), "brief" | "standard" | "custom") {
                return Err(format!("定时日报「{}」的模板风格无效", slot.name));
            }
            if slot.custom_template.chars().count() > 3500 {
                return Err(format!(
                    "定时日报「{}」的自定义模板不能超过 3500 字",
                    slot.name
                ));
            }
            if self.enabled
                && self.digest_enabled
                && slot.enabled
                && slot.report_mode == "custom"
                && slot.custom_template.trim().is_empty()
                && self.custom_template.trim().is_empty()
            {
                return Err(format!(
                    "定时日报「{}」选择自定义模板时，请填写模板内容",
                    slot.name
                ));
            }
        }
        if self.enabled
            && self.digest_enabled
            && self.digest_schedules.is_empty()
            && self.report_mode == "custom"
            && self.custom_template.trim().is_empty()
        {
            return Err("选择自定义模板时，请填写模板内容或先载入预设".into());
        }
        Ok(())
    }

    pub fn sync_state_dues(&self, prev: Option<&Self>, state: &mut WeComState, now_ms: u64) {
        if !self.enabled || !self.digest_enabled || self.webhook_url.trim().is_empty() {
            state.next_digest_due = None;
            state.schedule_dues.clear();
            return;
        }
        let tz_changed = prev.is_some_and(|p| p.digest_timezone != self.digest_timezone);
        let prev_slots: BTreeMap<String, WeComDigestSlot> = prev
            .map(|p| {
                p.effective_schedules()
                    .into_iter()
                    .map(|s| (s.id.clone(), s))
                    .collect()
            })
            .unwrap_or_default();
        let mut next_dues = BTreeMap::new();
        for slot in self.effective_schedules() {
            if !slot.enabled {
                continue;
            }
            let unchanged = !tz_changed
                && prev_slots
                    .get(&slot.id)
                    .is_some_and(|old| old.fingerprint() == slot.fingerprint());
            let due = if unchanged
                && let Some(&existing) = state.schedule_dues.get(&slot.id)
                && existing > now_ms
            {
                existing
            } else {
                next_due(&slot.as_schedule(&self.digest_timezone), now_ms)
            };
            next_dues.insert(slot.id, due);
        }
        state.next_digest_due = next_dues.values().copied().min();
        state.schedule_dues = next_dues;
    }

    pub fn take_due_slots(&self, state: &mut WeComState, now_ms: u64) -> Vec<WeComDigestSlot> {
        if !self.enabled || !self.digest_enabled || self.webhook_url.trim().is_empty() {
            state.next_digest_due = None;
            state.schedule_dues.clear();
            return vec![];
        }
        let mut fired = vec![];
        let mut next_dues = BTreeMap::new();
        for slot in self.effective_schedules() {
            if !slot.enabled {
                continue;
            }
            let cur = state
                .schedule_dues
                .get(&slot.id)
                .copied()
                .or(state.next_digest_due);
            if cur.is_some_and(|d| d <= now_ms) {
                fired.push(slot.clone());
                next_dues.insert(
                    slot.id.clone(),
                    next_due(&slot.as_schedule(&self.digest_timezone), now_ms),
                );
            } else if let Some(d) = cur {
                next_dues.insert(slot.id.clone(), d);
            } else {
                next_dues.insert(
                    slot.id.clone(),
                    next_due(&slot.as_schedule(&self.digest_timezone), now_ms),
                );
            }
        }
        state.next_digest_due = next_dues.values().copied().min();
        state.schedule_dues = next_dues;
        fired
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WeComState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_digest_due: Option<u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub schedule_dues: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_digest_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_event_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default)]
    pub sent_total: u64,
}

#[derive(Clone, Default, Debug)]
pub struct UsageWindowStats {
    pub available: bool,
    /// 真实业务用量（已扣除检测计量 Key 测试消耗；未配计量 Key 时等于全部）。
    pub usd: f64,
    pub tokens: u64,
    pub requests: u64,
    pub input_tokens: u64,
    pub cached_tokens: u64,
    /// 全池全部用量（含测试）。
    pub all_usd: f64,
    pub all_tokens: u64,
    pub all_requests: u64,
    /// 检测计量 Key 测试用量。
    pub test_usd: f64,
    pub test_tokens: u64,
    pub test_requests: u64,
    pub label: String,
}

#[derive(Clone, Default, Debug)]
struct RawUsageReading {
    available: bool,
    usd: f64,
    tokens: u64,
    requests: u64,
    input_tokens: u64,
    cached_tokens: u64,
}

impl UsageWindowStats {
    fn cache_hit_rate(&self) -> Option<f64> {
        let denom = self.input_tokens.max(self.cached_tokens);
        (denom > 0).then(|| (self.cached_tokens as f64) * 100.0 / (denom as f64))
    }
}

fn build_real_window_stats(
    all: RawUsageReading,
    test: Option<RawUsageReading>,
    label: String,
) -> UsageWindowStats {
    if !all.available {
        return UsageWindowStats {
            label,
            ..Default::default()
        };
    }
    let t = test.filter(|r| r.available).unwrap_or_default();
    let real_usd = (all.usd - t.usd).max(0.0);
    let real_tokens = all.tokens.saturating_sub(t.tokens);
    let real_requests = all.requests.saturating_sub(t.requests);
    let real_input = all.input_tokens.saturating_sub(t.input_tokens);
    let real_cached = all.cached_tokens.saturating_sub(t.cached_tokens);
    UsageWindowStats {
        available: true,
        usd: real_usd,
        tokens: real_tokens,
        requests: real_requests,
        input_tokens: real_input,
        cached_tokens: real_cached,
        all_usd: all.usd,
        all_tokens: all.tokens,
        all_requests: all.requests,
        test_usd: t.usd,
        test_tokens: t.tokens,
        test_requests: t.requests,
        label,
    }
}

#[derive(Clone, Default, Debug)]
pub struct WeComUsagePair {
    pub yesterday: UsageWindowStats,
    pub today: UsageWindowStats,
}

fn tz_midnight_ms(tz: Tz, date: chrono::NaiveDate) -> Option<i64> {
    let naive = date.and_hms_opt(0, 0, 0)?;
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(dt) => Some(dt.timestamp_millis()),
        LocalResult::Ambiguous(first, _) => Some(first.timestamp_millis()),
        LocalResult::None => Some(
            (naive + Duration::hours(1))
                .and_local_timezone(tz)
                .earliest()?
                .timestamp_millis(),
        ),
    }
}

async fn query_raw_window_usage(
    host: &HostClient,
    start_ms: i64,
    end_ms: i64,
    client_key_ref: Option<&str>,
) -> RawUsageReading {
    let mut stats = RawUsageReading::default();
    if end_ms <= start_ms {
        stats.available = true;
        return stats;
    }
    let query = QueryUsageStatistics {
        filter: UsageReadFilter {
            records: UsageRecordFilter {
                start_ms,
                end_ms,
                provider: None,
                model: None,
                account_ref: None,
                client_key_ref: client_key_ref
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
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
                stats.available = true;
                stats.requests = m
                    .values
                    .get(&UsageMetric::RequestCount)
                    .map_or(0, |c| c.get());
                let inp = m
                    .values
                    .get(&UsageMetric::InputTokens)
                    .map_or(0, |c| c.get());
                let out = m
                    .values
                    .get(&UsageMetric::OutputTokens)
                    .map_or(0, |c| c.get());
                let cached = m
                    .values
                    .get(&UsageMetric::CachedInputTokens)
                    .map_or(0, |c| c.get());
                let total = m
                    .values
                    .get(&UsageMetric::TotalTokens)
                    .map_or(0, |c| c.get());
                stats.input_tokens = inp;
                stats.cached_tokens = cached;
                stats.tokens = if total > 0 {
                    total
                } else {
                    inp.saturating_add(out)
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

pub async fn fetch_usage_pair(
    host: &HostClient,
    timezone: &str,
    test_key_id: &str,
    now_ms: u64,
) -> WeComUsagePair {
    let tz: Tz = timezone.parse().unwrap_or(chrono_tz::Asia::Shanghai);
    let dt = chrono::DateTime::<Utc>::from_timestamp_millis(now_ms as i64)
        .unwrap_or_else(Utc::now)
        .with_timezone(&tz);
    let today_date = dt.date_naive();
    let yest_date = today_date - Duration::days(1);
    let today_start = tz_midnight_ms(tz, today_date).unwrap_or(now_ms as i64);
    let yest_start = tz_midnight_ms(tz, yest_date).unwrap_or(today_start - 86_400_000);
    let yest_label = format!("昨日全天（{}）", yest_date.format("%m-%d"));
    let today_label = format!("今日截至当前（{}）", dt.format("%m-%d %H:%M"));
    let test_key = test_key_id.trim();
    if test_key.is_empty() {
        let (y_all, t_all) = tokio::join!(
            query_raw_window_usage(host, yest_start, today_start, None),
            query_raw_window_usage(host, today_start, now_ms as i64, None),
        );
        WeComUsagePair {
            yesterday: build_real_window_stats(y_all, None, yest_label),
            today: build_real_window_stats(t_all, None, today_label),
        }
    } else {
        let (y_all, y_test, t_all, t_test) = tokio::join!(
            query_raw_window_usage(host, yest_start, today_start, None),
            query_raw_window_usage(host, yest_start, today_start, Some(test_key)),
            query_raw_window_usage(host, today_start, now_ms as i64, None),
            query_raw_window_usage(host, today_start, now_ms as i64, Some(test_key)),
        );
        WeComUsagePair {
            yesterday: build_real_window_stats(y_all, Some(y_test), yest_label),
            today: build_real_window_stats(t_all, Some(t_test), today_label),
        }
    }
}

pub fn validate_webhook_url(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.len() > 512 || trimmed.chars().any(char::is_control) {
        return Err("Webhook 地址长度不能超过 512 字符且不能含控制字符".into());
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| "Webhook 地址不是有效的 HTTPS URL")?;
    if parsed.scheme() != "https" || parsed.host_str().is_none_or(str::is_empty) {
        return Err("Webhook 地址须为 HTTPS 地址".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Webhook 地址不能包含认证信息".into());
    }
    Ok(())
}

fn parse_hhmm(time: &str) -> Result<(u32, u32), String> {
    let (h, m) = time
        .split_once(':')
        .ok_or_else(|| "推送时刻须为 HH:MM".to_owned())?;
    let h: u32 = h.parse().map_err(|_| "推送时刻无效".to_owned())?;
    let m: u32 = m.parse().map_err(|_| "推送时刻无效".to_owned())?;
    if h > 23 || m > 59 {
        return Err("推送时刻须在 00:00 至 23:59 之间".into());
    }
    Ok((h, m))
}

fn money(v: f64) -> String {
    if !v.is_finite() || v <= 0.0 {
        return "$0.00".into();
    }
    if v >= 10_000.0 {
        return format!("${:.1}K", v / 1000.0);
    }
    if v >= 100.0 {
        return format!("${}", format_int_comma(v.round() as u64));
    }
    format!("${v:.2}")
}

fn compact_tokens(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.2}B", n as f64 / 1_000_000_000.0)
    } else if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn format_int_comma(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn build_digest_vars(
    cfg: &Config,
    accounts: &[Account],
    health_map: &BTreeMap<String, AccountHealthView>,
    total_output_usd: f64,
    usage_pair: &WeComUsagePair,
    slot: &WeComDigestSlot,
    now_ms: u64,
) -> BTreeMap<String, String> {
    let tz: Tz = cfg
        .wecom
        .digest_timezone
        .parse()
        .unwrap_or(chrono_tz::Asia::Shanghai);
    let dt = chrono::DateTime::<Utc>::from_timestamp_millis(now_ms as i64)
        .unwrap_or_else(Utc::now)
        .with_timezone(&tz);
    let qe = &cfg.quota_estimate;
    let count_by_group = qe.count_by == "group";
    let target_group = cfg.target_group_id.as_str();
    let normal_groups = cfg.normal_groups();
    let exp_warn_days = i64::from(cfg.wecom.expiring_days);
    let upgrade_ms = u64::from(cfg.wecom.upgrade_streak_days) * 86_400_000;

    let mut paid_total = 0u32;
    let mut normal_total = 0u32;
    let mut degraded_total = 0u32;
    let mut recovering_total = 0u32;
    let mut unknown_total = 0u32;
    let mut plus_normal = 0u32;
    let mut plus_degraded = 0u32;
    let mut plus_total = 0u32;
    let mut pro_normal = 0u32;
    let mut pro_degraded = 0u32;
    let mut pro_total = 0u32;
    let mut expiring_count = 0u32;
    let mut renew_on_count = 0u32;
    let mut renew_off_count = 0u32;
    let mut upgrade_plus_count = 0u32;

    let mut max_unlimited = 0.0f64;
    let mut max_limited = 0.0f64;
    let mut rem_unlimited = 0.0f64;
    let mut rem_limited = 0.0f64;

    for acct in accounts.iter().filter(|a| a.supported) {
        let tier = normalize_plan_key(acct.plan_type.as_deref());
        let is_paid = !tier.is_empty() && tier != "free" && tier != "unknown";
        let is_plus = tier == "plus";
        let is_pro = tier.starts_with("pro");
        let h = health_map.get(&acct.id);
        let is_recovering = h.is_some_and(|v| v.recovery.phase == LifecyclePhase::Recovering);
        let recovering_normal = is_recovering
            && h.is_some_and(|v| v.current_state == "normal" && v.recovery.pass_rounds >= 3);

        let state = if recovering_normal {
            "normal"
        } else if count_by_group {
            if !target_group.is_empty() && acct.groups.iter().any(|g| g.id == target_group) {
                "degraded"
            } else if !normal_groups.is_empty()
                && acct.groups.iter().any(|g| normal_groups.contains(&g.id))
            {
                "normal"
            } else if is_recovering {
                "degraded"
            } else {
                "unknown"
            }
        } else if is_recovering
            || h.is_some_and(|v| {
                v.recovery.phase == LifecyclePhase::Degraded || v.current_state == "degraded"
            })
        {
            "degraded"
        } else if h.is_some_and(|v| v.current_state == "normal") {
            "normal"
        } else {
            "unknown"
        };

        if is_paid {
            paid_total += 1;
            if is_recovering {
                recovering_total += 1;
            }
            match state {
                "normal" => normal_total += 1,
                "degraded" => degraded_total += 1,
                _ => unknown_total += 1,
            }
        }
        if is_plus {
            plus_total += 1;
            if state == "normal" {
                plus_normal += 1;
                if let Some(since) = h.and_then(|v| v.streak_since)
                    && now_ms.saturating_sub(since) >= upgrade_ms
                {
                    upgrade_plus_count += 1;
                }
            } else if state == "degraded" {
                plus_degraded += 1;
            }
        } else if is_pro {
            pro_total += 1;
            if state == "normal" {
                pro_normal += 1;
            } else if state == "degraded" {
                pro_degraded += 1;
            }
        }

        if let Some(hv) = h {
            let eff_renew = hv
                .renew_override
                .or_else(|| hv.subscription.as_ref().and_then(|s| s.will_renew));
            match eff_renew {
                Some(true) => renew_on_count += 1,
                Some(false) => renew_off_count += 1,
                None => {}
            }
            if let Some(exp_str) = hv
                .subscription
                .as_ref()
                .and_then(|s| s.expires_at.as_deref())
                && let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(exp_str)
            {
                let days = ((parsed.timestamp_millis() - now_ms as i64) as f64 / 86_400_000.0)
                    .ceil() as i64;
                if days <= exp_warn_days {
                    expiring_count += 1;
                }
            }
        }

        if state == "degraded" {
            continue;
        }
        let mut cap = qe
            .plan_quota
            .get(&tier)
            .copied()
            .or_else(|| {
                if is_pro {
                    qe.plan_quota.get("pro").copied()
                } else if tier == "team5x" {
                    Some(
                        qe.plan_quota
                            .get("team")
                            .copied()
                            .filter(|v| *v > 0.0 && *v <= 150.0)
                            .map(|v| v * 5.0)
                            .unwrap_or(350.0),
                    )
                } else {
                    None
                }
            })
            .unwrap_or(0.0);
        let share = acct
            .quota_7d_used
            .map(|u| (u / 100.0).clamp(0.0, 1.0))
            .unwrap_or(0.0);
        if qe.estimate_from_usage
            && share >= 0.03
            && let Some(usd) = acct.usage_cost_usd
            && usd > 0.0
        {
            cap = usd / share;
        }
        if cap <= 0.0 {
            continue;
        }
        let rem_share = (1.0 - share).max(0.0);
        max_unlimited += cap;
        rem_unlimited += cap * rem_share;
        let limit_share = acct
            .quota_7d_limit_percent
            .filter(|&p| p <= 100)
            .map_or(1.0, |p| f64::from(p) / 100.0);
        if acct.enabled && acct.status == "normal" && !acct.quota_limit_reached {
            max_limited += cap * limit_share;
            rem_limited += cap * (limit_share - share).max(0.0);
        }
    }

    let normal_rate = if paid_total > 0 {
        format!(
            "{:.1}%",
            f64::from(normal_total) * 100.0 / f64::from(paid_total)
        )
    } else {
        "0.0%".into()
    };

    let fmt_usd = |u: &UsageWindowStats| {
        if u.available {
            money(u.usd)
        } else {
            "—".into()
        }
    };
    let fmt_tok = |u: &UsageWindowStats| {
        if u.available {
            compact_tokens(u.tokens)
        } else {
            "—".into()
        }
    };
    let fmt_req = |u: &UsageWindowStats| {
        if u.available {
            format_int_comma(u.requests)
        } else {
            "—".into()
        }
    };

    let fmt_rate = |u: &UsageWindowStats| {
        u.cache_hit_rate()
            .map(|r| format!("{r:.1}%"))
            .unwrap_or_else(|| "—".into())
    };
    let fmt_opt_usd = |avail: bool, v: f64| if avail { money(v) } else { "—".into() };
    let fmt_opt_tok = |avail: bool, v: u64| {
        if avail {
            compact_tokens(v)
        } else {
            "—".into()
        }
    };
    let fmt_opt_req = |avail: bool, v: u64| {
        if avail {
            format_int_comma(v)
        } else {
            "—".into()
        }
    };

    let active_usage = if slot.usage_window == "yesterday" {
        &usage_pair.yesterday
    } else {
        &usage_pair.today
    };
    let active_label = if !active_usage.label.is_empty() {
        active_usage.label.clone()
    } else if slot.usage_window == "yesterday" {
        "昨日全天".into()
    } else {
        "今日截至当前".into()
    };

    let pairs: [(&str, String); 32] = [
        ("slot_name", slot.name.clone()),
        ("now_date", dt.format("%Y-%m-%d").to_string()),
        ("now_time", dt.format("%H:%M").to_string()),
        ("usage_window_label", active_label),
        ("usage_usd", fmt_usd(active_usage)),
        ("usage_tokens", fmt_tok(active_usage)),
        ("usage_requests", fmt_req(active_usage)),
        ("yesterday_label", usage_pair.yesterday.label.clone()),
        ("yesterday_usd", fmt_usd(&usage_pair.yesterday)),
        ("yesterday_tokens", fmt_tok(&usage_pair.yesterday)),
        ("yesterday_requests", fmt_req(&usage_pair.yesterday)),
        ("today_label", usage_pair.today.label.clone()),
        ("today_usd", fmt_usd(&usage_pair.today)),
        ("today_tokens", fmt_tok(&usage_pair.today)),
        ("today_requests", fmt_req(&usage_pair.today)),
        ("paid_total", paid_total.to_string()),
        ("normal_total", normal_total.to_string()),
        ("normal_rate", normal_rate),
        ("degraded_total", degraded_total.to_string()),
        ("recovering_total", recovering_total.to_string()),
        ("unknown_total", unknown_total.to_string()),
        ("plus_total", plus_total.to_string()),
        ("plus_normal", plus_normal.to_string()),
        ("plus_degraded", plus_degraded.to_string()),
        ("pro_total", pro_total.to_string()),
        ("pro_normal", pro_normal.to_string()),
        ("pro_degraded", pro_degraded.to_string()),
        ("quota_max_unlimited", money(max_unlimited)),
        ("quota_max_limited", money(max_limited)),
        ("quota_remaining_unlimited", money(rem_unlimited)),
        ("quota_remaining_limited", money(rem_limited)),
        ("total_output_usd", money(total_output_usd)),
    ];
    let mut map: BTreeMap<String, String> =
        pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
    map.insert("usage_cache_rate".into(), fmt_rate(active_usage));
    map.insert(
        "usage_test_usd".into(),
        fmt_opt_usd(active_usage.available, active_usage.test_usd),
    );
    map.insert(
        "usage_test_tokens".into(),
        fmt_opt_tok(active_usage.available, active_usage.test_tokens),
    );
    map.insert(
        "usage_test_requests".into(),
        fmt_opt_req(active_usage.available, active_usage.test_requests),
    );
    map.insert(
        "usage_all_usd".into(),
        fmt_opt_usd(active_usage.available, active_usage.all_usd),
    );
    map.insert(
        "usage_all_tokens".into(),
        fmt_opt_tok(active_usage.available, active_usage.all_tokens),
    );
    map.insert(
        "usage_all_requests".into(),
        fmt_opt_req(active_usage.available, active_usage.all_requests),
    );
    map.insert(
        "yesterday_cache_rate".into(),
        fmt_rate(&usage_pair.yesterday),
    );
    map.insert(
        "yesterday_test_usd".into(),
        fmt_opt_usd(
            usage_pair.yesterday.available,
            usage_pair.yesterday.test_usd,
        ),
    );
    map.insert(
        "yesterday_test_tokens".into(),
        fmt_opt_tok(
            usage_pair.yesterday.available,
            usage_pair.yesterday.test_tokens,
        ),
    );
    map.insert(
        "yesterday_test_requests".into(),
        fmt_opt_req(
            usage_pair.yesterday.available,
            usage_pair.yesterday.test_requests,
        ),
    );
    map.insert(
        "yesterday_all_usd".into(),
        fmt_opt_usd(usage_pair.yesterday.available, usage_pair.yesterday.all_usd),
    );
    map.insert(
        "yesterday_all_tokens".into(),
        fmt_opt_tok(
            usage_pair.yesterday.available,
            usage_pair.yesterday.all_tokens,
        ),
    );
    map.insert(
        "yesterday_all_requests".into(),
        fmt_opt_req(
            usage_pair.yesterday.available,
            usage_pair.yesterday.all_requests,
        ),
    );
    map.insert("today_cache_rate".into(), fmt_rate(&usage_pair.today));
    map.insert(
        "today_test_usd".into(),
        fmt_opt_usd(usage_pair.today.available, usage_pair.today.test_usd),
    );
    map.insert(
        "today_test_tokens".into(),
        fmt_opt_tok(usage_pair.today.available, usage_pair.today.test_tokens),
    );
    map.insert(
        "today_test_requests".into(),
        fmt_opt_req(usage_pair.today.available, usage_pair.today.test_requests),
    );
    map.insert(
        "today_all_usd".into(),
        fmt_opt_usd(usage_pair.today.available, usage_pair.today.all_usd),
    );
    map.insert(
        "today_all_tokens".into(),
        fmt_opt_tok(usage_pair.today.available, usage_pair.today.all_tokens),
    );
    map.insert(
        "today_all_requests".into(),
        fmt_opt_req(usage_pair.today.available, usage_pair.today.all_requests),
    );
    map.insert("expiring_days".into(), cfg.wecom.expiring_days.to_string());
    map.insert("expiring_count".into(), expiring_count.to_string());
    map.insert("renew_on_count".into(), renew_on_count.to_string());
    map.insert("renew_off_count".into(), renew_off_count.to_string());
    map.insert(
        "upgrade_days".into(),
        cfg.wecom.upgrade_streak_days.to_string(),
    );
    map.insert("upgrade_plus_count".into(), upgrade_plus_count.to_string());
    map
}

pub fn render_digest_markdown(
    cfg: &WeComConfig,
    slot: &WeComDigestSlot,
    vars: &BTreeMap<String, String>,
) -> String {
    let template = if !slot.custom_template.trim().is_empty() {
        slot.custom_template.as_str()
    } else {
        match slot.report_mode.as_str() {
            "brief" => {
                if !cfg.brief_template.trim().is_empty() {
                    cfg.brief_template.as_str()
                } else {
                    PRESET_BRIEF
                }
            }
            "custom" => {
                if !cfg.custom_template.trim().is_empty() {
                    cfg.custom_template.as_str()
                } else if !cfg.standard_template.trim().is_empty() {
                    cfg.standard_template.as_str()
                } else {
                    PRESET_STANDARD
                }
            }
            _ => {
                if !cfg.standard_template.trim().is_empty() {
                    cfg.standard_template.as_str()
                } else {
                    PRESET_STANDARD
                }
            }
        }
    };
    let mut rendered = template.to_owned();
    for (k, v) in vars {
        rendered = rendered.replace(&format!("{{{{{k}}}}}"), v);
    }
    truncate_utf8_bytes(&rendered, MAX_MARKDOWN_BYTES)
}

pub fn render_event_markdown(
    cfg: &WeComConfig,
    outcome: RecoveryOutcome,
    account_label: &str,
    detail: &str,
    now_ms: u64,
) -> Option<String> {
    let (heading, status_line) = match outcome {
        RecoveryOutcome::EnteredDegraded if cfg.notify_on_degraded => (
            "### ⚠️ CPR 哨兵 · 账号确认降智",
            "<font color=\"warning\">已进入降智隔离状态</font>",
        ),
        RecoveryOutcome::RelapsedToDegraded if cfg.notify_on_degraded => (
            "### ⚠️ CPR 哨兵 · 观察期复发降智",
            "<font color=\"warning\">观察期超容错，已退回降智隔离</font>",
        ),
        RecoveryOutcome::EnteredRecovering if cfg.notify_on_recovering => (
            "### 🔎 CPR 哨兵 · 账号进入复活观察",
            "<font color=\"info\">复测正常，开始观察期校验</font>",
        ),
        RecoveryOutcome::GraduatedToNormal if cfg.notify_on_restored => (
            "### ✅ CPR 哨兵 · 账号恢复正常",
            "<font color=\"info\">已持续正常满观察期，正式回归正常</font>",
        ),
        _ => return None,
    };
    let tz: Tz = cfg
        .digest_timezone
        .parse()
        .unwrap_or(chrono_tz::Asia::Shanghai);
    let time_str = chrono::DateTime::<Utc>::from_timestamp_millis(now_ms as i64)
        .unwrap_or_else(Utc::now)
        .with_timezone(&tz)
        .format("%Y-%m-%d %H:%M")
        .to_string();
    let mut body = format!(
        "{heading}\n\n> 账户：**{account_label}**\n> 状态：{status_line}\n> 时间：{time_str}"
    );
    if !detail.trim().is_empty() {
        body.push_str(&format!("\n> 说明：{}", detail.trim()));
    }
    Some(truncate_utf8_bytes(&body, MAX_MARKDOWN_BYTES))
}

fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes.saturating_sub(16);
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n…（已截断）", &text[..end])
}

pub async fn send_markdown(
    host: &HostClient,
    webhook_url: &str,
    markdown: &str,
) -> Result<(), PluginFault> {
    validate_webhook_url(webhook_url).map_err(fault)?;
    let payload = json!({
        "msgtype": "markdown",
        "markdown": {
            "content": truncate_utf8_bytes(markdown, MAX_MARKDOWN_BYTES),
        }
    });
    let r = host
        .http(
            HttpRequest {
                method: "POST".into(),
                url: webhook_url.trim().to_owned(),
                headers: vec![
                    ("Content-Type".into(), b"application/json".to_vec()),
                    (
                        "User-Agent".into(),
                        concat!("cpr-sentinel/", env!("CARGO_PKG_VERSION"))
                            .as_bytes()
                            .to_vec(),
                    ),
                ],
            },
            serde_json::to_vec(&payload).unwrap(),
        )
        .await?;
    let status = r.status;
    let body = r.body.collect(32 * 1024).await.unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(fault(format!("企业微信接口返回 HTTP {status}")));
    }
    if let Ok(v) = serde_json::from_slice::<Value>(&body)
        && let Some(code) = v["errcode"].as_i64()
        && code != 0
    {
        let msg = v["errmsg"].as_str().unwrap_or("未知错误");
        return Err(fault(format!("企业微信返回错误（{code}）：{msg}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_config_and_multi_schedules() {
        let mut cfg = WeComConfig::default();
        assert!(cfg.validate().is_ok());
        assert_eq!(cfg.effective_schedules().len(), 2);
        cfg.enabled = true;
        assert!(cfg.validate().is_err());
        cfg.webhook_url = "http://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=abc".into();
        assert!(cfg.validate().is_err());
        cfg.webhook_url = "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=abc".into();
        assert!(cfg.validate().is_ok());
        cfg.digest_schedules[0].time = "25:00".into();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn renders_presets_usage_windows_and_multi_dues() {
        let mut cfg = WeComConfig {
            enabled: true,
            digest_enabled: true,
            webhook_url: "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=abc".into(),
            ..Default::default()
        };
        let mut st = WeComState::default();
        let t0 = 1_798_500_000_000u64;
        cfg.sync_state_dues(None, &mut st, t0);
        assert_eq!(st.schedule_dues.len(), 2);
        assert!(st.next_digest_due.is_some());

        let slot = &cfg.digest_schedules[0];
        let mut vars = BTreeMap::new();
        vars.insert("slot_name".into(), slot.name.clone());
        vars.insert("now_date".into(), "2026-12-29".into());
        vars.insert("now_time".into(), "08:30".into());
        vars.insert("usage_window_label".into(), "昨日全天（12-28）".into());
        vars.insert("usage_usd".into(), "$142.80".into());
        vars.insert("usage_requests".into(), "3,210".into());
        vars.insert("usage_tokens".into(), "215.4M".into());
        vars.insert("pro_total".into(), "6".into());
        vars.insert("pro_normal".into(), "5".into());
        vars.insert("pro_degraded".into(), "1".into());
        vars.insert("plus_total".into(), "30".into());
        vars.insert("plus_normal".into(), "28".into());
        vars.insert("plus_degraded".into(), "2".into());
        vars.insert("quota_remaining_limited".into(), "$1,250".into());
        vars.insert("quota_remaining_unlimited".into(), "$1,480".into());

        cfg.digest_schedules[0].report_mode = "brief".into();
        let md = render_digest_markdown(&cfg, &cfg.digest_schedules[0], &vars);
        assert!(md.contains("早报 · 昨日总结"));
        assert!(md.contains("昨日全天（12-28）"));
        assert!(md.contains("$142.80"));
        assert!(md.contains("Pro号：**6**"));

        // Editable brief/standard preset overrides take effect immediately.
        cfg.brief_template = "自定义精简：{{usage_usd}} / {{pro_total}}".into();
        let overridden = render_digest_markdown(&cfg, &cfg.digest_schedules[0], &vars);
        assert_eq!(overridden, "自定义精简：$142.80 / 6");

        // Real usage subtracts test metering key traffic cleanly.
        let real = build_real_window_stats(
            RawUsageReading {
                available: true,
                usd: 3044.0,
                tokens: 3_130_000_000,
                requests: 26_703,
                input_tokens: 3_100_000_000,
                cached_tokens: 2_900_000_000,
            },
            Some(RawUsageReading {
                available: true,
                usd: 44.0,
                tokens: 50_000_000,
                requests: 1_703,
                input_tokens: 48_000_000,
                cached_tokens: 20_000_000,
            }),
            "今日截至当前".into(),
        );
        assert!((real.usd - 3000.0).abs() < 1e-6);
        assert_eq!(real.requests, 25_000);
        assert_eq!(real.tokens, 3_080_000_000);
        assert!((real.test_usd - 44.0).abs() < 1e-6);
        assert!((real.all_usd - 3044.0).abs() < 1e-6);
        assert!(real.cache_hit_rate().unwrap() > 94.0);

        let ev = render_event_markdown(
            &cfg,
            RecoveryOutcome::EnteredDegraded,
            "alice@example.com",
            "tibo探针答错",
            t0,
        )
        .unwrap();
        assert!(ev.contains("账号确认降智"));
    }

    #[test]
    fn digest_limited_quota_respects_7d_limit_percent() {
        let cfg = Config::default();
        let accounts = vec![
            // Pro 500 ($2800), 2% used, 85% 7d cap -> unlimited max 2800 / rem 2744; limited max 2380 / rem 2324.
            Account {
                id: "a1".into(),
                name: "pro500-capped".into(),
                enabled: true,
                status: "normal".into(),
                plan_type: Some("pro500".into()),
                supported: true,
                quota_7d_used: Some(2.0),
                quota_7d_limit_percent: Some(85),
                usage_cost_usd: Some(130.98),
                ..Default::default()
            },
            // Plus ($70), 88% used, 85% 7d cap -> exceeded cap so limited rem = 0 while unlimited rem = 8.4.
            Account {
                id: "a2".into(),
                name: "plus-over-cap".into(),
                enabled: true,
                status: "normal".into(),
                plan_type: Some("plus".into()),
                supported: true,
                quota_7d_used: Some(88.0),
                quota_7d_limit_percent: Some(85),
                usage_cost_usd: None,
                ..Default::default()
            },
            // Plus ($70), paused -> limited max & rem both 0; unlimited max 70 / rem 35.
            Account {
                id: "a3".into(),
                name: "plus-paused".into(),
                enabled: true,
                status: "quota_paused".into(),
                plan_type: Some("plus".into()),
                supported: true,
                quota_7d_used: Some(50.0),
                quota_7d_limit_percent: Some(85),
                ..Default::default()
            },
        ];
        let health_map = BTreeMap::new();
        let usage_pair = WeComUsagePair::default();
        let slot = cfg.wecom.digest_schedules[0].clone();
        let vars = build_digest_vars(
            &cfg,
            &accounts,
            &health_map,
            0.0,
            &usage_pair,
            &slot,
            1_798_500_000_000,
        );
        // Unlimited max = 2800 + 70 + 70 = 2940 -> "$2,940"
        // Limited max   = 2800*0.85 + 70*0.85 + 0 = 2380 + 59.5 = 2439.5 -> "$2,440"
        // Unlimited rem = 2744 + 8.4 + 35 = 2787.4 -> "$2,787"
        // Limited rem   = 2324 + 0 + 0 = 2324 -> "$2,324"
        assert_eq!(
            vars.get("quota_max_unlimited").map(String::as_str),
            Some("$2,940")
        );
        assert_eq!(
            vars.get("quota_max_limited").map(String::as_str),
            Some("$2,440")
        );
        assert_eq!(
            vars.get("quota_remaining_unlimited").map(String::as_str),
            Some("$2,787")
        );
        assert_eq!(
            vars.get("quota_remaining_limited").map(String::as_str),
            Some("$2,324")
        );
    }
}
