//! Attempt-stage OpenAI `reasoning.encrypted_content` compatibility guard.
//!
//! When a downstream conversation switches from another upstream (e.g. an external
//! proxy, API Key channel, or another CPR instance) or switches accounts, OpenAI
//! rejects un-decryptable `gAAA...` reasoning blocks with HTTP 400
//! `invalid_encrypted_content`.
//!
//! This guard strictly targets `input[]` items where `type == "reasoning"`,
//! `encrypted_content` is non-empty, and the item ID is not referenced by any
//! `item_reference`. It never touches user/assistant messages, tool calls/outputs,
//! or `compaction` blocks. In `CrossUpstream` mode, same-account turns on this CPR
//! pass through byte-for-byte untouched.

use std::collections::{HashMap, HashSet};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU8, Ordering},
};

use gateway_plugin_sdk::call::middleware::MiddlewareTransport;
use gateway_plugin_sdk::client::{HostClient, RequestCall};
use serde_json::Value;

use crate::domain::{Config, EncryptedReasoningMode};
use crate::host;

const MAX_REWRITE_BODY_BYTES: usize = 8 * 1024 * 1024;
const SESSION_TTL_MS: u64 = 2 * 60 * 60 * 1000;
const SESSION_MAX_ENTRIES: usize = 8192;

fn mode_to_u8(mode: EncryptedReasoningMode) -> u8 {
    match mode {
        EncryptedReasoningMode::Off => 0,
        EncryptedReasoningMode::CrossUpstream => 1,
        EncryptedReasoningMode::Always => 2,
    }
}

fn u8_to_mode(v: u8) -> EncryptedReasoningMode {
    match v {
        1 => EncryptedReasoningMode::CrossUpstream,
        2 => EncryptedReasoningMode::Always,
        _ => EncryptedReasoningMode::Off,
    }
}

#[derive(Default)]
pub struct ReasoningGuard {
    hydrated: AtomicBool,
    mode: AtomicU8,
    sessions: Mutex<HashMap<String, (String, u64)>>,
}

impl ReasoningGuard {
    pub fn configure(&self, mode: EncryptedReasoningMode) {
        self.mode.store(mode_to_u8(mode), Ordering::Release);
        self.hydrated.store(true, Ordering::Release);
    }

    async fn warm_mode(&self, host: &HostClient) -> EncryptedReasoningMode {
        if self.hydrated.load(Ordering::Acquire) {
            return u8_to_mode(self.mode.load(Ordering::Acquire));
        }
        let loaded = match host::state_get(host, "control", "main").await {
            Ok(Some(mut row)) => {
                let v = &mut row.value["config"];
                Config::strip_legacy_mode(v);
                serde_json::from_value::<Config>(v.take())
                    .map(|c| c.strip_encrypted_reasoning)
                    .unwrap_or_default()
            }
            Ok(None) => EncryptedReasoningMode::Off,
            Err(_) => return EncryptedReasoningMode::Off,
        };
        if !self.hydrated.swap(true, Ordering::AcqRel) {
            self.mode.store(mode_to_u8(loaded), Ordering::Release);
        }
        u8_to_mode(self.mode.load(Ordering::Acquire))
    }

    /// Inspects an OpenAI `generate` attempt and strips un-decryptable
    /// `reasoning.encrypted_content` items according to the configured mode.
    pub async fn apply(&self, mut call: RequestCall) -> RequestCall {
        if self.hydrated.load(Ordering::Acquire)
            && u8_to_mode(self.mode.load(Ordering::Acquire)) == EncryptedReasoningMode::Off
        {
            return call;
        }
        let head = &call.request.head;
        if head.provider.as_deref() != Some("openai")
            || head.operation != "generate"
            || head.transport == MiddlewareTransport::Internal
            || head.body_omitted
            || call.request.body.is_empty()
            || call.request.body.len() > MAX_REWRITE_BODY_BYTES
        {
            return call;
        }
        if should_skip_request(&call) {
            return call;
        }
        let Some(account_id) = head
            .account_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty() && id.len() <= 128)
            .map(str::to_owned)
        else {
            return call;
        };

        let mode = self.warm_mode(&call.host).await;
        if mode == EncryptedReasoningMode::Off {
            return call;
        }

        let has_enc = contains_subslice(&call.request.body, b"encrypted_content");
        let should_strip = match mode {
            EncryptedReasoningMode::Off => false,
            EncryptedReasoningMode::Always => has_enc,
            EncryptedReasoningMode::CrossUpstream => {
                let session_key = extract_session_key(&call);
                self.check_and_record_session(session_key.as_deref(), &account_id, host::now())
                    && has_enc
            }
        };

        if should_strip && let Some(patched) = strip_encrypted_reasoning_items(&call.request.body) {
            call.request.replace_body(patched);
        }
        call
    }

    /// Returns `true` if the session is unseen on this CPR, has no session key,
    /// or switched away from the previously recorded `account_id`. Always updates
    /// the session map with the current `account_id` when a session key is present.
    fn check_and_record_session(
        &self,
        session_key: Option<&str>,
        account_id: &str,
        now_ms: u64,
    ) -> bool {
        let Some(key) = session_key.map(str::trim).filter(|s| !s.is_empty()) else {
            return true;
        };
        let mut map = self.sessions.lock().unwrap();
        if map.len() >= SESSION_MAX_ENTRIES {
            let cutoff = now_ms.saturating_sub(SESSION_TTL_MS);
            map.retain(|_, (_, ts)| *ts >= cutoff);
            if map.len() >= SESSION_MAX_ENTRIES {
                map.clear();
            }
        }
        let same_account = map.get(key).is_some_and(|(prev_acct, ts)| {
            now_ms.saturating_sub(*ts) <= SESSION_TTL_MS && prev_acct == account_id
        });
        map.insert(key.to_owned(), (account_id.to_owned(), now_ms));
        !same_account
    }
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn should_skip_request(call: &RequestCall) -> bool {
    let head = &call.request.head;
    if call
        .context
        .request
        .as_ref()
        .is_some_and(|ctx| ctx.uri.split('?').next().unwrap_or("").contains("/admin/"))
    {
        return true;
    }
    let all_headers = head
        .headers
        .iter()
        .chain(call.context.request.iter().flat_map(|r| r.headers.iter()));
    for h in all_headers {
        let name = h.name.to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "session-id" | "session_id" | "x-session-id" | "x-http-session-id"
        ) && h.value.starts_with(b"audio-probe-")
        {
            return true;
        }
        if name == "x-openai-subagent"
            && std::str::from_utf8(&h.value)
                .is_ok_and(|v| v.trim().eq_ignore_ascii_case("guardian_housekeeper"))
        {
            return true;
        }
    }
    false
}

fn extract_session_key(call: &RequestCall) -> Option<String> {
    let head = &call.request.head;
    let all_headers = head
        .headers
        .iter()
        .chain(call.context.request.iter().flat_map(|r| r.headers.iter()));
    for h in all_headers {
        let name = h.name.to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "x-session-id"
                | "session-id"
                | "session_id"
                | "x-http-session-id"
                | "conversation-id"
                | "conversation_id"
                | "x-conversation-id"
        ) && let Ok(val) = std::str::from_utf8(&h.value)
        {
            let trimmed = val.trim();
            if !trimmed.is_empty() && trimmed.len() <= 256 {
                return Some(trimmed.to_owned());
            }
        }
    }
    extract_body_session_key(&call.request.body)
}

fn extract_body_session_key(body: &[u8]) -> Option<String> {
    if !contains_subslice(body, b"prompt_cache_key")
        && !contains_subslice(body, b"session_id")
        && !contains_subslice(body, b"conversation_id")
    {
        return None;
    }
    let val: Value = serde_json::from_slice(body).ok()?;
    for key in ["prompt_cache_key", "session_id", "conversation_id"] {
        if let Some(s) = val
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 256)
        {
            return Some(s.to_owned());
        }
    }
    None
}

/// Removes `input[]` items where `type == "reasoning"`, `encrypted_content` is a
/// non-empty string, and the item `id` is not referenced by any `item_reference`.
/// Returns `None` when nothing was removed so the caller preserves the original bytes.
pub fn strip_encrypted_reasoning_items(body: &[u8]) -> Option<Vec<u8>> {
    let mut root: Value = serde_json::from_slice(body).ok()?;
    let input = root.get_mut("input")?.as_array_mut()?;

    let references: HashSet<String> = input
        .iter()
        .filter_map(Value::as_object)
        .filter(|obj| obj.get("type").and_then(Value::as_str) == Some("item_reference"))
        .filter_map(|obj| obj.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();

    let before = input.len();
    input.retain(|item| {
        let remove = item.as_object().is_some_and(|obj| {
            obj.get("type").and_then(Value::as_str) == Some("reasoning")
                && obj
                    .get("encrypted_content")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
                && !obj
                    .get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| references.contains(id))
        });
        !remove
    });

    if input.len() == before {
        return None;
    }
    serde_json::to_vec(&root).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strips_only_unreferenced_encrypted_reasoning_and_preserves_everything_else() {
        let payload = json!({
            "model": "gpt-6.3-astra",
            "prompt_cache_key": "sess-1",
            "input": [
                {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "hello"}]},
                {"type": "reasoning", "id": "rs_unreferenced", "summary": [], "encrypted_content": "gAAA_ext_1"},
                {"type": "reasoning", "id": "rs_referenced", "summary": [], "encrypted_content": "gAAA_ref_2"},
                {"type": "item_reference", "id": "rs_referenced"},
                {"type": "reasoning", "id": "rs_plain", "summary": [{"type": "summary_text", "text": "plain"}]},
                {"type": "compaction", "id": "cmp_1", "encrypted_content": "gAAA_compaction"},
                {"type": "function_call", "call_id": "call_1", "name": "read", "arguments": "{}"},
                {"type": "function_call_output", "call_id": "call_1", "output": "ok"},
                {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "hi"}]}
            ]
        });
        let raw = serde_json::to_vec(&payload).unwrap();
        let patched = strip_encrypted_reasoning_items(&raw).expect("should strip 1 item");
        let parsed: Value = serde_json::from_slice(&patched).unwrap();
        let items = parsed["input"].as_array().unwrap();
        assert_eq!(items.len(), 8);
        assert!(
            items
                .iter()
                .all(|i| i.get("id").and_then(Value::as_str) != Some("rs_unreferenced"))
        );
        assert!(
            items
                .iter()
                .any(|i| i.get("id").and_then(Value::as_str) == Some("rs_referenced"))
        );
        assert!(
            items
                .iter()
                .any(|i| i.get("id").and_then(Value::as_str) == Some("rs_plain"))
        );
        assert!(
            items
                .iter()
                .any(|i| i.get("id").and_then(Value::as_str) == Some("cmp_1"))
        );
        assert!(
            items
                .iter()
                .any(|i| i.get("type").and_then(Value::as_str) == Some("function_call_output"))
        );
    }

    #[test]
    fn returns_none_when_no_removable_encrypted_reasoning_exists() {
        let payload = json!({
            "model": "gpt-6.3-astra",
            "input": [
                {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "hi"}]},
                {"type": "compaction", "id": "cmp_1", "encrypted_content": "gAAA_compaction"}
            ]
        });
        let raw = serde_json::to_vec(&payload).unwrap();
        assert!(strip_encrypted_reasoning_items(&raw).is_none());
    }

    #[test]
    fn cross_upstream_tracker_preserves_same_account_and_strips_external_or_switched() {
        let guard = ReasoningGuard::default();
        // First time seeing sess-A (e.g. arrived from external upstream with encrypted_content) -> strip
        assert!(guard.check_and_record_session(Some("sess-A"), "acct-1", 1_000));
        // Second turn on same acct-1 -> preserve (do NOT strip)
        assert!(!guard.check_and_record_session(Some("sess-A"), "acct-1", 2_000));
        // Third turn switched to acct-2 -> strip
        assert!(guard.check_and_record_session(Some("sess-A"), "acct-2", 3_000));
        // Fourth turn staying on acct-2 -> preserve
        assert!(!guard.check_and_record_session(Some("sess-A"), "acct-2", 4_000));
        // No session key -> strip safely
        assert!(guard.check_and_record_session(None, "acct-2", 5_000));
    }
}
