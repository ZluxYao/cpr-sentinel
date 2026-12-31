//! Attempt-stage OpenAI `service_tier` acceleration controller (per-plan & per-account).
//!
//! Runs inside CPR's `attempt` middleware right after CPR has selected the target
//! `account_id` and before the request leaves for upstream OpenAI. Preserves the
//! exact top-level JSON field order and formatting of Codex Responses / Chat bodies.

use std::collections::HashMap;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

use gateway_plugin_sdk::call::middleware::MiddlewareTransport;
use gateway_plugin_sdk::client::{HostClient, RequestCall};

use crate::domain::{Account, Config, FastModeConfig, FastModeTier};
use crate::host;

const PLAN_REFRESH_COOLDOWN_MS: u64 = 30_000;
const MAX_REWRITE_BODY_BYTES: usize = 8 * 1024 * 1024;

#[derive(Default)]
struct FastModeState {
    config: Option<FastModeConfig>,
    account_plans: HashMap<String, Option<String>>,
    last_plan_refresh_ms: u64,
}

#[derive(Default)]
pub struct FastModeController {
    enabled: AtomicBool,
    state: Mutex<FastModeState>,
}

impl FastModeController {
    pub fn configure(&self, cfg: FastModeConfig) {
        let on = cfg.enabled;
        let mut s = self.state.lock().unwrap();
        s.config = Some(cfg);
        self.enabled.store(on, Ordering::Release);
    }

    pub fn update_account_plans(&self, accounts: &[Account]) {
        let mut s = self.state.lock().unwrap();
        s.account_plans.clear();
        for acct in accounts {
            if acct.supported {
                s.account_plans
                    .insert(acct.id.clone(), acct.plan_type.clone());
            }
        }
        s.last_plan_refresh_ms = host::now();
    }

    async fn warm_config(&self, host: &HostClient) -> Option<FastModeConfig> {
        {
            let s = self.state.lock().unwrap();
            if let Some(cfg) = &s.config {
                return Some(cfg.clone());
            }
        }
        let loaded = match host::state_get(host, "control", "main").await {
            Ok(Some(mut row)) => {
                let v = &mut row.value["config"];
                Config::strip_legacy_mode(v);
                serde_json::from_value::<Config>(v.take())
                    .map(|c| c.fast_mode)
                    .unwrap_or_default()
            }
            Ok(None) => FastModeConfig::default(),
            Err(_) => return None,
        };
        let on = loaded.enabled;
        let mut s = self.state.lock().unwrap();
        let cfg = s.config.get_or_insert(loaded).clone();
        self.enabled.store(cfg.enabled && on, Ordering::Release);
        Some(cfg)
    }

    async fn resolve_plan(&self, host: &HostClient, account_id: &str) -> Option<String> {
        let now_ms = host::now();
        let need_refresh = {
            let s = self.state.lock().unwrap();
            if let Some(plan) = s.account_plans.get(account_id) {
                return plan.clone();
            }
            s.last_plan_refresh_ms == 0
                || now_ms.saturating_sub(s.last_plan_refresh_ms) >= PLAN_REFRESH_COOLDOWN_MS
        };
        if !need_refresh {
            return None;
        }
        if let Ok(accounts) = host::accounts(host).await {
            self.update_account_plans(&accounts);
            let s = self.state.lock().unwrap();
            return s.account_plans.get(account_id).cloned().flatten();
        }
        let mut s = self.state.lock().unwrap();
        s.last_plan_refresh_ms = now_ms;
        None
    }

    /// Inspects an OpenAI `generate` attempt and rewrites top-level `service_tier`
    /// when configured for the selected account or its plan tier.
    pub async fn apply(&self, mut call: RequestCall) -> RequestCall {
        // Fast path: once hydrated and disabled, zero locks and zero allocations.
        let hydrated = self.state.lock().unwrap().config.is_some();
        if hydrated && !self.enabled.load(Ordering::Acquire) {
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
        let Some(cfg) = self.warm_config(&call.host).await else {
            return call;
        };
        if !cfg.enabled {
            return call;
        }
        let mode = if let Some(&override_mode) = cfg.accounts.get(&account_id) {
            override_mode
        } else {
            let plan = self.resolve_plan(&call.host, &account_id).await;
            cfg.mode_for_plan(plan.as_deref())
        };
        if mode == FastModeTier::Default {
            return call;
        }
        if let Some(patched) = patch_service_tier_preserving_order(&call.request.body, mode) {
            call.request.replace_body(patched);
        }
        call
    }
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

/// Computes target `service_tier` string for the given mode and current JSON value.
/// Returns `None` when no mutation is needed.
fn desired_service_tier(
    mode: FastModeTier,
    current: Option<&serde_json::Value>,
) -> Option<&'static str> {
    let target = match (mode, current) {
        (FastModeTier::Fast, _) => "priority",
        (FastModeTier::Ultrafast, _) => "ultrafast",
        (FastModeTier::Disabled, Some(serde_json::Value::String(tier)))
            if ["priority", "fast", "ultrafast"]
                .iter()
                .any(|name| tier.trim().eq_ignore_ascii_case(name)) =>
        {
            "default"
        }
        _ => return None,
    };
    (current.and_then(serde_json::Value::as_str) != Some(target)).then_some(target)
}

/// Rewrites or inserts top-level `"service_tier"` in a JSON object body without
/// reordering any existing fields or disturbing surrounding formatting.
pub fn patch_service_tier_preserving_order(raw: &[u8], mode: FastModeTier) -> Option<Vec<u8>> {
    if mode == FastModeTier::Default || raw.is_empty() {
        return None;
    }
    let parsed: serde_json::Value = serde_json::from_slice(raw).ok()?;
    let obj = parsed.as_object()?;
    // Respect Codex guardian housekeeper internal subagent requests if declared in client_metadata.
    if obj
        .get("client_metadata")
        .and_then(|m| m.get("x-openai-subagent"))
        .and_then(serde_json::Value::as_str)
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("guardian_housekeeper"))
    {
        return None;
    }
    let target = desired_service_tier(mode, obj.get("service_tier"))?;
    let replacement = format!("\"{target}\"");

    if let Some((val_start, val_end)) = find_top_level_field_value_span(raw, "service_tier") {
        let mut out = Vec::with_capacity(raw.len() + replacement.len());
        out.extend_from_slice(&raw[..val_start]);
        out.extend_from_slice(replacement.as_bytes());
        out.extend_from_slice(&raw[val_end..]);
        if serde_json::from_slice::<serde_json::Value>(&out).is_ok() {
            return Some(out);
        }
    } else if let Some(close_idx) = find_root_object_close(raw) {
        let before = &raw[..close_idx];
        let trimmed_before = trim_ascii_end(before);
        let is_empty_obj = trimmed_before.ends_with(b"{");
        let insert = if is_empty_obj {
            format!("\"service_tier\":{replacement}")
        } else {
            format!(",\"service_tier\":{replacement}")
        };
        let mut out = Vec::with_capacity(raw.len() + insert.len());
        out.extend_from_slice(trimmed_before);
        out.extend_from_slice(insert.as_bytes());
        out.extend_from_slice(&raw[trimmed_before.len()..]);
        if serde_json::from_slice::<serde_json::Value>(&out).is_ok() {
            return Some(out);
        }
    }
    None
}

fn trim_ascii_end(mut bytes: &[u8]) -> &[u8] {
    while let Some((&last, rest)) = bytes.split_last() {
        if last.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// Scans a JSON string starting at opening `"` (`start`), returning index right after closing `"`.
fn scan_json_string_end(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

/// Scans any valid JSON value starting at `start`, returning index right after the value.
fn scan_json_value_end(bytes: &[u8], start: usize) -> Option<usize> {
    let i = skip_ws(bytes, start);
    let &first = bytes.get(i)?;
    match first {
        b'"' => scan_json_string_end(bytes, i),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut pos = i;
            while pos < bytes.len() {
                match bytes[pos] {
                    b'"' => pos = scan_json_string_end(bytes, pos)?,
                    b'{' | b'[' => {
                        depth += 1;
                        pos += 1;
                    }
                    b'}' | b']' => {
                        depth = depth.checked_sub(1)?;
                        pos += 1;
                        if depth == 0 {
                            return Some(pos);
                        }
                    }
                    _ => pos += 1,
                }
            }
            None
        }
        _ => {
            let mut pos = i;
            while pos < bytes.len()
                && !matches!(
                    bytes[pos],
                    b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n'
                )
            {
                pos += 1;
            }
            (pos > i).then_some(pos)
        }
    }
}

/// Finds the byte span `(val_start, val_end)` of a top-level field's value inside a JSON object.
fn find_top_level_field_value_span(bytes: &[u8], target_key: &str) -> Option<(usize, usize)> {
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i) != Some(&b'{') {
        return None;
    }
    i = skip_ws(bytes, i + 1);
    while i < bytes.len() && bytes[i] != b'}' {
        let key_start = i;
        let key_end = scan_json_string_end(bytes, key_start)?;
        let decoded_key: String = serde_json::from_slice(&bytes[key_start..key_end]).ok()?;
        i = skip_ws(bytes, key_end);
        if bytes.get(i) != Some(&b':') {
            return None;
        }
        let val_start = skip_ws(bytes, i + 1);
        let val_end = scan_json_value_end(bytes, val_start)?;
        if decoded_key == target_key {
            return Some((val_start, val_end));
        }
        i = skip_ws(bytes, val_end);
        if bytes.get(i) == Some(&b',') {
            i = skip_ws(bytes, i + 1);
        } else if bytes.get(i) == Some(&b'}') {
            break;
        } else {
            return None;
        }
    }
    None
}

fn find_root_object_close(bytes: &[u8]) -> Option<usize> {
    let trimmed = trim_ascii_end(bytes);
    if trimmed.ends_with(b"}") {
        Some(trimmed.len() - 1)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn injects_service_tier_preserving_exact_key_order() {
        let raw = br#"{"model":"gpt-5.4","instructions":"hello","input":[{"role":"user","content":"hi","service_tier":"nested"}]}"#;
        let out = patch_service_tier_preserving_order(raw, FastModeTier::Fast).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(
            text,
            r#"{"model":"gpt-5.4","instructions":"hello","input":[{"role":"user","content":"hi","service_tier":"nested"}],"service_tier":"priority"}"#
        );
    }

    #[test]
    fn replaces_existing_top_level_service_tier_in_place() {
        let raw = br#"{"model":"gpt-5.4","service_tier":"default","stream":true}"#;
        let out = patch_service_tier_preserving_order(raw, FastModeTier::Ultrafast).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            r#"{"model":"gpt-5.4","service_tier":"ultrafast","stream":true}"#
        );
    }

    #[test]
    fn skips_rewrite_when_already_matching_target_tier() {
        let raw = br#"{"model":"gpt-5.4","service_tier":"priority","stream":true}"#;
        assert!(patch_service_tier_preserving_order(raw, FastModeTier::Fast).is_none());
    }

    #[test]
    fn disabled_mode_downgrades_priority_and_ultrafast_to_default_only() {
        let prio = br#"{"model":"gpt-5.4","service_tier":"priority"}"#;
        assert_eq!(
            String::from_utf8(
                patch_service_tier_preserving_order(prio, FastModeTier::Disabled).unwrap()
            )
            .unwrap(),
            r#"{"model":"gpt-5.4","service_tier":"default"}"#
        );

        let ultra = br#"{"model":"gpt-5.4","service_tier":"ULTRAFAST"}"#;
        assert_eq!(
            String::from_utf8(
                patch_service_tier_preserving_order(ultra, FastModeTier::Disabled).unwrap()
            )
            .unwrap(),
            r#"{"model":"gpt-5.4","service_tier":"default"}"#
        );

        let plain = br#"{"model":"gpt-5.4","stream":true}"#;
        assert!(patch_service_tier_preserving_order(plain, FastModeTier::Disabled).is_none());
    }

    #[test]
    fn handles_empty_object_and_escaped_quotes_and_skips_housekeeper() {
        let empty = br#"{}"#;
        assert_eq!(
            String::from_utf8(
                patch_service_tier_preserving_order(empty, FastModeTier::Fast).unwrap()
            )
            .unwrap(),
            r#"{"service_tier":"priority"}"#
        );

        let escaped =
            br#"{"note":"quote \"service_tier\": \"x\"","service_tier":null,"stream":true}"#;
        assert_eq!(
            String::from_utf8(
                patch_service_tier_preserving_order(escaped, FastModeTier::Fast).unwrap()
            )
            .unwrap(),
            r#"{"note":"quote \"service_tier\": \"x\"","service_tier":"priority","stream":true}"#
        );

        let housekeeper = br#"{"model":"gpt-5.4","client_metadata":{"x-openai-subagent":"guardian_housekeeper"}}"#;
        assert!(patch_service_tier_preserving_order(housekeeper, FastModeTier::Fast).is_none());
    }

    #[test]
    fn fast_mode_config_defaults_team_only_and_honors_per_account_override() {
        let mut cfg = FastModeConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(
            cfg.resolve_for_account("acct-1", Some("team")),
            FastModeTier::Default
        );

        cfg.enabled = true;
        assert_eq!(
            cfg.resolve_for_account("acct-1", Some("team")),
            FastModeTier::Fast
        );
        assert_eq!(
            cfg.resolve_for_account("acct-2", Some("self_serve_business_prolite")),
            FastModeTier::Fast
        );
        assert_eq!(
            cfg.resolve_for_account("acct-3", Some("plus")),
            FastModeTier::Default
        );
        assert_eq!(
            cfg.resolve_for_account("acct-4", Some("pro200")),
            FastModeTier::Default
        );

        // Per-account override can force Ultrafast on Plus or exclude a specific Team account
        cfg.accounts
            .insert("acct-3".into(), FastModeTier::Ultrafast);
        cfg.accounts.insert("acct-1".into(), FastModeTier::Default);
        assert_eq!(
            cfg.resolve_for_account("acct-3", Some("plus")),
            FastModeTier::Ultrafast
        );
        assert_eq!(
            cfg.resolve_for_account("acct-1", Some("team")),
            FastModeTier::Default
        );
    }
}
