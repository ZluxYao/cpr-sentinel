//! In-memory live per-account RPM (60s sliding window), active sessions (15m),
//! and output TPS / error-rate (1h sliding window) metrics observed from CPR
//! attempt middleware & request-completed observer.

use crate::domain::Account;
use gateway_plugin_sdk::{
    call::{
        middleware::{MiddlewareHeader, MiddlewareTransport},
        observation::{RequestCompleted, RequestOutcome, RequestTimings},
    },
    client::RequestCall,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Mutex,
};

const RPM_WINDOW_MS: u64 = 60_000;
const SESSION_TTL_MS: u64 = 15 * 60_000;
const STATS_WINDOW_MS: u64 = 60 * 60_000;
const MAX_ACCOUNTS: usize = 2048;
const MAX_SESSIONS_PER_ACCOUNT: usize = 512;
const MAX_RPM_EVENTS_PER_ACCOUNT: usize = 4096;
const MAX_COMPLETED_SAMPLES_PER_ACCOUNT: usize = 512;

/// Estimates pure decode duration (excluding TTFT when available) in milliseconds.
pub fn compute_decode_ms(t: &RequestTimings) -> Option<u64> {
    let total = t.upstream_response_ms.or(t.latency_ms)?;
    if total == 0 {
        return None;
    }
    let first = t
        .first_token_ms
        .or(t.first_reasoning_ms)
        .or(t.first_text_ms)
        .or(t.first_event_ms);
    if let Some(f) = first
        && total > f
        && total - f >= 50
    {
        return Some(total - f);
    }
    Some(total)
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

struct CompletedSample {
    ts_ms: u64,
    request_id: String,
    eligible: bool,
    failed: bool,
    output_tokens: u64,
    decode_ms: u64,
}

#[derive(Default)]
struct AccountBucket {
    /// Recent requests within 60s: `(timestamp_ms, request_id)` for dedup between
    /// attempt middleware and request-completed observer.
    recent_requests: VecDeque<(u64, String)>,
    /// Active sessions within 15m: `session_key -> last_seen_ms`.
    sessions: BTreeMap<String, u64>,
    /// Completed requests within 1h for live TPS & error rate.
    completed: VecDeque<CompletedSample>,
    last_seen_ms: u64,
}

impl AccountBucket {
    fn prune(&mut self, now_ms: u64) {
        let rpm_cutoff = now_ms.saturating_sub(RPM_WINDOW_MS);
        while let Some((ts, _)) = self.recent_requests.front() {
            if *ts < rpm_cutoff {
                self.recent_requests.pop_front();
            } else {
                break;
            }
        }
        let session_cutoff = now_ms.saturating_sub(SESSION_TTL_MS);
        self.sessions.retain(|_, ts| *ts >= session_cutoff);

        let stats_cutoff = now_ms.saturating_sub(STATS_WINDOW_MS);
        while let Some(front) = self.completed.front() {
            if front.ts_ms < stats_cutoff {
                self.completed.pop_front();
            } else {
                break;
            }
        }
    }

    fn record_request(&mut self, now_ms: u64, request_id: &str, session_key: Option<String>) {
        self.prune(now_ms);
        self.last_seen_ms = self.last_seen_ms.max(now_ms);
        if !request_id.is_empty() && !self.recent_requests.iter().any(|(_, id)| id == request_id) {
            if self.recent_requests.len() >= MAX_RPM_EVENTS_PER_ACCOUNT {
                self.recent_requests.pop_front();
            }
            self.recent_requests
                .push_back((now_ms, request_id.to_owned()));
        }
        if let Some(key) = session_key
            && !key.is_empty()
        {
            if !self.sessions.contains_key(&key) && self.sessions.len() >= MAX_SESSIONS_PER_ACCOUNT
            {
                // Evict the stalest session entry to keep memory bounded.
                if let Some(oldest_key) = self
                    .sessions
                    .iter()
                    .min_by_key(|(_, ts)| **ts)
                    .map(|(k, _)| k.clone())
                {
                    self.sessions.remove(&oldest_key);
                }
            }
            self.sessions.insert(key, now_ms);
        }
    }

    fn record_completed(&mut self, now_ms: u64, sample: CompletedSample) {
        self.prune(now_ms);
        self.last_seen_ms = self.last_seen_ms.max(sample.ts_ms).max(now_ms);
        if !sample.request_id.is_empty()
            && self
                .completed
                .iter()
                .any(|s| s.request_id == sample.request_id)
        {
            return;
        }
        if self.completed.len() >= MAX_COMPLETED_SAMPLES_PER_ACCOUNT {
            self.completed.pop_front();
        }
        self.completed.push_back(sample);
    }

    fn perf_summary(&self) -> (Option<f64>, Option<f64>, u32, u32) {
        let mut eligible = 0u32;
        let mut failed = 0u32;
        let mut out_tokens = 0u64;
        let mut decode_ms = 0u64;
        for s in &self.completed {
            if s.eligible {
                eligible = eligible.saturating_add(1);
                if s.failed {
                    failed = failed.saturating_add(1);
                }
            }
            if !s.failed && s.output_tokens > 0 && s.decode_ms > 0 {
                out_tokens = out_tokens.saturating_add(s.output_tokens);
                decode_ms = decode_ms.saturating_add(s.decode_ms);
            }
        }
        let avg_tps = if out_tokens > 0 && decode_ms > 0 {
            Some(round1((out_tokens as f64) * 1000.0 / (decode_ms as f64)))
        } else {
            None
        };
        let error_rate = if eligible > 0 {
            Some(round1((failed as f64) * 100.0 / (eligible as f64)))
        } else {
            None
        };
        (avg_tps, error_rate, eligible, failed)
    }
}

#[derive(Default)]
pub struct RuntimeMetrics {
    accounts: Mutex<BTreeMap<String, AccountBucket>>,
}

#[derive(Deserialize)]
struct BodySessionHint {
    #[serde(default)]
    prompt_cache_key: Option<String>,
    #[serde(default)]
    previous_response_id: Option<String>,
    #[serde(default)]
    conversation: Option<serde_json::Value>,
}

fn clean_key(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 256 || trimmed.chars().any(char::is_control) {
        return None;
    }
    Some(trimmed.to_owned())
}

fn header_session_key<'a>(headers: impl Iterator<Item = &'a MiddlewareHeader>) -> Option<String> {
    for h in headers {
        let name = h.name.to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "session_id"
                | "session-id"
                | "x-session-id"
                | "x-http-session-id"
                | "conversation_id"
                | "conversation-id"
                | "x-conversation-id"
        ) && let Ok(val) = std::str::from_utf8(&h.value)
            && let Some(clean) = clean_key(val)
        {
            return Some(format!("hdr:{clean}"));
        }
    }
    None
}

fn body_session_key(body: &[u8]) -> Option<String> {
    if body.is_empty() || body.len() > 512 * 1024 {
        return None;
    }
    let hint: BodySessionHint = serde_json::from_slice(body).ok()?;
    if let Some(key) = hint.prompt_cache_key.as_deref().and_then(clean_key) {
        return Some(format!("cache:{key}"));
    }
    if let Some(prev) = hint.previous_response_id.as_deref().and_then(clean_key) {
        return Some(format!("resp:{prev}"));
    }
    match hint.conversation {
        Some(serde_json::Value::String(s)) => clean_key(&s).map(|k| format!("conv:{k}")),
        Some(serde_json::Value::Object(map)) => map
            .get("id")
            .and_then(|v| v.as_str())
            .and_then(clean_key)
            .map(|k| format!("conv:{k}")),
        _ => None,
    }
}

impl RuntimeMetrics {
    pub fn new() -> Self {
        Self::default()
    }

    /// Observe an upstream attempt before passive rules filter it out.
    /// Skips internal/admin/audio-probe traffic so sentinel probes do not skew counts.
    pub fn observe_middleware(&self, call: &RequestCall, now_ms: u64) {
        let head = &call.request.head;
        if head.transport == MiddlewareTransport::Internal {
            return;
        }
        if call
            .context
            .request
            .as_ref()
            .is_some_and(|ctx| ctx.uri.split('?').next().unwrap_or("").contains("/admin/"))
        {
            return;
        }
        let all_headers = head
            .headers
            .iter()
            .chain(call.context.request.iter().flat_map(|r| r.headers.iter()));
        if all_headers.clone().any(|h| {
            matches!(
                h.name.to_ascii_lowercase().as_str(),
                "session-id" | "session_id" | "x-session-id" | "x-http-session-id"
            ) && h.value.starts_with(b"audio-probe-")
        }) {
            return;
        }
        let Some(account_id) = head.account_id.as_deref().and_then(clean_key) else {
            return;
        };
        let session_key = header_session_key(all_headers)
            .or_else(|| {
                if head.body_omitted {
                    None
                } else {
                    body_session_key(&call.request.body)
                }
            })
            .or_else(|| clean_key(&head.client_key_id).map(|k| format!("key:{k}")));
        self.record(&account_id, &head.request_id, session_key, now_ms);
    }

    /// Observe completed requests globally (covers TPS, error rate, and fallback RPM/sessions).
    pub fn observe_completed(&self, event: &RequestCompleted, now_ms: u64) {
        let Some(account_id) = event.account_id.as_deref().and_then(clean_key) else {
            return;
        };
        let ts = if event.completed_at_ms > 0 {
            event.completed_at_ms
        } else {
            now_ms
        };
        let fallback_session = event
            .client_key_id
            .as_deref()
            .and_then(clean_key)
            .map(|k| format!("key:{k}"));

        let (eligible, failed) = match event.terminal.outcome {
            RequestOutcome::Succeeded => (true, false),
            RequestOutcome::Failed | RequestOutcome::Incomplete => (true, true),
            RequestOutcome::Cancelled | RequestOutcome::Rejected => (false, false),
        };
        let output_tokens = if event.terminal.outcome == RequestOutcome::Succeeded {
            event.usage.output_tokens.unwrap_or(0)
        } else {
            0
        };
        let decode_ms = if output_tokens > 0 {
            event
                .usage
                .timings
                .as_ref()
                .and_then(compute_decode_ms)
                .unwrap_or(0)
        } else {
            0
        };

        let mut map = self.accounts.lock().unwrap();
        Self::evict_if_needed(&mut map, &account_id, now_ms);
        let bucket = map.entry(account_id).or_default();
        bucket.record_completed(
            now_ms,
            CompletedSample {
                ts_ms: ts,
                request_id: event.request_id.clone(),
                eligible,
                failed,
                output_tokens,
                decode_ms,
            },
        );
        // If middleware already saw this request_id (possibly with a finer session key),
        // don't add a duplicate fallback key or double-count RPM.
        let already_seen = bucket
            .recent_requests
            .iter()
            .any(|(_, id)| id == &event.request_id);
        if !already_seen {
            bucket.record_request(ts, &event.request_id, fallback_session);
        }
    }

    pub fn record(
        &self,
        account_id: &str,
        request_id: &str,
        session_key: Option<String>,
        now_ms: u64,
    ) {
        let mut map = self.accounts.lock().unwrap();
        Self::evict_if_needed(&mut map, account_id, now_ms);
        map.entry(account_id.to_owned())
            .or_default()
            .record_request(now_ms, request_id, session_key);
    }

    fn evict_if_needed(map: &mut BTreeMap<String, AccountBucket>, account_id: &str, now_ms: u64) {
        if map.contains_key(account_id) || map.len() < MAX_ACCOUNTS {
            return;
        }
        let cutoff = now_ms.saturating_sub(STATS_WINDOW_MS);
        map.retain(|_, b| b.last_seen_ms >= cutoff);
        if map.len() >= MAX_ACCOUNTS
            && let Some(oldest) = map
                .iter()
                .min_by_key(|(_, b)| b.last_seen_ms)
                .map(|(k, _)| k.clone())
        {
            map.remove(&oldest);
        }
    }

    #[cfg(test)]
    pub fn snapshot(&self, account_id: &str, now_ms: u64) -> (u32, u32) {
        let mut map = self.accounts.lock().unwrap();
        let Some(bucket) = map.get_mut(account_id) else {
            return (0, 0);
        };
        bucket.prune(now_ms);
        (
            bucket.recent_requests.len().min(u32::MAX as usize) as u32,
            bucket.sessions.len().min(u32::MAX as usize) as u32,
        )
    }

    #[cfg(test)]
    pub fn perf_snapshot(
        &self,
        account_id: &str,
        now_ms: u64,
    ) -> (Option<f64>, Option<f64>, u32, u32) {
        let mut map = self.accounts.lock().unwrap();
        let Some(bucket) = map.get_mut(account_id) else {
            return (None, None, 0, 0);
        };
        bucket.prune(now_ms);
        bucket.perf_summary()
    }

    pub fn enrich_accounts(&self, accounts: &mut [Account], now_ms: u64) {
        let mut map = self.accounts.lock().unwrap();
        for acct in accounts.iter_mut() {
            let (rpm, sessions, avg_tps, error_rate, reqs, failed) =
                if let Some(bucket) = map.get_mut(&acct.id) {
                    bucket.prune(now_ms);
                    let (tps, err, reqs, failed) = bucket.perf_summary();
                    (
                        bucket.recent_requests.len().min(u32::MAX as usize) as u32,
                        bucket.sessions.len().min(u32::MAX as usize) as u32,
                        tps,
                        err,
                        reqs,
                        failed,
                    )
                } else {
                    (0, 0, None, None, 0, 0)
                };
            acct.current_rpm = Some(rpm);
            acct.active_sessions = Some(sessions);
            if reqs > 0 || avg_tps.is_some() {
                acct.avg_tps = avg_tps;
                acct.error_rate = error_rate;
                acct.stats_requests = Some(reqs);
                acct.stats_failed = Some(failed);
                acct.stats_window = Some("1h".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_plugin_sdk::{
        SendState,
        call::observation::{RequestTerminal, RequestUsage},
    };

    fn sample_completed(
        account_id: &str,
        request_id: &str,
        ts: u64,
        outcome: RequestOutcome,
        output_tokens: Option<u64>,
        first_token_ms: Option<u64>,
        latency_ms: Option<u64>,
    ) -> RequestCompleted {
        RequestCompleted {
            event_id: format!("ev-{request_id}"),
            request_id: request_id.into(),
            config_revision: 1,
            operation: "responses".into(),
            client_key_id: Some("key-1".into()),
            account_id: Some(account_id.into()),
            upstream_model: Some("gpt-5".into()),
            service_tier: None,
            requested_model: Some("gpt-5".into()),
            provider: Some("openai".into()),
            completed_at_ms: ts,
            terminal: RequestTerminal {
                outcome,
                send_state: SendState::Sent,
                attempt_count: 1,
                client_status_code: Some(200),
                error_code: None,
            },
            usage: RequestUsage {
                output_tokens,
                timings: latency_ms.map(|l| RequestTimings {
                    first_token_ms,
                    latency_ms: Some(l),
                    ..Default::default()
                }),
                ..Default::default()
            },
        }
    }

    #[test]
    fn sliding_rpm_and_session_ttl_prune_and_dedup() {
        let metrics = RuntimeMetrics::new();
        let base = 1_000_000_000u64;
        metrics.record("acc-1", "req-1", Some("hdr:sess-a".into()), base);
        // Same request_id should not double-count RPM.
        metrics.record("acc-1", "req-1", Some("hdr:sess-a".into()), base + 500);
        metrics.record("acc-1", "req-2", Some("hdr:sess-b".into()), base + 20_000);
        assert_eq!(metrics.snapshot("acc-1", base + 30_000), (2, 2));

        // After 61s from req-1, req-1 expires from RPM while both sessions stay active (15m TTL).
        assert_eq!(metrics.snapshot("acc-1", base + 61_000), (1, 2));

        // After 15m + 1s from req-1 (but within 15m of req-2), only sess-b remains active.
        assert_eq!(
            metrics.snapshot("acc-1", base + SESSION_TTL_MS + 1_000),
            (0, 1)
        );

        // After 15m + 21s, everything expires.
        assert_eq!(
            metrics.snapshot("acc-1", base + SESSION_TTL_MS + 21_000),
            (0, 0)
        );
    }

    #[test]
    fn computes_token_weighted_tps_and_error_rate_even_after_middleware_seen() {
        let metrics = RuntimeMetrics::new();
        let base = 2_000_000_000u64;

        // Middleware sees req-1 first (RPM=1), then observer completes it:
        // 200 output tokens, TTFT 500ms, total 2500ms => decode 2000ms => 100 tok/s.
        metrics.record("acc-1", "req-1", Some("hdr:s1".into()), base);
        metrics.observe_completed(
            &sample_completed(
                "acc-1",
                "req-1",
                base + 2_500,
                RequestOutcome::Succeeded,
                Some(200),
                Some(500),
                Some(2_500),
            ),
            base + 2_500,
        );
        // req-2: 100 output tokens, TTFT 1000ms, total 3000ms => decode 2000ms => 50 tok/s.
        // Weighted TPS = (200 + 100) / (2.0 + 2.0) = 75.0 tok/s.
        metrics.observe_completed(
            &sample_completed(
                "acc-1",
                "req-2",
                base + 5_000,
                RequestOutcome::Succeeded,
                Some(100),
                Some(1_000),
                Some(3_000),
            ),
            base + 5_000,
        );
        // req-3: Failed => error rate = 1 / 3 = 33.3%
        metrics.observe_completed(
            &sample_completed(
                "acc-1",
                "req-3",
                base + 6_000,
                RequestOutcome::Failed,
                None,
                None,
                Some(400),
            ),
            base + 6_000,
        );
        // req-4: Cancelled => should NOT count in error rate denominator.
        metrics.observe_completed(
            &sample_completed(
                "acc-1",
                "req-4",
                base + 7_000,
                RequestOutcome::Cancelled,
                None,
                None,
                Some(100),
            ),
            base + 7_000,
        );

        // RPM should still be 4 (req-1 not double-counted).
        assert_eq!(metrics.snapshot("acc-1", base + 8_000), (4, 2));
        let (tps, err, reqs, failed) = metrics.perf_snapshot("acc-1", base + 8_000);
        assert_eq!(tps, Some(75.0));
        assert_eq!(err, Some(33.3));
        assert_eq!((reqs, failed), (3, 1));

        // After > 1h, samples expire cleanly.
        assert_eq!(
            metrics.perf_snapshot("acc-1", base + STATS_WINDOW_MS + 10_000),
            (None, None, 0, 0)
        );
    }

    #[test]
    fn body_session_key_extracts_prompt_cache_and_conversation() {
        assert_eq!(
            body_session_key(br#"{"prompt_cache_key":"sess_abc"}"#).as_deref(),
            Some("cache:sess_abc")
        );
        assert_eq!(
            body_session_key(br#"{"conversation":{"id":"conv_123"}}"#).as_deref(),
            Some("conv:conv_123")
        );
        assert_eq!(body_session_key(br#"{"model":"gpt-5"}"#), None);
    }
}
