//! Account health timeline (blip-tolerant RLE) and 30-bar probe history.
use crate::{
    banks,
    domain::{DetectionMethod, Job},
    host::{self, fault},
    probe::preview_text,
};
use gateway_plugin_sdk::{PluginFault, client::HostClient};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const SHARDS: usize = 32;
const MAX_RUNS: usize = 400;
const MAX_BARS: usize = 30;
const INDEX_KEY: &str = "index";
const SHARD_BYTE_BUDGET: usize = 240_000;

fn shard_of(account_id: &str) -> usize {
    usize::from(u8::from_str_radix(&banks::hash(account_id.as_bytes())[..2], 16).unwrap()) % SHARDS
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct TimelineConfig {
    /// 正常段内可容忍的连续偶发错误次数（默认 2：即连续 3 次异常才切换为降智）。
    pub tolerant_errors: u32,
    /// 降智段后连续正常几次切换回正常段（默认 1）。
    pub recover_runs: u32,
    /// 短于该小时数的降智段不打断「连续正常」（默认 2，0 表示不忽略）。
    pub streak_ignore_hours: u32,
}

impl Default for TimelineConfig {
    fn default() -> Self {
        Self {
            tolerant_errors: 2,
            recover_runs: 1,
            streak_ignore_hours: 0,
        }
    }
}

impl TimelineConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.tolerant_errors > 10 {
            return Err("容错偶发异常次数须为 0 至 10".into());
        }
        if !(1..=10).contains(&self.recover_runs) {
            return Err("恢复正常所需连续轮数须为 1 至 10".into());
        }
        if self.streak_ignore_hours > 168 {
            return Err("连续正常忽略的短降智时长须为 0 至 168 小时".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RecoveryConfig {
    /// 启用降智号复活观察期（检测到恢复正常后继续观察满指定小时数才回归正常）。
    pub enabled: bool,
    /// 复活观察持续时长（小时，默认 24）。
    pub observe_hours: u32,
    /// 观察期内至少通过几轮检测才能正式回归正常（默认 3）。
    pub min_pass_rounds: u32,
    /// 观察期内允许的偶发概率错误次数（默认 1；超过则打回降智隔离）。
    pub observe_tolerant_errors: u32,
    /// 正式回归正常时自动重新启用账户调度。
    pub auto_enable_on_restore: bool,
    /// 正式回归正常时自动移回原分组或正常分组。
    pub auto_restore_group: bool,
}

impl Default for RecoveryConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            observe_hours: 24,
            min_pass_rounds: 3,
            observe_tolerant_errors: 1,
            auto_enable_on_restore: true,
            auto_restore_group: true,
        }
    }
}

impl RecoveryConfig {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=720).contains(&self.observe_hours) {
            return Err("复活观察时长须为 1 至 720 小时".into());
        }
        if !(1..=100).contains(&self.min_pass_rounds) {
            return Err("观察期最少通过轮数须为 1 至 100".into());
        }
        if self.observe_tolerant_errors > 5 {
            return Err("观察期偶发容错次数须为 0 至 5".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct QuotaEstimateConfig {
    pub enabled: bool,
    /// 快到期提醒天数（1–365，默认 7 天）。
    pub expiry_warn_days: u32,
    /// 当 7 天已用比例超过 3% 且有实际费用时，按「费用 ÷ 已用比例」反推总额度。
    pub estimate_from_usage: bool,
    /// 按停调/不可调度限制计算「按限制最大额度」与「剩余可用（按限制）」。
    pub use_limit: bool,
    /// 顶部 Plus/Pro 正常/降智划分方式：`verdict`（检测状态）或 `group`（分组）。
    pub count_by: String,
    /// 顶部「今日使用」默认统计口径：`real`（真实用量，排除计量 Key 测试流量）、`all`（全部）或 `test`（仅测试）。
    #[serde(default = "default_today_usage_mode")]
    pub today_usage_mode: String,
    /// 各套餐默认 7 天总额度假设值（美元）。
    pub plan_quota: BTreeMap<String, f64>,
}

pub fn default_today_usage_mode() -> String {
    "real".into()
}

pub fn default_plan_quota() -> BTreeMap<String, f64> {
    [
        ("plus", 70.0),
        ("team", 70.0),
        ("team5x", 350.0),
        ("pro", 1100.0),
        ("pro100", 550.0),
        ("pro200", 1100.0),
        ("pro500", 2800.0),
        ("go", 30.0),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect()
}

fn legacy_default_plan_quota() -> BTreeMap<String, f64> {
    [
        ("plus", 45.0),
        ("team", 50.0),
        ("pro", 250.0),
        ("pro100", 150.0),
        ("pro200", 250.0),
        ("pro500", 500.0),
        ("go", 20.0),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect()
}

impl Default for QuotaEstimateConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            expiry_warn_days: 7,
            estimate_from_usage: true,
            use_limit: true,
            count_by: "verdict".into(),
            today_usage_mode: default_today_usage_mode(),
            plan_quota: default_plan_quota(),
        }
    }
}

impl QuotaEstimateConfig {
    /// 当历史配置仍停留在旧版未修改的默认套餐基准值时，平滑升级至新版默认值。
    pub fn migrate_legacy_defaults(&mut self) -> bool {
        if self.plan_quota == legacy_default_plan_quota() {
            self.plan_quota = default_plan_quota();
            return true;
        }
        false
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(1..=365).contains(&self.expiry_warn_days) {
            return Err("快到期提醒天数须为 1 至 365 天".into());
        }
        if !matches!(self.count_by.as_str(), "verdict" | "group") {
            return Err("额度统计账号划分方式须为 verdict 或 group".into());
        }
        if !matches!(self.today_usage_mode.as_str(), "real" | "all" | "test") {
            return Err("今日使用默认统计口径须为 real、all 或 test".into());
        }
        if self.plan_quota.len() > 32 {
            return Err("套餐 7 天额度配置最多 32 项".into());
        }
        for (plan, value) in &self.plan_quota {
            if plan.trim().is_empty() || !value.is_finite() || *value <= 0.0 || *value > 1_000_000.0
            {
                return Err(format!("套餐「{plan}」的 7 天额度须在 0–1000000 美元之间"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifecyclePhase {
    #[default]
    Normal,
    Degraded,
    Recovering,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RecoveryState {
    pub phase: LifecyclePhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entered_at: Option<u64>,
    #[serde(default)]
    pub pass_rounds: u32,
    #[serde(default)]
    pub error_blips: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_restored_at: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryOutcome {
    Unchanged,
    EnteredDegraded,
    EnteredRecovering,
    ProgressedRecovering,
    GraduatedToNormal,
    RelapsedToDegraded,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SubscriptionCache {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub will_renew: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_period: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_currency: Option<String>,
    pub checked_at: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Normal,
    Degraded,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineRun {
    pub state: RunState,
    pub start: u64,
    pub last: u64,
    pub count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarOutcome {
    Pass,
    Fail,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeBar {
    pub at: u64,
    pub outcome: BarOutcome,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default)]
    pub elapsed_ms: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preview: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AccountHealthRecord {
    pub runs: Vec<TimelineRun>,
    pub bars: BTreeMap<String, Vec<ProbeBar>>,
    pub bar_names: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_suite_passed: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_suite_total: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_at: Option<u64>,
    #[serde(default)]
    pub recovery: RecoveryState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription: Option<SubscriptionCache>,
    /// 用户在 UI 中手动标记的续订开关（优先于上游 personal-info 自动同步值）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renew_override: Option<bool>,
    /// 用户在 UI 中手动标记的充值账单地区（如 美区 / 土区 / 智利，优先于账单币种自动识别）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_override: Option<String>,
}

impl AccountHealthRecord {
    fn push_run(&mut self, state: RunState, at: u64) {
        if let Some(last) = self.runs.last_mut()
            && last.state == state
        {
            last.last = last.last.max(at);
            last.count = last.count.saturating_add(1);
            return;
        }
        self.runs.push(TimelineRun {
            state,
            start: at,
            last: at,
            count: 1,
        });
        if self.runs.len() > MAX_RUNS {
            let drain = self.runs.len() - MAX_RUNS;
            self.runs.drain(..drain);
        }
    }

    fn push_bar(&mut self, key: &str, name: &str, bar: ProbeBar) {
        self.bar_names.insert(key.to_owned(), name.to_owned());
        let list = self.bars.entry(key.to_owned()).or_default();
        list.push(bar);
        if list.len() > MAX_BARS {
            let drain = list.len() - MAX_BARS;
            list.drain(..drain);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineSegment {
    pub state: RunState,
    pub start: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<u64>,
    pub last: u64,
    pub rounds: u32,
    #[serde(default)]
    pub blips: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelinePending {
    pub state: RunState,
    pub count: u32,
    pub need: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeBarSeries {
    pub key: String,
    pub name: String,
    pub items: Vec<ProbeBar>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountHealthView {
    pub current_state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_since: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streak_since: Option<u64>,
    pub blips: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<TimelinePending>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite_passed: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite_total: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_at: Option<u64>,
    pub bars: Vec<ProbeBarSeries>,
    pub recent_segments: Vec<TimelineSegment>,
    pub recovery: RecoveryState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription: Option<SubscriptionCache>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renew_override: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_override: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountTimelineDetail {
    pub account_id: String,
    pub current_state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_since: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streak_since: Option<u64>,
    pub blips: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<TimelinePending>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite_passed: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite_total: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_at: Option<u64>,
    pub total_normal_ms: u64,
    pub total_degraded_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal_ratio: Option<f64>,
    pub switch_count: u32,
    pub segments: Vec<TimelineSegment>,
    pub bars: Vec<ProbeBarSeries>,
    pub recovery: RecoveryState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription: Option<SubscriptionCache>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renew_override: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_override: Option<String>,
}

/// Computes blip-tolerant segments from raw RLE runs.
/// In normal state, up to `tolerant_errors` consecutive degraded runs followed by
/// normal are folded into `blips` without interrupting the normal segment or streak.
pub fn project_timeline(
    runs: &[TimelineRun],
    cfg: &TimelineConfig,
) -> (Vec<TimelineSegment>, Option<TimelinePending>) {
    if runs.is_empty() {
        return (vec![], None);
    }
    let degrade_need = cfg.tolerant_errors.saturating_add(1).max(1);
    let recover_need = cfg.recover_runs.max(1);
    let mut segments: Vec<TimelineSegment> = vec![];
    let mut pending: Option<(RunState, u64, u64, u32)> = None;

    for run in runs {
        let Some(current) = segments.last_mut() else {
            segments.push(TimelineSegment {
                state: run.state,
                start: run.start,
                end: None,
                last: run.last,
                rounds: run.count,
                blips: 0,
            });
            continue;
        };
        if run.state == current.state {
            if let Some((_, _, _, pending_count)) = pending.take() {
                current.blips = current.blips.saturating_add(pending_count);
            }
            current.rounds = current.rounds.saturating_add(run.count);
            current.last = current.last.max(run.last);
            continue;
        }
        let need = match current.state {
            RunState::Normal => degrade_need,
            RunState::Degraded => recover_need,
        };
        let (p_start, p_last, p_count) = match pending {
            Some((state, start, last, count)) if state == run.state => {
                (start, last.max(run.last), count.saturating_add(run.count))
            }
            _ => (run.start, run.last, run.count),
        };
        if p_count >= need {
            current.end = Some(p_start);
            segments.push(TimelineSegment {
                state: run.state,
                start: p_start,
                end: None,
                last: p_last,
                rounds: p_count,
                blips: 0,
            });
            pending = None;
        } else {
            pending = Some((run.state, p_start, p_last, p_count));
        }
    }

    let pending_view = pending.map(|(state, _, _, count)| {
        let need = match state {
            RunState::Degraded => degrade_need,
            RunState::Normal => recover_need,
        };
        TimelinePending { state, count, need }
    });
    (segments, pending_view)
}

pub fn build_view(record: &AccountHealthRecord, cfg: &TimelineConfig) -> AccountHealthView {
    let (segments, pending) = project_timeline(&record.runs, cfg);
    let ignore_ms = u64::from(cfg.streak_ignore_hours) * 3_600_000;
    let (current_state, state_since, streak_since, blips) = match segments.last() {
        None => ("unknown".to_owned(), None, None, 0),
        Some(last) if last.state == RunState::Degraded => {
            ("degraded".to_owned(), Some(last.start), None, last.blips)
        }
        Some(last) => {
            let mut streak = last.start;
            let mut total_blips = last.blips;
            let mut idx = segments.len().saturating_sub(1);
            while idx >= 2 {
                let degraded = &segments[idx - 1];
                let prev_normal = &segments[idx - 2];
                let dur = degraded
                    .end
                    .unwrap_or(degraded.last)
                    .saturating_sub(degraded.start);
                if degraded.state == RunState::Degraded
                    && prev_normal.state == RunState::Normal
                    && ignore_ms > 0
                    && dur < ignore_ms
                {
                    streak = prev_normal.start;
                    total_blips = total_blips
                        .saturating_add(prev_normal.blips)
                        .saturating_add(degraded.rounds);
                    idx -= 2;
                } else {
                    break;
                }
            }
            (
                "normal".to_owned(),
                Some(last.start),
                Some(streak),
                total_blips,
            )
        }
    };
    let bars = record
        .bars
        .iter()
        .map(|(key, items)| ProbeBarSeries {
            key: key.clone(),
            name: record
                .bar_names
                .get(key)
                .cloned()
                .unwrap_or_else(|| key.clone()),
            items: items.clone(),
        })
        .collect();
    let keep = segments.len().saturating_sub(24);
    AccountHealthView {
        current_state,
        state_since,
        streak_since,
        blips,
        pending,
        suite_passed: record.last_suite_passed,
        suite_total: record.last_suite_total,
        last_at: record.last_at,
        bars,
        recent_segments: segments[keep..].to_vec(),
        recovery: record.recovery.clone(),
        subscription: record.subscription.clone(),
        renew_override: record.renew_override,
        region_override: record.region_override.clone(),
    }
}

pub fn build_timeline_detail(
    account_id: &str,
    record: Option<&AccountHealthRecord>,
    cfg: &TimelineConfig,
    now_ms: u64,
) -> AccountTimelineDetail {
    let empty = AccountHealthRecord::default();
    let rec = record.unwrap_or(&empty);
    let view = build_view(rec, cfg);
    let (segments, _) = project_timeline(&rec.runs, cfg);
    let mut total_normal_ms = 0u64;
    let mut total_degraded_ms = 0u64;
    for seg in &segments {
        let end = seg.end.unwrap_or_else(|| now_ms.max(seg.last));
        let dur = end.saturating_sub(seg.start);
        match seg.state {
            RunState::Normal => total_normal_ms = total_normal_ms.saturating_add(dur),
            RunState::Degraded => total_degraded_ms = total_degraded_ms.saturating_add(dur),
        }
    }
    let total_ms = total_normal_ms.saturating_add(total_degraded_ms);
    let normal_ratio = (total_ms > 0).then(|| (total_normal_ms as f64) * 100.0 / (total_ms as f64));
    let switch_count = segments.len().saturating_sub(1) as u32;
    AccountTimelineDetail {
        account_id: account_id.to_owned(),
        current_state: view.current_state,
        state_since: view.state_since,
        streak_since: view.streak_since,
        blips: view.blips,
        pending: view.pending,
        suite_passed: view.suite_passed,
        suite_total: view.suite_total,
        last_at: view.last_at,
        total_normal_ms,
        total_degraded_ms,
        normal_ratio,
        switch_count,
        segments,
        bars: view.bars,
        recovery: view.recovery,
        subscription: view.subscription,
        renew_override: view.renew_override,
        region_override: view.region_override,
    }
}

/// Advances the recovery observation state machine after a completed detection verdict.
pub fn advance_recovery(
    state: &mut RecoveryState,
    verdict: &str,
    cfg: &RecoveryConfig,
    at: u64,
) -> RecoveryOutcome {
    let is_degraded = verdict == "degraded";
    let is_normal = verdict == "no_match";
    if !is_degraded && !is_normal {
        return RecoveryOutcome::Unchanged;
    }
    if !cfg.enabled {
        let next = if is_degraded {
            LifecyclePhase::Degraded
        } else {
            LifecyclePhase::Normal
        };
        if state.phase != next {
            state.phase = next;
            state.entered_at = Some(at);
            state.pass_rounds = u32::from(is_normal);
            state.error_blips = 0;
            return if is_degraded {
                RecoveryOutcome::EnteredDegraded
            } else {
                RecoveryOutcome::GraduatedToNormal
            };
        }
        return RecoveryOutcome::Unchanged;
    }
    let observe_ms = u64::from(cfg.observe_hours) * 3_600_000;
    match state.phase {
        LifecyclePhase::Normal => {
            if is_degraded {
                state.phase = LifecyclePhase::Degraded;
                state.entered_at = Some(at);
                state.pass_rounds = 0;
                state.error_blips = 0;
                RecoveryOutcome::EnteredDegraded
            } else {
                RecoveryOutcome::Unchanged
            }
        }
        LifecyclePhase::Degraded => {
            if is_normal {
                state.phase = LifecyclePhase::Recovering;
                state.entered_at = Some(at);
                state.pass_rounds = 1;
                state.error_blips = 0;
                RecoveryOutcome::EnteredRecovering
            } else {
                RecoveryOutcome::Unchanged
            }
        }
        LifecyclePhase::Recovering => {
            if is_normal {
                state.pass_rounds = state.pass_rounds.saturating_add(1);
                let elapsed = at.saturating_sub(state.entered_at.unwrap_or(at));
                if elapsed >= observe_ms {
                    state.phase = LifecyclePhase::Normal;
                    state.entered_at = Some(at);
                    state.pass_rounds = 0;
                    state.error_blips = 0;
                    state.last_restored_at = Some(at);
                    RecoveryOutcome::GraduatedToNormal
                } else {
                    RecoveryOutcome::ProgressedRecovering
                }
            } else {
                state.error_blips = state.error_blips.saturating_add(1);
                if state.error_blips > cfg.observe_tolerant_errors {
                    state.phase = LifecyclePhase::Degraded;
                    state.entered_at = Some(at);
                    state.pass_rounds = 0;
                    state.error_blips = 0;
                    RecoveryOutcome::RelapsedToDegraded
                } else {
                    RecoveryOutcome::ProgressedRecovering
                }
            }
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct HealthIndex {
    shards: BTreeSet<usize>,
}

#[derive(Default)]
struct ShardBucket {
    entries: BTreeMap<String, AccountHealthRecord>,
    version: Option<u64>,
    dirty: bool,
}

pub struct HealthStore {
    index: HealthIndex,
    index_version: Option<u64>,
    index_dirty: bool,
    shards: Vec<ShardBucket>,
    loaded: bool,
    revision: u64,
}

impl Default for HealthStore {
    fn default() -> Self {
        Self {
            index: HealthIndex::default(),
            index_version: None,
            index_dirty: false,
            shards: (0..SHARDS).map(|_| ShardBucket::default()).collect(),
            loaded: false,
            revision: 0,
        }
    }
}

impl HealthStore {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    pub fn invalidate(&mut self) {
        self.loaded = false;
    }

    pub async fn load(&mut self, host: &HostClient) -> Result<(), PluginFault> {
        if self.loaded {
            return Ok(());
        }
        self.index = HealthIndex::default();
        self.index_version = None;
        self.index_dirty = false;
        for bucket in &mut self.shards {
            bucket.entries.clear();
            bucket.version = None;
            bucket.dirty = false;
        }
        if let Some(record) = host::state_get(host, "health", INDEX_KEY).await? {
            self.index =
                serde_json::from_value(record.value).map_err(|_| fault("健康状态索引格式错误"))?;
            self.index_version = Some(record.version);
        }
        for &shard in &self.index.shards {
            if shard >= SHARDS {
                continue;
            }
            if let Some(record) = host::state_get(host, "health", &format!("shard-{shard}")).await?
            {
                let bucket = &mut self.shards[shard];
                bucket.entries = serde_json::from_value(record.value)
                    .map_err(|_| fault("健康状态分片格式错误"))?;
                bucket.version = Some(record.version);
            }
        }
        self.loaded = true;
        Ok(())
    }

    pub fn phase_of(&self, account_id: &str) -> LifecyclePhase {
        let shard = shard_of(account_id);
        self.shards[shard]
            .entries
            .get(account_id)
            .map(|r| r.recovery.phase)
            .unwrap_or(LifecyclePhase::Normal)
    }

    pub fn subscription_missing_expiry(&self, account_id: &str) -> bool {
        let shard = shard_of(account_id);
        self.shards[shard]
            .entries
            .get(account_id)
            .and_then(|r| r.subscription.as_ref())
            .and_then(|sub| sub.expires_at.as_deref())
            .is_none_or(|s| s.trim().is_empty())
    }

    pub fn subscription_needs_sync(
        &self,
        account_id: &str,
        now_ms: u64,
        normal_ttl_ms: u64,
        missing_ttl_ms: u64,
    ) -> bool {
        let shard = shard_of(account_id);
        let Some(sub) = self.shards[shard]
            .entries
            .get(account_id)
            .and_then(|r| r.subscription.as_ref())
        else {
            return true;
        };
        let ttl = if sub
            .expires_at
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
        {
            missing_ttl_ms
        } else {
            normal_ttl_ms
        };
        now_ms.saturating_sub(sub.checked_at) >= ttl
    }

    pub async fn save_subscription(
        &mut self,
        host: &HostClient,
        account_id: &str,
        sub: SubscriptionCache,
    ) -> Result<(), PluginFault> {
        self.load(host).await?;
        let shard = shard_of(account_id);
        let bucket = &mut self.shards[shard];
        let record = bucket.entries.entry(account_id.to_owned()).or_default();
        record.subscription = Some(sub);
        bucket.dirty = true;
        if self.index.shards.insert(shard) {
            self.index_dirty = true;
        }
        self.save_dirty(host).await?;
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    pub async fn set_renew_override(
        &mut self,
        host: &HostClient,
        account_id: &str,
        will_renew: Option<bool>,
    ) -> Result<(), PluginFault> {
        self.load(host).await?;
        let shard = shard_of(account_id);
        let bucket = &mut self.shards[shard];
        let record = bucket.entries.entry(account_id.to_owned()).or_default();
        record.renew_override = will_renew;
        bucket.dirty = true;
        if self.index.shards.insert(shard) {
            self.index_dirty = true;
        }
        self.save_dirty(host).await?;
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    pub async fn set_region_overrides(
        &mut self,
        host: &HostClient,
        account_ids: &[String],
        region: Option<String>,
    ) -> Result<(), PluginFault> {
        self.load(host).await?;
        for account_id in account_ids {
            let shard = shard_of(account_id);
            let bucket = &mut self.shards[shard];
            let record = bucket.entries.entry(account_id.to_owned()).or_default();
            record.region_override = region.clone();
            bucket.dirty = true;
            if self.index.shards.insert(shard) {
                self.index_dirty = true;
            }
        }
        if !account_ids.is_empty() {
            self.save_dirty(host).await?;
            self.revision = self.revision.saturating_add(1);
        }
        Ok(())
    }

    pub fn timeline_of(
        &self,
        account_id: &str,
        cfg: &TimelineConfig,
        now_ms: u64,
    ) -> AccountTimelineDetail {
        build_timeline_detail(account_id, self.record_of(account_id), cfg, now_ms)
    }

    pub async fn set_manual_phase(
        &mut self,
        host: &HostClient,
        account_ids: &[String],
        phase: LifecyclePhase,
        at: u64,
    ) -> Result<(), PluginFault> {
        if account_ids.is_empty() {
            return Ok(());
        }
        self.load(host).await?;
        for account_id in account_ids {
            let shard = shard_of(account_id);
            let bucket = &mut self.shards[shard];
            let record = bucket.entries.entry(account_id.clone()).or_default();
            record.recovery.phase = phase;
            record.recovery.entered_at = Some(at);
            record.recovery.pass_rounds = 0;
            record.recovery.error_blips = 0;
            if phase == LifecyclePhase::Normal {
                record.recovery.last_restored_at = Some(at);
            }
            bucket.dirty = true;
            if self.index.shards.insert(shard) {
                self.index_dirty = true;
            }
        }
        self.save_dirty(host).await?;
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    pub async fn record_job(
        &mut self,
        host: &HostClient,
        job: &Job,
        recovery_cfg: &RecoveryConfig,
        at: u64,
    ) -> Result<RecoveryOutcome, PluginFault> {
        if job.status != "completed" || !matches!(job.verdict.as_str(), "no_match" | "degraded") {
            return Ok(RecoveryOutcome::Unchanged);
        }
        self.load(host).await?;
        let shard = shard_of(&job.account_id);
        let bucket = &mut self.shards[shard];
        let record = bucket.entries.entry(job.account_id.clone()).or_default();
        let run_state = if job.verdict == "degraded" {
            RunState::Degraded
        } else {
            RunState::Normal
        };
        record.push_run(run_state, at);
        record.last_at = Some(at);
        let outcome = advance_recovery(&mut record.recovery, &job.verdict, recovery_cfg, at);

        let mut recorded_probe_cases = false;
        if let Some(round) = job
            .rounds
            .iter()
            .rev()
            .find(|r| !r.probe_results.is_empty())
        {
            recorded_probe_cases = true;
            let mut verdict_total = 0u32;
            let mut verdict_passed = 0u32;
            for item in &round.probe_results {
                let outcome = if item.error.is_some() {
                    BarOutcome::Error
                } else if item.passed {
                    BarOutcome::Pass
                } else {
                    BarOutcome::Fail
                };
                if item.role == crate::probe::ProbeRole::Verdict {
                    verdict_total += 1;
                    if item.passed && item.error.is_none() {
                        verdict_passed += 1;
                    }
                }
                let preview = item
                    .error
                    .as_deref()
                    .map(|e| preview_text(e, 600))
                    .unwrap_or_else(|| preview_text(&item.answer_preview, 600));
                record.push_bar(
                    &item.case_id,
                    &item.case_name,
                    ProbeBar {
                        at: item.at,
                        outcome,
                        model: item.model.clone(),
                        elapsed_ms: item.elapsed_ms,
                        preview,
                        job_id: Some(job.id.clone()),
                    },
                );
            }
            if verdict_total > 0 {
                record.last_suite_passed = Some(verdict_passed);
                record.last_suite_total = Some(verdict_total);
            }
        }
        if !recorded_probe_cases {
            let method = job
                .rounds
                .last()
                .and_then(|r| r.method)
                .unwrap_or(job.config.methods()[0]);
            let (key, name, model) = match method {
                DetectionMethod::Fingerprint => (
                    "__fingerprint__",
                    "指纹检测",
                    job.config.request_model.clone(),
                ),
                DetectionMethod::Audio => (
                    "__audio__",
                    "音频检测",
                    job.config.effective_probe_model().to_owned(),
                ),
                DetectionMethod::TopP => (
                    "__top_p__",
                    "top_p 检测",
                    job.config.effective_probe_model().to_owned(),
                ),
                DetectionMethod::Probe => (
                    "__probe__",
                    "题库检测",
                    job.config.effective_probe_model().to_owned(),
                ),
            };
            let elapsed_ms = job
                .attempts
                .last()
                .and_then(|a| a.diagnostics.as_ref())
                .map_or(0, |d| d.elapsed_ms);
            record.push_bar(
                key,
                name,
                ProbeBar {
                    at,
                    outcome: if run_state == RunState::Normal {
                        BarOutcome::Pass
                    } else {
                        BarOutcome::Fail
                    },
                    model,
                    elapsed_ms,
                    preview: preview_text(&job.message, 600),
                    job_id: Some(job.id.clone()),
                },
            );
            record.last_suite_passed = Some(u32::from(run_state == RunState::Normal));
            record.last_suite_total = Some(1);
        }

        bucket.dirty = true;
        if self.index.shards.insert(shard) {
            self.index_dirty = true;
        }
        self.save_dirty(host).await?;
        self.revision = self.revision.saturating_add(1);
        Ok(outcome)
    }

    /// 任务因上游报错/超时失败时，仅在探针色条追加报错格供排查，不改变当前正常/降智状态。
    pub async fn record_error_bar(
        &mut self,
        host: &HostClient,
        job: &Job,
        at: u64,
    ) -> Result<(), PluginFault> {
        if job.status != "failed" {
            return Ok(());
        }
        self.load(host).await?;
        let shard = shard_of(&job.account_id);
        let bucket = &mut self.shards[shard];
        let record = bucket.entries.entry(job.account_id.clone()).or_default();

        let last_attempt = job.attempts.last();
        let elapsed_ms = last_attempt
            .and_then(|a| a.diagnostics.as_ref())
            .map_or(0, |d| d.elapsed_ms);
        let err_detail = last_attempt
            .and_then(|a| a.error.as_deref())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&job.message);
        let method = job
            .rounds
            .last()
            .and_then(|r| r.method)
            .unwrap_or(job.config.methods()[0]);
        let (key, name, model): (String, String, String) = if method == DetectionMethod::Probe {
            if let Some(case) = job.config.probe_cases.iter().find(|c| c.enabled) {
                let m = if !case.model.trim().is_empty() {
                    case.model.trim().to_owned()
                } else {
                    job.config.effective_probe_model().to_owned()
                };
                (case.id.clone(), case.name.clone(), m)
            } else {
                (
                    "__probe__".into(),
                    "题库检测".into(),
                    job.config.effective_probe_model().to_owned(),
                )
            }
        } else {
            match method {
                DetectionMethod::Fingerprint => (
                    "__fingerprint__".into(),
                    "指纹检测".into(),
                    job.config.request_model.clone(),
                ),
                DetectionMethod::Audio => (
                    "__audio__".into(),
                    "音频检测".into(),
                    job.config.effective_probe_model().to_owned(),
                ),
                DetectionMethod::TopP => (
                    "__top_p__".into(),
                    "top_p 检测".into(),
                    job.config.effective_probe_model().to_owned(),
                ),
                DetectionMethod::Probe => unreachable!(),
            }
        };
        record.push_bar(
            &key,
            &name,
            ProbeBar {
                at,
                outcome: BarOutcome::Error,
                model,
                elapsed_ms,
                preview: preview_text(err_detail, 600),
                job_id: Some(job.id.clone()),
            },
        );
        bucket.dirty = true;
        if self.index.shards.insert(shard) {
            self.index_dirty = true;
        }
        self.save_dirty(host).await?;
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    async fn save_dirty(&mut self, host: &HostClient) -> Result<(), PluginFault> {
        for (shard, bucket) in self
            .shards
            .iter_mut()
            .enumerate()
            .filter(|(_, bucket)| bucket.dirty)
        {
            while serde_json::to_vec(&bucket.entries).unwrap().len() > SHARD_BYTE_BUDGET {
                let trimmed = bucket.entries.values_mut().any(|rec| {
                    if rec.runs.len() > 30 {
                        let cut = rec.runs.len() / 2;
                        rec.runs.drain(..cut);
                        true
                    } else if let Some(bars) = rec.bars.values_mut().find(|v| v.len() > 10) {
                        bars.drain(..5);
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
                    "health",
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
                host::state_put(host, "health", INDEX_KEY, &self.index, self.index_version).await?,
            );
            self.index_dirty = false;
        }
        Ok(())
    }

    pub fn snapshot(&self, cfg: &TimelineConfig) -> BTreeMap<String, AccountHealthView> {
        let mut out = BTreeMap::new();
        for bucket in &self.shards {
            for (account_id, record) in &bucket.entries {
                out.insert(account_id.clone(), build_view(record, cfg));
            }
        }
        out
    }

    pub fn record_of(&self, account_id: &str) -> Option<&AccountHealthRecord> {
        let shard = shard_of(account_id);
        self.shards[shard].entries.get(account_id)
    }

    pub fn export_all(&self) -> BTreeMap<String, AccountHealthRecord> {
        let mut out = BTreeMap::new();
        for bucket in &self.shards {
            for (k, v) in &bucket.entries {
                out.insert(k.clone(), v.clone());
            }
        }
        out
    }

    pub async fn upsert_records(
        &mut self,
        host: &HostClient,
        records: BTreeMap<String, AccountHealthRecord>,
    ) -> Result<(), PluginFault> {
        if records.is_empty() {
            return Ok(());
        }
        self.load(host).await?;
        for (account_id, mut incoming) in records {
            let shard = shard_of(&account_id);
            let bucket = &mut self.shards[shard];
            if incoming.runs.len() > MAX_RUNS {
                let cut = incoming.runs.len() - MAX_RUNS;
                incoming.runs.drain(..cut);
            }
            for bars in incoming.bars.values_mut() {
                if bars.len() > MAX_BARS {
                    let cut = bars.len() - MAX_BARS;
                    bars.drain(..cut);
                }
            }
            bucket.entries.insert(account_id, incoming);
            bucket.dirty = true;
            if self.index.shards.insert(shard) {
                self.index_dirty = true;
            }
        }
        self.save_dirty(host).await?;
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(state: RunState, start_h: u64, count: u32) -> TimelineRun {
        let start = start_h * 3_600_000;
        TimelineRun {
            state,
            start,
            last: start + u64::from(count.saturating_sub(1)) * 600_000,
            count,
        }
    }

    #[test]
    fn tolerates_one_or_two_probabilistic_errors_without_breaking_normal_streak() {
        let cfg = TimelineConfig {
            tolerant_errors: 2,
            recover_runs: 1,
            streak_ignore_hours: 2,
        };
        let runs = vec![
            run(RunState::Normal, 1, 5),
            run(RunState::Degraded, 6, 2), // 2 probabilistic errors -> tolerated!
            run(RunState::Normal, 7, 4),
        ];
        let (segments, pending) = project_timeline(&runs, &cfg);
        assert!(pending.is_none());
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].state, RunState::Normal);
        assert_eq!(segments[0].start, 3_600_000);
        assert_eq!(segments[0].rounds, 9);
        assert_eq!(segments[0].blips, 2);
    }

    #[test]
    fn flips_to_degraded_once_errors_exceed_tolerance() {
        let cfg = TimelineConfig {
            tolerant_errors: 2,
            recover_runs: 1,
            streak_ignore_hours: 2,
        };
        let runs = vec![
            run(RunState::Normal, 1, 4),
            run(RunState::Degraded, 5, 3), // 3 consecutive errors -> exceeds tolerance 2
        ];
        let (segments, pending) = project_timeline(&runs, &cfg);
        assert!(pending.is_none());
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].state, RunState::Normal);
        assert_eq!(segments[1].state, RunState::Degraded);
        assert_eq!(segments[1].start, 5 * 3_600_000);
    }

    #[test]
    fn exposes_pending_when_errors_are_under_tolerance_at_tail() {
        let cfg = TimelineConfig::default();
        let runs = vec![run(RunState::Normal, 1, 3), run(RunState::Degraded, 4, 1)];
        let (segments, pending) = project_timeline(&runs, &cfg);
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].state, RunState::Normal);
        assert_eq!(
            pending,
            Some(TimelinePending {
                state: RunState::Degraded,
                count: 1,
                need: 3,
            })
        );
    }

    #[test]
    fn bridges_short_degraded_segment_in_streak_since() {
        let cfg = TimelineConfig {
            tolerant_errors: 0,
            recover_runs: 1,
            streak_ignore_hours: 2,
        };
        let record = AccountHealthRecord {
            runs: vec![
                run(RunState::Normal, 1, 3),
                run(RunState::Degraded, 4, 1), // 1h degraded (< 2h)
                run(RunState::Normal, 5, 3),
            ],
            ..Default::default()
        };
        let view = build_view(&record, &cfg);
        assert_eq!(view.current_state, "normal");
        assert_eq!(view.state_since, Some(5 * 3_600_000));
        assert_eq!(view.streak_since, Some(3_600_000));
    }

    #[test]
    fn recovery_observation_requires_duration_and_rounds_and_tolerates_blip() {
        let cfg = RecoveryConfig {
            enabled: true,
            observe_hours: 24,
            min_pass_rounds: 3,
            observe_tolerant_errors: 1,
            auto_enable_on_restore: true,
            auto_restore_group: true,
        };
        let mut s = RecoveryState::default();
        let h = |n: u64| n * 3_600_000;
        assert_eq!(
            advance_recovery(&mut s, "degraded", &cfg, h(1)),
            RecoveryOutcome::EnteredDegraded
        );
        assert_eq!(s.phase, LifecyclePhase::Degraded);
        assert_eq!(
            advance_recovery(&mut s, "no_match", &cfg, h(10)),
            RecoveryOutcome::EnteredRecovering
        );
        assert_eq!(s.phase, LifecyclePhase::Recovering);
        assert_eq!(s.pass_rounds, 1);
        // 1 probabilistic error in observation is tolerated
        assert_eq!(
            advance_recovery(&mut s, "degraded", &cfg, h(15)),
            RecoveryOutcome::ProgressedRecovering
        );
        assert_eq!(s.phase, LifecyclePhase::Recovering);
        assert_eq!(s.error_blips, 1);
        // Pass 2 at +12h: not yet 24h
        assert_eq!(
            advance_recovery(&mut s, "no_match", &cfg, h(22)),
            RecoveryOutcome::ProgressedRecovering
        );
        assert_eq!(s.phase, LifecyclePhase::Recovering);
        // Pass 3 at +24h (h(34) - h(10) = 24h) and 3 pass rounds -> graduates!
        assert_eq!(
            advance_recovery(&mut s, "no_match", &cfg, h(34)),
            RecoveryOutcome::GraduatedToNormal
        );
        assert_eq!(s.phase, LifecyclePhase::Normal);
        assert_eq!(s.last_restored_at, Some(h(34)));
    }

    #[test]
    fn recovery_relapses_when_errors_exceed_tolerance() {
        let cfg = RecoveryConfig {
            enabled: true,
            observe_hours: 24,
            min_pass_rounds: 2,
            observe_tolerant_errors: 1,
            ..Default::default()
        };
        let mut s = RecoveryState {
            phase: LifecyclePhase::Recovering,
            entered_at: Some(0),
            pass_rounds: 1,
            error_blips: 1,
            last_restored_at: None,
        };
        assert_eq!(
            advance_recovery(&mut s, "degraded", &cfg, 3_600_000),
            RecoveryOutcome::RelapsedToDegraded
        );
        assert_eq!(s.phase, LifecyclePhase::Degraded);
    }

    #[test]
    fn caps_probe_bars_at_thirty() {
        let mut record = AccountHealthRecord::default();
        for i in 0..40u64 {
            record.push_bar(
                "tibo",
                "tibo探针",
                ProbeBar {
                    at: i,
                    outcome: BarOutcome::Pass,
                    model: "gpt-6.3-astra".into(),
                    elapsed_ms: 500,
                    preview: "ok".into(),
                    job_id: None,
                },
            );
        }
        let bars = &record.bars["tibo"];
        assert_eq!(bars.len(), 30);
        assert_eq!(bars[0].at, 10);
        assert_eq!(bars[29].at, 39);
    }

    #[test]
    fn quota_estimate_migrates_only_untouched_legacy_defaults() {
        let mut legacy = QuotaEstimateConfig {
            plan_quota: legacy_default_plan_quota(),
            ..Default::default()
        };
        assert!(legacy.migrate_legacy_defaults());
        assert_eq!(legacy.plan_quota.get("plus"), Some(&70.0));
        assert_eq!(legacy.plan_quota.get("pro100"), Some(&550.0));
        assert_eq!(legacy.plan_quota.get("pro200"), Some(&1100.0));
        assert_eq!(legacy.plan_quota.get("pro500"), Some(&2800.0));

        let mut custom = QuotaEstimateConfig {
            plan_quota: legacy_default_plan_quota(),
            ..Default::default()
        };
        custom.plan_quota.insert("plus".into(), 99.0);
        assert!(!custom.migrate_legacy_defaults());
        assert_eq!(custom.plan_quota.get("plus"), Some(&99.0));
    }

    #[test]
    fn subscription_needs_sync_retries_missing_expiry_sooner() {
        let mut store = HealthStore::default();
        let base = 10_000_000u64;
        let normal_ttl = 12 * 3_600_000;
        let missing_ttl = 30 * 60_000;

        assert!(store.subscription_missing_expiry("a"));
        assert!(store.subscription_needs_sync("a", base, normal_ttl, missing_ttl));

        let shard = shard_of("a");
        store.shards[shard].entries.insert(
            "a".into(),
            AccountHealthRecord {
                subscription: Some(SubscriptionCache {
                    expires_at: None,
                    will_renew: None,
                    billing_period: None,
                    billing_currency: None,
                    checked_at: base,
                }),
                ..Default::default()
            },
        );
        assert!(store.subscription_missing_expiry("a"));
        assert!(!store.subscription_needs_sync("a", base + 10 * 60_000, normal_ttl, missing_ttl));
        assert!(store.subscription_needs_sync("a", base + 31 * 60_000, normal_ttl, missing_ttl));

        store.shards[shard]
            .entries
            .get_mut("a")
            .unwrap()
            .subscription = Some(SubscriptionCache {
            expires_at: Some("2027-01-15T00:00:00Z".into()),
            will_renew: Some(true),
            billing_period: Some("monthly".into()),
            billing_currency: Some("USD".into()),
            checked_at: base,
        });
        assert!(!store.subscription_missing_expiry("a"));
        assert!(!store.subscription_needs_sync("a", base + 2 * 3_600_000, normal_ttl, missing_ttl));
        assert!(store.subscription_needs_sync("a", base + 13 * 3_600_000, normal_ttl, missing_ttl));
    }
}
