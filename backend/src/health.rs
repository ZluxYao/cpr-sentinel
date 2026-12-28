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
            streak_ignore_hours: 2,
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
        Some(last) if last.state == RunState::Degraded => (
            "degraded".to_owned(),
            Some(last.start),
            None,
            last.blips,
        ),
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
            ("normal".to_owned(), Some(last.start), Some(streak), total_blips)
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
    let keep = segments.len().saturating_sub(6);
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

    pub async fn record_job(
        &mut self,
        host: &HostClient,
        job: &Job,
        at: u64,
    ) -> Result<(), PluginFault> {
        if job.status != "completed" || !matches!(job.verdict.as_str(), "no_match" | "degraded") {
            return Ok(());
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
                    .map(|e| preview_text(e, 160))
                    .unwrap_or_else(|| preview_text(&item.answer_preview, 160));
                record.push_bar(
                    &item.case_id,
                    &item.case_name,
                    ProbeBar {
                        at: item.at,
                        outcome,
                        model: item.model.clone(),
                        elapsed_ms: item.elapsed_ms,
                        preview,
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
                    preview: preview_text(&job.message, 160),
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
                host::state_put(host, "health", INDEX_KEY, &self.index, self.index_version)
                    .await?,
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
        let runs = vec![
            run(RunState::Normal, 1, 3),
            run(RunState::Degraded, 4, 1),
        ];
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
                },
            );
        }
        let bars = &record.bars["tibo"];
        assert_eq!(bars.len(), 30);
        assert_eq!(bars[0].at, 10);
        assert_eq!(bars[29].at, 39);
    }
}
