//! In-memory live per-account RPM (60s sliding window) and active session
//! (15m sliding window) metrics observed from CPR attempt middleware & observer.

use crate::domain::Account;
use gateway_plugin_sdk::{
    call::{
        middleware::{MiddlewareHeader, MiddlewareTransport},
        observation::RequestCompleted,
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
const MAX_ACCOUNTS: usize = 2048;
const MAX_SESSIONS_PER_ACCOUNT: usize = 512;
const MAX_RPM_EVENTS_PER_ACCOUNT: usize = 4096;

#[derive(Default)]
struct AccountBucket {
    /// Recent requests within 60s: `(timestamp_ms, request_id)` for dedup between
    /// attempt middleware and request-completed observer.
    recent_requests: VecDeque<(u64, String)>,
    /// Active sessions within 15m: `session_key -> last_seen_ms`.
    sessions: BTreeMap<String, u64>,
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

    /// Observe completed requests globally (covers accounts even if middleware wasn't mounted).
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
        let mut map = self.accounts.lock().unwrap();
        // If middleware already saw this request_id (possibly with a finer session key),
        // don't add a duplicate fallback key or double-count RPM.
        let already_seen = map.get(&account_id).is_some_and(|b| {
            b.recent_requests
                .iter()
                .any(|(_, id)| id == &event.request_id)
        });
        if already_seen {
            return;
        }
        Self::evict_if_needed(&mut map, &account_id, now_ms);
        map.entry(account_id)
            .or_default()
            .record_request(ts, &event.request_id, fallback_session);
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
        let session_cutoff = now_ms.saturating_sub(SESSION_TTL_MS);
        map.retain(|_, b| b.last_seen_ms >= session_cutoff);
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

    pub fn enrich_accounts(&self, accounts: &mut [Account], now_ms: u64) {
        let mut map = self.accounts.lock().unwrap();
        for acct in accounts.iter_mut() {
            let (rpm, sessions) = if let Some(bucket) = map.get_mut(&acct.id) {
                bucket.prune(now_ms);
                (
                    bucket.recent_requests.len().min(u32::MAX as usize) as u32,
                    bucket.sessions.len().min(u32::MAX as usize) as u32,
                )
            } else {
                (0, 0)
            };
            acct.current_rpm = Some(rpm);
            acct.active_sessions = Some(sessions);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
