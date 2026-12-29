//! Permanent account lifecycle profiles, plan evolution, lifetime output,
//! deletion archival, sub2api/account-monitor migration, and portable snapshots.
use crate::{
    banks,
    domain::{Account, Config},
    health::{
        AccountHealthRecord, HealthStore, ProbeBar, RecoveryOutcome, RunState, SubscriptionCache,
        TimelineConfig, TimelineRun, TimelineSegment, project_timeline,
    },
    host::{self, fault},
    naming::normalize_plan_key,
    probe::ProbeCase,
};
use gateway_plugin_sdk::{
    PluginFault,
    call::observation::{RequestCompleted, RequestOutcome},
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

fn shard_of(key: &str) -> usize {
    usize::from(u8::from_str_radix(&banks::hash(key.as_bytes())[..2], 16).unwrap()) % SHARDS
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
    pub archived_at: Option<u64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub archive_reason: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_batch: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_cost: Option<f64>,
    #[serde(default = "default_currency")]
    pub monthly_cost_currency: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_will_renew: Option<bool>,
    pub output: LifetimeOutput,
    pub segments: Vec<TimelineSegment>,
    pub events: Vec<LifecycleEvent>,
}

fn default_currency() -> String {
    "CNY".into()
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

    fn record_plan(&mut self, raw_plan: Option<&str>, at: u64, source: &str, note: &str) -> bool {
        let plan = normalize_plan_key(raw_plan);
        if plan == "unknown" && !self.current_plan.is_empty() && self.current_plan != "unknown" {
            return false;
        }
        if self.current_plan == plan && !self.plan_history.is_empty() {
            return false;
        }
        let prev = self.current_plan.clone();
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
}

pub fn build_profile_view(profile: &LifecycleProfile, now_ms: u64) -> LifecycleProfileView {
    let mut normal_ms = 0u64;
    let mut degraded_ms = 0u64;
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
            RunState::Degraded => degraded_ms = degraded_ms.saturating_add(dur),
        }
    }
    let total_ms = normal_ms.saturating_add(degraded_ms);
    let normal_ratio = (total_ms > 0).then(|| (normal_ms as f64) * 100.0 / (total_ms as f64));
    let switch_count = profile.segments.len().saturating_sub(1) as u32;
    LifecycleProfileView {
        total_usd: profile.output.total_usd(),
        cpr_usd: profile.output.effective_cpr_usd(),
        total_tokens: profile.output.total_tokens(),
        total_requests: profile.output.total_requests(),
        total_normal_ms: normal_ms,
        total_degraded_ms: degraded_ms,
        normal_ratio,
        switch_count,
        profile: profile.clone(),
    }
}

/// Lock-light in-memory buffer for `observer` `RequestCompleted` events,
/// periodically flushed to `LifecycleStore` during maintenance or reads.
#[derive(Default)]
pub struct UsageAccumulator {
    pending: Mutex<BTreeMap<String, (f64, u64, u64)>>,
}

impl UsageAccumulator {
    pub fn record(&self, event: &RequestCompleted) {
        if event.terminal.outcome != RequestOutcome::Succeeded {
            return;
        }
        let Some(account_id) = event.account_id.as_deref().filter(|s| !s.is_empty()) else {
            return;
        };
        let tokens = event.usage.total_tokens.unwrap_or(0);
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
        let entry = map.entry(account_id.to_owned()).or_insert((0.0, 0, 0));
        entry.0 += usd;
        entry.1 = entry.1.saturating_add(tokens);
        entry.2 = entry.2.saturating_add(1);
    }

    pub fn take(&self) -> BTreeMap<String, (f64, u64, u64)> {
        let mut map = self.pending.lock().unwrap();
        std::mem::take(&mut *map)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileUpdatePatch {
    pub id: String,
    pub notes: Option<String>,
    pub source_batch: Option<String>,
    pub archive_reason: Option<String>,
    pub monthly_cost: Option<Option<f64>>,
    pub monthly_cost_currency: Option<String>,
    pub subscription_expires_at: Option<Option<String>>,
    pub stage: Option<LifecycleStage>,
    pub add_plan_step: Option<ManualPlanStep>,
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
        deltas: BTreeMap<String, (f64, u64, u64)>,
        now_ms: u64,
    ) -> Result<(), PluginFault> {
        if deltas.is_empty() {
            return Ok(());
        }
        self.load(host).await?;
        for (cpr_id, (usd, tokens, reqs)) in deltas {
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
            profile.output.observed_usd += usd;
            profile.output.observed_tokens = profile.output.observed_tokens.saturating_add(tokens);
            profile.output.observed_requests =
                profile.output.observed_requests.saturating_add(reqs);
            profile.last_seen_at = profile.last_seen_at.max(now_ms);
            bucket.dirty = true;
            if self.index.shards.insert(shard) {
                self.index_dirty = true;
            }
        }
        self.save_dirty(host).await
    }

    pub async fn sync_accounts(
        &mut self,
        host: &HostClient,
        accounts: &[Account],
        health: &HealthStore,
        timeline_cfg: &TimelineConfig,
        now_ms: u64,
    ) -> Result<(), PluginFault> {
        self.load(host).await?;
        let mut active_keys = BTreeSet::new();
        for acct in accounts.iter().filter(|a| a.supported) {
            let key = self
                .find_key_by_identity(
                    Some(&acct.id),
                    acct.upstream_account_id.as_deref(),
                    acct.email.as_deref(),
                )
                .unwrap_or_else(|| acct.id.clone());
            active_keys.insert(key.clone());
            let shard = shard_of(&key);
            let bucket = &mut self.shards[shard];
            let existed = bucket.entries.contains_key(&key);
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
            if profile.stage == LifecycleStage::Archived {
                profile.stage = LifecycleStage::Active;
                profile.archived_at = None;
                profile.push_event(now_ms, "restored", "账号重新出现在 CPR 中", "");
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
                if let Some(sub) = &hrec.subscription
                    && sub.expires_at.is_some()
                    && profile.subscription_expires_at != sub.expires_at
                {
                    profile.subscription_expires_at = sub.expires_at.clone();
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
            if changed {
                profile.last_seen_at = now_ms;
                bucket.dirty = true;
                if self.index.shards.insert(shard) {
                    self.index_dirty = true;
                }
            }
        }
        // Any previously active profile missing from the complete CPR directory is archived permanently.
        for (shard_idx, bucket) in self.shards.iter_mut().enumerate() {
            for (key, profile) in &mut bucket.entries {
                if profile.stage == LifecycleStage::Active && !active_keys.contains(key) {
                    profile.stage = LifecycleStage::Archived;
                    profile.archived_at = Some(now_ms);
                    if profile.archive_reason.is_empty() {
                        profile.archive_reason = "已从 CPR 删除".into();
                    }
                    let reason = profile.archive_reason.clone();
                    profile.push_event(
                        now_ms,
                        "archived",
                        "账号已从 CPR 移除，自动永久归档",
                        reason,
                    );
                    bucket.dirty = true;
                    if self.index.shards.insert(shard_idx) {
                        self.index_dirty = true;
                    }
                }
            }
        }
        self.save_dirty(host).await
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
        if let Some(step) = patch.add_plan_step {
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
        let view = build_profile_view(profile, now_ms);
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
            } else {
                if profile.account_name.is_empty() {
                    profile.account_name = item.account_name.clone();
                }
                profile.stage = item.stage.unwrap_or(LifecycleStage::Archived);
                profile.archived_at = item.archived_at.or(Some(now_ms));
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

    pub fn snapshot(&self, now_ms: u64) -> Value {
        let mut profiles: Vec<LifecycleProfileView> = self
            .shards
            .iter()
            .flat_map(|b| b.entries.values())
            .map(|p| build_profile_view(p, now_ms))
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
                "totalTokens": total_tokens,
                "totalRequests": total_requests,
                "avgNormalRatio": avg_normal_ratio,
            }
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
                    if p.events.len() > 15 {
                        let cut = p.events.len() / 2;
                        p.events.drain(..cut);
                        true
                    } else if p.segments.len() > 30 {
                        let cut = p.segments.len() / 2;
                        p.segments.drain(..cut);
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
        let view = build_profile_view(&p, 10 * 3_600_000);
        assert!((view.total_usd - 150.5).abs() < 1e-9);
        assert_eq!(view.total_tokens, 7_500_000);
        assert_eq!(view.total_requests, 295);
        assert!((view.normal_ratio.unwrap() - 80.0).abs() < 1e-6);
        assert_eq!(view.switch_count, 1);
    }

    #[test]
    fn tracks_plan_evolution_without_duplicates() {
        let mut p = LifecycleProfile::default();
        assert!(p.record_plan(Some("free"), 1000, "auto", ""));
        assert!(!p.record_plan(Some("free"), 2000, "auto", ""));
        assert!(p.record_plan(Some("plus"), 3000, "auto", ""));
        assert!(p.record_plan(Some("pro200"), 4000, "auto", ""));
        assert_eq!(
            p.plan_history
                .iter()
                .map(|s| s.plan.as_str())
                .collect::<Vec<_>>(),
            vec!["free", "plus", "pro200"]
        );
        assert_eq!(p.events.len(), 2);
    }
}
