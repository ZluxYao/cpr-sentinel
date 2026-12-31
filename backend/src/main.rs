mod banks;
mod domain;
mod engine;
mod fast_mode;
mod health;
mod host;
mod lifecycle;
mod lmfpd;
mod management;
mod manager;
mod metrics;
mod naming;
mod passive;
mod probe;
mod progress;
mod reasoning_guard;
mod wecom;
use gateway_plugin_sdk::{
    CallBudgets, Manifest, PluginFault, Stage,
    call::management::*,
    client::{
        Empty, HostClient, PluginBuilder, PluginSession, SessionConfig, TypedCall, TypedReply,
        methods,
    },
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use tokio::sync::Mutex;

/// Marks persisted state as authoritative when the host cancels a maintenance
/// callback before the tick future can run its own error handling.
struct ReloadOnCancel {
    flag: Arc<AtomicBool>,
    armed: bool,
}
impl Drop for ReloadOnCancel {
    fn drop(&mut self) {
        if self.armed {
            self.flag.store(true, Ordering::SeqCst);
        }
    }
}

fn cancel_source(body: &Value) -> Result<Option<&str>, PluginFault> {
    match body.get("source").filter(|value| !value.is_null()) {
        None => Ok(None),
        Some(value) => match value.as_str() {
            Some(source @ ("manual" | "schedule" | "error_code" | "passive")) => Ok(Some(source)),
            _ => Err(host::fault(
                "检测来源必须为 manual、schedule、error_code 或 passive",
            )),
        },
    }
}

fn registration() -> ManagementRegistration {
    let routes = [
        ("GET", "api/bootstrap"),
        ("GET", "api/health"),
        ("GET", "api/health/timeline"),
        ("POST", "api/health/renew"),
        ("POST", "api/health/region"),
        ("GET", "api/lifecycle"),
        ("POST", "api/lifecycle/detail"),
        ("POST", "api/lifecycle/sync"),
        ("POST", "api/lifecycle/reconcile"),
        ("POST", "api/lifecycle/update"),
        ("POST", "api/lifecycle/delete"),
        ("POST", "api/lifecycle/reset"),
        ("POST", "api/migration/preview"),
        ("POST", "api/migration/import"),
        ("GET", "api/snapshot/export"),
        ("POST", "api/snapshot/import"),
        ("GET", "api/passive"),
        ("POST", "api/passive/reset"),
        ("GET", "api/accounts"),
        ("GET", "api/concurrency/models"),
        ("GET", "api/usage/today"),
        ("GET", "api/logs/requests"),
        ("GET", "api/logs/detail"),
        ("GET", "api/logs/upstream-errors"),
        ("POST", "api/accounts/refresh"),
        ("POST", "api/accounts/limits"),
        ("POST", "api/accounts/update"),
        ("POST", "api/accounts/enabled"),
        ("POST", "api/accounts/delete"),
        ("POST", "api/accounts/prompt-test"),
        ("GET", "api/models"),
        ("GET", "api/jobs"),
        ("GET", "api/progress"),
        ("GET", "api/report"),
        ("POST", "api/config"),
        ("POST", "api/config/preview"),
        ("POST", "api/schedules/run"),
        ("POST", "api/banks/downgrade"),
        ("POST", "api/submit"),
        ("POST", "api/dispatch"),
        ("POST", "api/cancel"),
        ("POST", "api/delete"),
        ("POST", "api/retry-disable"),
        ("POST", "api/retry-group"),
        ("POST", "api/move-normal"),
        ("POST", "api/move-original"),
        ("POST", "api/move-degraded"),
        ("POST", "api/naming/apply"),
        ("POST", "api/weights/apply"),
        ("POST", "api/fast-mode/account"),
        ("POST", "api/fast-mode/pricing"),
        ("GET", "api/siwc/status"),
        ("POST", "api/siwc/action"),
        ("POST", "api/subscriptions/sync"),
        ("POST", "api/wecom/preview"),
        ("POST", "api/wecom/test"),
        ("POST", "api/banks/check"),
        ("POST", "api/banks/apply"),
        ("POST", "api/banks/rollback"),
        ("POST", "api/banks/builtin"),
    ]
    .into_iter()
    .map(|(m, p)| ManagementRoute {
        method: m.into(),
        path: p.into(),
        request_content_types: if m == "GET" {
            vec![]
        } else {
            vec!["application/json".into()]
        },
        response_content_types: vec!["application/json".into()],
    })
    .collect();
    ManagementRegistration {
        routes,
        resources: ["web/index.html", "web/app.js", "web/app.css"]
            .into_iter()
            .map(|p| ManagementResource {
                path: p.into(),
                public: false,
            })
            .collect(),
        pages: vec![ManagementPage {
            id: "cpr-sentinel".into(),
            title: "CPR 哨兵".into(),
            description: Some(concat!("v", env!("CARGO_PKG_VERSION")).into()),
            entry: "web/index.html".into(),
            icon: None,
        }],
        callbacks: vec![],
    }
}

// Always acquire the queue before state when both are needed. The single
// queue owner can release state during model I/O without admitting a second
// dispatcher, maintenance pass or job mutation.
type ModelCatalogCache = std::collections::HashMap<String, (u64, Vec<String>)>;

struct Runtime {
    queue: Mutex<()>,
    state: Mutex<manager::Manager>,
    passive: Arc<passive::Monitor>,
    fast_mode: Arc<fast_mode::FastModeController>,
    metrics: Arc<metrics::RuntimeMetrics>,
    model_catalog: Arc<std::sync::Mutex<ModelCatalogCache>>,
    today_usage_cache: Arc<std::sync::Mutex<Option<(u64, Value)>>>,
}

fn query(request: &ManagementRequest, key: &str) -> String {
    url::form_urlencoded::parse(request.query.as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

async fn handle(
    runtime: &Runtime,
    call: TypedCall<ManagementRequest>,
    busy_on_arrival: &std::collections::BTreeSet<String>,
) -> Result<Value, PluginFault> {
    let h = &call.host;
    let route = (call.request.method.as_str(), call.request.path.as_str());
    if matches!(route, ("GET", "api/accounts" | "api/passive")) {
        let monitor = {
            let mut m = runtime.state.lock().await;
            m.load(h).await?;
            m.passive.clone()
        };
        if route.1 == "api/passive" {
            if query(&call.request, "pageOffset").is_empty() {
                monitor.refresh_scope(h).await;
            }
            return Ok(monitor.status());
        }
        let offset = query(&call.request, "offset").parse::<usize>().unwrap_or(0);
        let mut rows = monitor.accounts(h).await?;
        runtime.fast_mode.update_account_plans(&rows);
        let now_ms = host::now();
        runtime.metrics.enrich_accounts(&mut rows, now_ms);
        {
            let mut m = runtime.state.lock().await;
            let _ = m.lifecycle.load(h).await;
            let usage_acc = m.usage_acc.clone();
            m.lifecycle
                .enrich_today_perf_fallback(&mut rows, &usage_acc, now_ms);
        }
        let end = offset.saturating_add(500).min(rows.len());
        if offset > rows.len() {
            return Err(host::fault("账户分页位置无效，请刷新"));
        }
        let accounts = manager::Manager::account_page(h, &rows[offset..end]).await?;
        return Ok(
            json!({"accounts":accounts,"nextOffset":if end<rows.len(){Some(end)}else{None}}),
        );
    }
    if route == ("GET", "api/concurrency/models") {
        let force_refresh = matches!(
            query(&call.request, "refresh").as_str(),
            "1" | "true" | "yes"
        );
        let (normal_group_ids, target_group_id) = {
            let mut m = runtime.state.lock().await;
            m.load(h).await?;
            (
                m.control.config.normal_groups().to_vec(),
                m.control.config.target_group_id.clone(),
            )
        };
        let accounts = host::accounts(h).await?;
        let now_ms = host::now();
        const CATALOG_TTL_MS: u64 = 10 * 60_000;

        let mut group_models_map = std::collections::BTreeMap::<String, Vec<String>>::new();
        if !normal_group_ids.is_empty() {
            let mut set = tokio::task::JoinSet::new();
            for gid in &normal_group_ids {
                let h_clone = h.clone();
                let gid_clone = gid.clone();
                set.spawn(async move {
                    let res = host::group_models(&h_clone, &gid_clone).await;
                    (gid_clone, res)
                });
            }
            while let Some(Ok((gid, Ok(models)))) = set.join_next().await {
                if !models.is_empty() {
                    group_models_map.insert(gid, models);
                }
            }
        }

        let normal_accts: Vec<&domain::Account> = accounts
            .iter()
            .filter(|a| a.supported)
            .filter(|a| {
                if !normal_group_ids.is_empty() {
                    a.groups.iter().any(|g| normal_group_ids.contains(&g.id))
                } else {
                    target_group_id.is_empty() || !a.groups.iter().any(|g| g.id == target_group_id)
                }
            })
            .collect();

        let mut account_models_map = std::collections::BTreeMap::<String, Vec<String>>::new();
        let mut to_fetch = Vec::<String>::new();
        {
            let cache = runtime.model_catalog.lock().unwrap();
            for acct in &normal_accts {
                if !force_refresh
                    && let Some((ts, models)) = cache.get(&acct.id)
                    && now_ms.saturating_sub(*ts) < CATALOG_TTL_MS
                {
                    account_models_map.insert(acct.id.clone(), models.clone());
                } else {
                    to_fetch.push(acct.id.clone());
                }
            }
        }

        for chunk in to_fetch.chunks(8) {
            let mut set = tokio::task::JoinSet::new();
            for aid in chunk {
                let h_clone = h.clone();
                let aid_clone = aid.clone();
                set.spawn(async move {
                    let res = host::account_models(&h_clone, &aid_clone).await;
                    (aid_clone, res)
                });
            }
            while let Some(Ok((aid, Ok(models)))) = set.join_next().await {
                if !models.is_empty() {
                    account_models_map.insert(aid.clone(), models.clone());
                    runtime
                        .model_catalog
                        .lock()
                        .unwrap()
                        .insert(aid, (now_ms, models));
                }
            }
        }

        return Ok(compute_normal_concurrency(
            &accounts,
            &normal_group_ids,
            &target_group_id,
            &group_models_map,
            &account_models_map,
            now_ms,
        ));
    }
    if route == ("GET", "api/usage/today") {
        let force_refresh = matches!(
            query(&call.request, "refresh").as_str(),
            "1" | "true" | "yes"
        );
        let now_ms = host::now();
        const TODAY_USAGE_TTL_MS: u64 = 15_000;
        if !force_refresh
            && let Some((ts, cached)) = runtime.today_usage_cache.lock().unwrap().as_ref()
            && now_ms.saturating_sub(*ts) < TODAY_USAGE_TTL_MS
        {
            return Ok(cached.clone());
        }
        let (timezone, test_key_id) = {
            let mut m = runtime.state.lock().await;
            m.load(h).await?;
            (
                m.control.config.wecom.digest_timezone.clone(),
                m.control.config.key_id.trim().to_owned(),
            )
        };
        let tz: chrono_tz::Tz = timezone.parse().unwrap_or(chrono_tz::Asia::Shanghai);
        let dt = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(now_ms as i64)
            .unwrap_or_else(chrono::Utc::now)
            .with_timezone(&tz);
        let today_date = dt.date_naive();
        let start_ms = today_date
            .and_hms_opt(0, 0, 0)
            .and_then(
                |naive| match chrono::TimeZone::from_local_datetime(&tz, &naive) {
                    chrono::LocalResult::Single(t) | chrono::LocalResult::Ambiguous(t, _) => {
                        Some(t.timestamp_millis())
                    }
                    chrono::LocalResult::None => None,
                },
            )
            .unwrap_or(now_ms as i64);
        let ((all_stats, all_models), (test_stats, test_models)) = if test_key_id.is_empty() {
            (
                query_global_usage(h, start_ms, now_ms as i64, None).await,
                (
                    lifecycle::AccountUsageWindow {
                        available: true,
                        ..Default::default()
                    },
                    vec![],
                ),
            )
        } else {
            tokio::join!(
                query_global_usage(h, start_ms, now_ms as i64, None),
                query_global_usage(h, start_ms, now_ms as i64, Some(test_key_id.as_str())),
            )
        };
        let payload = format_today_usage_payload(
            &all_stats,
            &all_models,
            &test_stats,
            &test_models,
            &test_key_id,
            &timezone,
            now_ms,
        );
        *runtime.today_usage_cache.lock().unwrap() = Some((now_ms, payload.clone()));
        return Ok(payload);
    }
    if route == ("GET", "api/logs/requests") {
        let page = query(&call.request, "page").parse::<u32>().unwrap_or(1);
        let page_size = query(&call.request, "pageSize")
            .parse::<u16>()
            .unwrap_or(30);
        let range = query(&call.request, "range");
        let status = query(&call.request, "status");
        let error_origin = query(&call.request, "errorOrigin");
        let client_api_key_name = query(&call.request, "keyName");
        let account_search = query(&call.request, "account");
        let model = query(&call.request, "model");
        let provider = query(&call.request, "provider");
        let exclude_probe = matches!(
            query(&call.request, "excludeProbeKey").as_str(),
            "1" | "true" | "yes"
        );
        let probe_key_id = {
            let mut m = runtime.state.lock().await;
            m.load(h).await?;
            m.control.config.key_id.trim().to_owned()
        };
        let params = host::UsageRecordsQueryParams {
            page,
            page_size,
            range: &range,
            status: &status,
            error_origin: &error_origin,
            client_api_key_name: &client_api_key_name,
            account_search: &account_search,
            model: &model,
            provider: &provider,
        };
        let probe_key_name = if probe_key_id.is_empty() {
            None
        } else {
            host::keys(h)
                .await
                .ok()
                .and_then(|list| {
                    list.into_iter()
                        .find(|k| k.id == probe_key_id)
                        .map(|k| k.name)
                })
                .map(|n| n.trim().to_owned())
                .filter(|n| !n.is_empty())
        };
        if exclude_probe
            && client_api_key_name.trim().is_empty()
            && let Some(ref probe_name) = probe_key_name
        {
            return host::usage_records_excluding_key(h, &params, probe_name).await;
        }
        let mut payload = host::usage_records(h, &params).await?;
        if let Some(obj) = payload.as_object_mut() {
            obj.insert(
                "probeKeyName".into(),
                probe_key_name.map(Value::String).unwrap_or(Value::Null),
            );
            obj.insert("hiddenProbeCount".into(), json!(0));
            obj.insert("totalApproximate".into(), json!(false));
        }
        return Ok(payload);
    }
    if route == ("GET", "api/logs/detail") {
        let id = query(&call.request, "id");
        let mut detail = host::usage_record_detail(h, &id).await?;
        let req_id = detail["requestId"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| id.trim())
            .to_owned();
        let outcome = detail["logicalOutcome"].as_str().unwrap_or("");
        let attempt_count = detail["attemptCount"].as_u64().unwrap_or(0);
        let has_err =
            outcome != "succeeded" || attempt_count > 1 || detail["upstreamError"].is_object();
        let ops_items = if has_err && !req_id.is_empty() {
            host::ops_errors(
                h,
                &host::OpsErrorsQueryParams {
                    page: 1,
                    page_size: 50,
                    range: "30d",
                    request_id: &req_id,
                    ..Default::default()
                },
            )
            .await
            .ok()
            .and_then(|v| v.get("items").and_then(Value::as_array).cloned())
            .unwrap_or_default()
        } else {
            Vec::new()
        };
        if let Some(obj) = detail.as_object_mut() {
            obj.insert("opsErrors".into(), Value::Array(ops_items));
        }
        return Ok(detail);
    }
    if route == ("GET", "api/logs/upstream-errors") {
        let page = query(&call.request, "page").parse::<u32>().unwrap_or(1);
        let page_size = query(&call.request, "pageSize")
            .parse::<u16>()
            .unwrap_or(30);
        let range = query(&call.request, "range");
        let search = query(&call.request, "search");
        let model = query(&call.request, "model");
        let provider = query(&call.request, "provider");
        let account_id = query(&call.request, "accountId");
        let request_id = query(&call.request, "requestId");
        let exclude_probe = matches!(
            query(&call.request, "excludeProbeKey").as_str(),
            "1" | "true" | "yes"
        );
        let probe_key_id = {
            let mut m = runtime.state.lock().await;
            m.load(h).await?;
            m.control.config.key_id.trim().to_owned()
        };
        let probe_key_name = if probe_key_id.is_empty() {
            None
        } else {
            host::keys(h)
                .await
                .ok()
                .and_then(|list| {
                    list.into_iter()
                        .find(|k| k.id == probe_key_id)
                        .map(|k| k.name)
                })
                .map(|n| n.trim().to_owned())
                .filter(|n| !n.is_empty())
        };
        let params = host::OpsErrorsQueryParams {
            page,
            page_size,
            range: &range,
            search: &search,
            model: &model,
            provider: &provider,
            account_id: &account_id,
            request_id: &request_id,
        };
        if exclude_probe && let Some(ref probe_name) = probe_key_name {
            return host::ops_errors_excluding_key(h, &params, probe_name).await;
        }
        let mut payload = host::ops_errors(h, &params).await?;
        if let Some(obj) = payload.as_object_mut() {
            obj.insert(
                "probeKeyName".into(),
                probe_key_name.map(Value::String).unwrap_or(Value::Null),
            );
            obj.insert("hiddenProbeCount".into(), json!(0));
            obj.insert("totalApproximate".into(), json!(false));
        }
        return Ok(payload);
    }
    if route == ("POST", "api/accounts/refresh") {
        let body: Value = if call.payload.is_empty() {
            json!({})
        } else {
            serde_json::from_slice(&call.payload).map_err(|_| host::fault("请求体不是有效JSON"))?
        };
        let account_id = body["accountId"].as_str().unwrap_or("").trim();
        if account_id.is_empty() || account_id.len() > 128 {
            return Err(host::fault("账户ID无效"));
        }
        let data = host::refresh_account_token(h, account_id).await?;
        let acct = &data["account"];
        let status = acct["status"].as_str();
        let enabled = acct["enabled"].as_bool();
        let expires_at = acct["accessTokenExpiresAt"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let expires_display = acct["accessTokenExpiresAtDisplay"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        runtime.passive.patch_cached_account_token(
            account_id,
            status,
            enabled,
            if acct.is_object() {
                Some(expires_at)
            } else {
                None
            },
        );
        // Best-effort: immediately pull subscription expiry after OAuth refresh so
        // accounts previously missing an expiry date show their date right away.
        let subscription = match host::personal_info(h, account_id).await {
            Ok(Some(sub))
                if sub
                    .expires_at
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty()) =>
            {
                let mut m = runtime.state.lock().await;
                if m.load(h).await.is_ok()
                    && m.health
                        .save_subscription(h, account_id, sub.clone())
                        .await
                        .is_ok()
                {
                    m.progress.set_health_revision(m.health.revision());
                }
                Some(sub)
            }
            _ => None,
        };
        return Ok(json!({
            "ok": true,
            "accountId": account_id,
            "status": status,
            "enabled": enabled,
            "accessTokenExpiresAt": expires_at,
            "accessTokenExpiresAtDisplay": expires_display,
            "subscription": subscription,
        }));
    }
    if route == ("POST", "api/accounts/limits") {
        let body: Value = if call.payload.is_empty() {
            json!({})
        } else {
            serde_json::from_slice(&call.payload).map_err(|_| host::fault("请求体不是有效JSON"))?
        };
        let raw_ids: Vec<String> = serde_json::from_value(body["accountIds"].clone())
            .map_err(|_| host::fault("账户列表格式错误"))?;
        let mut seen = std::collections::BTreeSet::new();
        let mut account_ids = Vec::with_capacity(raw_ids.len());
        for id in raw_ids {
            let trimmed = id.trim();
            if trimmed.is_empty() || trimmed.len() > 128 {
                return Err(host::fault("账户ID无效"));
            }
            if seen.insert(trimmed.to_owned()) {
                account_ids.push(trimmed.to_owned());
            }
        }
        if account_ids.is_empty() {
            return Err(host::fault("请至少选择一个账户"));
        }
        let concurrency_limit = match body.get("concurrencyLimit") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(v) => {
                let n = v
                    .as_u64()
                    .filter(|&n| n >= 1 && n <= u32::MAX as u64)
                    .ok_or_else(|| host::fault("并发上限须为大于 0 的整数"))?;
                Some(Some(n))
            }
        };
        let rpm_limit = match body.get("rpmLimit") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(v) => {
                let n = v
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| host::fault("RPM 上限须为非负整数"))?;
                Some(Some(n))
            }
        };
        let outbound_proxy_id = match body.get("outboundProxyId") {
            None => None,
            Some(Value::Null) => Some(String::new()),
            Some(v) => {
                let s = v
                    .as_str()
                    .map(str::trim)
                    .ok_or_else(|| host::fault("出口代理 ID 格式无效"))?;
                if s.len() > 128 {
                    return Err(host::fault("出口代理 ID 过长"));
                }
                Some(s.to_owned())
            }
        };
        let quota_5h_limit = parse_optional_quota_limit(body.get("quota5hLimitPercent"), "5h")?;
        let quota_7d_limit = parse_optional_quota_limit(body.get("quota7dLimitPercent"), "7d")?;
        if concurrency_limit.is_none()
            && rpm_limit.is_none()
            && outbound_proxy_id.is_none()
            && quota_5h_limit.is_none()
            && quota_7d_limit.is_none()
        {
            return Err(host::fault(
                "请至少指定并发上限、RPM 上限、额度上限或出口代理中的一项",
            ));
        }
        let outcome = host::update_accounts_limits(
            h,
            &account_ids,
            concurrency_limit,
            rpm_limit,
            outbound_proxy_id.as_deref(),
            quota_5h_limit,
            quota_7d_limit,
        )
        .await?;
        if quota_5h_limit.is_some() || quota_7d_limit.is_some() {
            runtime.passive.invalidate_accounts_cache();
        } else {
            runtime.passive.patch_cached_accounts_limits(
                &outcome.updated_ids,
                concurrency_limit,
                rpm_limit,
                outbound_proxy_id.as_deref(),
            );
        }
        return Ok(json!({
            "ok": true,
            "updatedIds": outcome.updated_ids,
            "quotaUpdatedIds": outcome.quota_updated_ids,
            "skippedQuotaIds": outcome.skipped_quota_ids,
        }));
    }
    if route == ("POST", "api/accounts/update") {
        let body: Value = if call.payload.is_empty() {
            json!({})
        } else {
            serde_json::from_slice(&call.payload).map_err(|_| host::fault("请求体不是有效JSON"))?
        };
        let account_id = body["accountId"].as_str().unwrap_or("").trim();
        if account_id.is_empty() || account_id.len() > 128 {
            return Err(host::fault("账户ID无效"));
        }
        let patch = host::AccountSettingsPatch {
            account_id: account_id.to_owned(),
            name: body
                .get("name")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_owned()),
            notes: body.get("notes").map(|v| {
                v.as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            }),
            enabled: body.get("enabled").and_then(Value::as_bool),
            concurrency_limit: match body.get("concurrencyLimit") {
                None => None,
                Some(Value::Null) => Some(None),
                Some(v) => {
                    let n = v
                        .as_u64()
                        .filter(|&n| n >= 1 && n <= u32::MAX as u64)
                        .ok_or_else(|| host::fault("并发上限须为大于 0 的整数"))?;
                    Some(Some(n))
                }
            },
            rpm_limit: match body.get("rpmLimit") {
                None => None,
                Some(Value::Null) => Some(None),
                Some(v) => {
                    let n = v
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .ok_or_else(|| host::fault("RPM 上限须为非负整数"))?;
                    Some(Some(n))
                }
            },
            weight: match body.get("weight") {
                None | Some(Value::Null) => None,
                Some(v) => {
                    let n = v
                        .as_u64()
                        .filter(|&n| (1..=domain::MAX_ACCOUNT_WEIGHT).contains(&n))
                        .ok_or_else(|| {
                            host::fault(format!(
                                "权重须为 1 至 {} 的整数",
                                domain::MAX_ACCOUNT_WEIGHT
                            ))
                        })?;
                    Some(n)
                }
            },
            group_ids: match body.get("groupIds") {
                None | Some(Value::Null) => None,
                Some(v) => Some(
                    serde_json::from_value(v.clone())
                        .map_err(|_| host::fault("分组列表格式无效"))?,
                ),
            },
            outbound_proxy_id: match body.get("outboundProxyId") {
                None => None,
                Some(Value::Null) => Some(String::new()),
                Some(v) => Some(
                    v.as_str()
                        .map(|s| s.trim().to_owned())
                        .ok_or_else(|| host::fault("出口代理 ID 格式无效"))?,
                ),
            },
            quota_5h_limit_percent: parse_optional_quota_limit(
                body.get("quota5hLimitPercent"),
                "5h",
            )?,
            quota_7d_limit_percent: parse_optional_quota_limit(
                body.get("quota7dLimitPercent"),
                "7d",
            )?,
        };
        let account = host::update_account_settings(h, &patch).await?;
        runtime.passive.invalidate_accounts_cache();
        return Ok(json!({
            "ok": true,
            "account": account,
        }));
    }
    if route == ("POST", "api/accounts/enabled") {
        let body: Value = if call.payload.is_empty() {
            json!({})
        } else {
            serde_json::from_slice(&call.payload).map_err(|_| host::fault("请求体不是有效JSON"))?
        };
        let enabled = body["enabled"]
            .as_bool()
            .ok_or_else(|| host::fault("缺少 enabled 布尔值"))?;
        let mut account_ids: Vec<String> = if let Some(arr) = body.get("accountIds") {
            serde_json::from_value(arr.clone()).map_err(|_| host::fault("账户 ID 列表格式无效"))?
        } else {
            let id = body["accountId"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| host::fault("缺少账户 ID"))?;
            vec![id.to_owned()]
        };
        account_ids.retain(|s| !s.trim().is_empty());
        account_ids.sort();
        account_ids.dedup();
        if account_ids.is_empty() {
            return Err(host::fault("请选择要操作的账户"));
        }
        host::set_accounts_enabled(h, &account_ids, enabled).await?;
        runtime.passive.invalidate_accounts_cache();
        let mut cancelled_jobs = 0usize;
        if !enabled {
            let mut m = runtime.state.lock().await;
            if m.load(h).await.is_ok() {
                cancelled_jobs = m
                    .cancel_accounts(h, &account_ids, "账户已停止调度，检测已自动停止")
                    .await
                    .unwrap_or(0);
            }
        }
        return Ok(json!({
            "ok": true,
            "enabled": enabled,
            "updatedIds": account_ids,
            "cancelledJobs": cancelled_jobs,
        }));
    }
    if route == ("POST", "api/accounts/prompt-test") {
        let body: Value = serde_json::from_slice(&call.payload)
            .map_err(|_| host::fault("请求正文必须是有效的 JSON"))?;
        let mut account_ids: Vec<String> = body["accountIds"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::trim))
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let mut seen = std::collections::HashSet::new();
        account_ids.retain(|id| seen.insert(id.clone()));
        if account_ids.is_empty() {
            return Err(host::fault("请至少选择一个测试账户"));
        }
        if account_ids.len() > 10 {
            return Err(host::fault("即时提示词直测单次最多同时测试 10 个账户"));
        }
        let prompt = body["prompt"].as_str().unwrap_or("").trim().to_owned();
        if prompt.is_empty() {
            return Err(host::fault("请输入要发送的提示词"));
        }
        if prompt.chars().count() > 16_000 {
            return Err(host::fault("提示词长度不能超过 16,000 字符"));
        }
        let system_prompt = body["systemPrompt"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_owned();
        if system_prompt.chars().count() > 8_000 {
            return Err(host::fault("System 提示词长度不能超过 8,000 字符"));
        }
        let (key_id, default_model, default_reasoning, cfg_timeout_secs) = {
            let mut m = runtime.state.lock().await;
            m.load(h).await?;
            let cfg = &m.control.config;
            (
                cfg.key_id.trim().to_owned(),
                cfg.effective_probe_model().to_owned(),
                cfg.reasoning_effort.trim().to_owned(),
                cfg.timeout_seconds,
            )
        };
        if key_id.is_empty() {
            return Err(host::fault(
                "尚未选择检测计量 Key，请先在「参数配置」中选择计量 Key 后再试",
            ));
        }
        let model = body["model"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or(default_model);
        let reasoning_effort = match body.get("reasoningEffort") {
            Some(Value::String(s)) => s.trim().to_owned(),
            Some(Value::Null) => String::new(),
            _ => default_reasoning,
        };
        let max_output_tokens = body["maxOutputTokens"]
            .as_u64()
            .map(|n| n.clamp(16, 16_384) as u32)
            .unwrap_or(1024);
        let base_secs = if cfg_timeout_secs == 0 {
            60
        } else {
            cfg_timeout_secs.clamp(10, 90)
        };
        let mut timeout = Duration::from_secs(base_secs);
        if let Some(budget) = h.remaining_budget() {
            let safe = budget.saturating_sub(Duration::from_secs(3));
            if safe >= Duration::from_secs(5) {
                timeout = timeout.min(safe);
            }
        }

        let mut indexed: Vec<(usize, host::PromptTestResult)> =
            Vec::with_capacity(account_ids.len());
        let mut offset = 0usize;
        for chunk in account_ids.chunks(5) {
            let mut set = tokio::task::JoinSet::new();
            for (local_idx, aid) in chunk.iter().enumerate() {
                let idx = offset + local_idx;
                let h_clone = h.clone();
                let aid_owned = aid.clone();
                let key_owned = key_id.clone();
                let model_owned = model.clone();
                let prompt_owned = prompt.clone();
                let sys_owned = system_prompt.clone();
                let effort_owned = reasoning_effort.clone();
                set.spawn(async move {
                    let res = host::prompt_test_one(
                        &h_clone,
                        &host::PromptTestParams {
                            account_id: &aid_owned,
                            key_id: &key_owned,
                            model: &model_owned,
                            prompt: &prompt_owned,
                            system_prompt: &sys_owned,
                            reasoning_effort: &effort_owned,
                            max_output_tokens,
                            timeout,
                        },
                    )
                    .await;
                    (idx, res)
                });
            }
            while let Some(joined) = set.join_next().await {
                if let Ok(pair) = joined {
                    indexed.push(pair);
                }
            }
            offset += chunk.len();
        }
        indexed.sort_by_key(|(idx, _)| *idx);
        let results: Vec<host::PromptTestResult> = indexed.into_iter().map(|(_, r)| r).collect();
        return Ok(json!({
            "model": model,
            "reasoningEffort": reasoning_effort,
            "results": results,
        }));
    }
    if route == ("POST", "api/accounts/delete") {
        let body: Value = if call.payload.is_empty() {
            json!({})
        } else {
            serde_json::from_slice(&call.payload).map_err(|_| host::fault("请求体不是有效JSON"))?
        };
        let account_ids: Vec<String> = if let Some(arr) = body.get("accountIds") {
            serde_json::from_value(arr.clone()).map_err(|_| host::fault("账户 ID 列表格式无效"))?
        } else {
            let id = body["accountId"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| host::fault("缺少账户 ID"))?;
            vec![id.to_owned()]
        };
        let reason = body
            .get("reason")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if reason.chars().count() > 128 || reason.chars().any(char::is_control) {
            return Err(host::fault("删除/归档原因不能超过 128 个有效字符"));
        }
        let all_accounts = host::accounts(h).await?;
        let batches = host::group_delete_batches_by_provider(&account_ids, &all_accounts)?;
        let deleted_ids = host::delete_accounts(h, &batches).await?;
        runtime.passive.invalidate_accounts_cache();
        let deleted_set: std::collections::BTreeSet<&str> =
            deleted_ids.iter().map(String::as_str).collect();
        let deleted_snapshots: Vec<domain::Account> = all_accounts
            .into_iter()
            .filter(|a| deleted_set.contains(a.id.as_str()))
            .collect();
        if !deleted_snapshots.is_empty() {
            let ts = host::now();
            let mut m = runtime.state.lock().await;
            if m.load(h).await.is_ok() {
                let _ = m.health.load(h).await;
                let mgr = &mut *m;
                let _ = mgr
                    .lifecycle
                    .archive_deleted_accounts(
                        h,
                        &deleted_snapshots,
                        &mgr.health,
                        &mgr.control.config.timeline,
                        reason,
                        ts,
                    )
                    .await;
            }
        }
        return Ok(json!({
            "ok": true,
            "deletedIds": deleted_ids,
            "deletedCount": deleted_ids.len(),
        }));
    }
    if route == ("GET", "api/siwc/status") {
        let enabled_by_config = {
            let mut m = runtime.state.lock().await;
            m.load(h).await?;
            m.control.config.siwc_integration
        };
        let detected = match host::discover_siwc_extension(h).await {
            Ok(opt) => opt,
            Err(err) => {
                return Ok(json!({
                    "detected": false,
                    "enabledByConfig": enabled_by_config,
                    "active": false,
                    "pluginName": Value::Null,
                    "version": Value::Null,
                    "hasCustomEncryptionKey": true,
                    "hasUpstreamBinding": true,
                    "summary": Value::Null,
                    "slots": {},
                    "error": err.message,
                }));
            }
        };
        let Some(target) = detected else {
            return Ok(json!({
                "detected": false,
                "enabledByConfig": enabled_by_config,
                "active": false,
                "pluginName": Value::Null,
                "version": Value::Null,
                "hasCustomEncryptionKey": true,
                "hasUpstreamBinding": true,
                "summary": Value::Null,
                "slots": {},
            }));
        };
        match host::call_siwc_extension(h, "GET", "api/bootstrap", None).await {
            Ok((live_target, boot)) => {
                let mut slots = serde_json::Map::new();
                if let Some(items) = boot["items"].as_array() {
                    for row in items {
                        if !row["siwc"].is_null()
                            && let Some(acct_id) = row["account"]["id"].as_str()
                        {
                            slots.insert(acct_id.to_owned(), row["siwc"].clone());
                        }
                    }
                }
                let version = boot["version"]
                    .as_str()
                    .map(str::to_owned)
                    .or(live_target.version_hint);
                return Ok(json!({
                    "detected": true,
                    "enabledByConfig": enabled_by_config,
                    "active": enabled_by_config,
                    "pluginName": live_target.name,
                    "version": version,
                    "hasCustomEncryptionKey": boot["hasCustomEncryptionKey"].as_bool().unwrap_or(true),
                    "hasUpstreamBinding": boot["hasUpstreamBinding"].as_bool().unwrap_or(true),
                    "summary": boot["summary"],
                    "slots": Value::Object(slots),
                }));
            }
            Err(err) => {
                return Ok(json!({
                    "detected": true,
                    "enabledByConfig": enabled_by_config,
                    "active": false,
                    "pluginName": target.name,
                    "version": target.version_hint,
                    "hasCustomEncryptionKey": true,
                    "hasUpstreamBinding": true,
                    "summary": Value::Null,
                    "slots": {},
                    "error": err.message,
                }));
            }
        }
    }
    if route == ("POST", "api/siwc/action") {
        let enabled_by_config = {
            let mut m = runtime.state.lock().await;
            m.load(h).await?;
            m.control.config.siwc_integration
        };
        let body: Value = if call.payload.is_empty() {
            json!({})
        } else {
            serde_json::from_slice(&call.payload).map_err(|_| host::fault("请求体不是有效JSON"))?
        };
        let action = body["action"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| host::fault("缺少 SIWC 操作类型 action"))?;
        if action != "sync" && !enabled_by_config {
            return Err(host::fault(
                "SIWC 双授权联动尚未开启，请先前往「参数配置 → SIWC 联动」打开开关并保存",
            ));
        }
        match action {
            "begin" => {
                let payload = json!({
                    "accountId": body["accountId"],
                    "agentName": body["agentName"],
                    "forceNew": body["forceNew"].as_bool().unwrap_or(false),
                });
                let (_, res) =
                    host::call_siwc_extension(h, "POST", "api/siwc/begin", Some(payload)).await?;
                return Ok(res);
            }
            "complete" => {
                let auto_verify = body["autoVerify"].as_bool().unwrap_or(false);
                let auto_enable = body["autoEnable"].as_bool().unwrap_or(false);
                let payload = json!({
                    "sessionId": body["sessionId"],
                    "callbackUrl": body["callbackUrl"],
                });
                let (_, complete_res) =
                    host::call_siwc_extension(h, "POST", "api/siwc/complete", Some(payload))
                        .await?;
                let mut latest_slot = complete_res["slot"].clone();
                let mut verify_result = Value::Null;
                let mut verify_error: Option<String> = None;
                let mut toggle_result = Value::Null;
                let mut toggle_error: Option<String> = None;
                if auto_verify
                    && let Some(acct_id) = latest_slot["accountId"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                {
                    match host::call_siwc_extension(
                        h,
                        "POST",
                        "api/siwc/verify",
                        Some(json!({ "accountId": acct_id })),
                    )
                    .await
                    {
                        Ok((_, vres)) => {
                            if !vres["result"]["slot"].is_null() {
                                latest_slot = vres["result"]["slot"].clone();
                            }
                            verify_result = vres["result"].clone();
                            if auto_enable
                                && vres["result"]["eligibility"].as_str() == Some("verified")
                            {
                                match host::call_siwc_extension(
                                    h,
                                    "POST",
                                    "api/siwc/toggle",
                                    Some(json!({ "accountId": acct_id, "enabled": true })),
                                )
                                .await
                                {
                                    Ok((_, tres)) => {
                                        if !tres["slot"].is_null() {
                                            latest_slot = tres["slot"].clone();
                                        }
                                        toggle_result = tres;
                                    }
                                    Err(err) => toggle_error = Some(err.message),
                                }
                            }
                        }
                        Err(err) => verify_error = Some(err.message),
                    }
                }
                return Ok(json!({
                    "ok": true,
                    "slot": latest_slot,
                    "verifyResult": verify_result,
                    "verifyError": verify_error,
                    "toggleResult": toggle_result,
                    "toggleError": toggle_error,
                }));
            }
            "verify" => {
                let payload = json!({
                    "accountId": body["accountId"],
                    "model": body["model"],
                });
                let (_, res) =
                    host::call_siwc_extension(h, "POST", "api/siwc/verify", Some(payload)).await?;
                return Ok(res);
            }
            "toggle" => {
                let payload = json!({
                    "accountId": body["accountId"],
                    "enabled": body["enabled"],
                    "force": body["force"].as_bool().unwrap_or(false),
                });
                let (_, res) =
                    host::call_siwc_extension(h, "POST", "api/siwc/toggle", Some(payload)).await?;
                return Ok(res);
            }
            "refresh" => {
                let payload = json!({ "accountId": body["accountId"] });
                let (_, res) =
                    host::call_siwc_extension(h, "POST", "api/siwc/refresh", Some(payload)).await?;
                return Ok(res);
            }
            "unbind" => {
                let payload = json!({ "accountId": body["accountId"] });
                let (_, res) =
                    host::call_siwc_extension(h, "POST", "api/siwc/unbind", Some(payload)).await?;
                return Ok(res);
            }
            "sync" => {
                let (_, res) =
                    host::call_siwc_extension(h, "POST", "api/adapter/sync", Some(json!({})))
                        .await?;
                return Ok(res);
            }
            _ => return Err(host::fault(format!("未知的 SIWC 操作类型：{action}"))),
        }
    }
    if route == ("POST", "api/weights/apply") {
        let body: Value = if call.payload.is_empty() {
            json!({})
        } else {
            serde_json::from_slice(&call.payload).map_err(|_| host::fault("请求体不是有效JSON"))?
        };
        let account_ids: Option<Vec<String>> = body
            .get("accountIds")
            .filter(|v| !v.is_null())
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(|_| host::fault("账户列表格式错误"))?;
        let draft_weights: Option<domain::WeightConfig> = body
            .get("weights")
            .filter(|v| !v.is_null())
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(|_| host::fault("权重配置格式无效"))?;
        let save_rule = body
            .get("saveRule")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let weights_cfg = if let Some(w) = draft_weights {
            w.validate().map_err(host::fault)?;
            if save_rule {
                let mut m = runtime.state.lock().await;
                m.load(h).await?;
                m.control.config.weights = w.clone();
                m.control.config_revision += 1;
                m.save(h).await?;
            }
            w
        } else {
            let mut m = runtime.state.lock().await;
            m.load(h).await?;
            m.control.config.weights.clone()
        };

        let accounts = host::accounts(h).await?;
        let filter_set: Option<std::collections::BTreeSet<&str>> = account_ids
            .as_ref()
            .map(|ids| ids.iter().map(String::as_str).collect());

        let mut by_target: std::collections::BTreeMap<u64, Vec<String>> =
            std::collections::BTreeMap::new();
        let mut skipped = 0usize;
        let mut target_map = std::collections::BTreeMap::<String, u64>::new();
        for acct in &accounts {
            if !acct.supported {
                continue;
            }
            if let Some(set) = &filter_set
                && !set.contains(acct.id.as_str())
            {
                continue;
            }
            let target_w = weights_cfg.weight_for_plan(acct.plan_type.as_deref());
            if acct.weight.unwrap_or(1) == target_w {
                skipped += 1;
                continue;
            }
            by_target.entry(target_w).or_default().push(acct.id.clone());
            target_map.insert(acct.id.clone(), target_w);
        }

        let groups: Vec<(u64, Vec<String>)> = by_target.into_iter().collect();
        let updated_ids = host::batch_update_weights(h, &groups).await?;
        runtime.passive.invalidate_accounts_cache();

        let mut applied_weights = serde_json::Map::new();
        for id in &updated_ids {
            if let Some(&w) = target_map.get(id) {
                applied_weights.insert(id.clone(), json!(w));
            }
        }
        return Ok(json!({
            "ok": true,
            "updated": updated_ids.len(),
            "skipped": skipped,
            "updatedWeights": applied_weights,
            "weights": weights_cfg,
        }));
    }
    if route == ("POST", "api/fast-mode/pricing") {
        let body: Value = if call.payload.is_empty() {
            json!({})
        } else {
            serde_json::from_slice(&call.payload)
                .map_err(|_| host::fault("请求正文必须是有效的 JSON"))?
        };
        let action = body["action"].as_str().unwrap_or("status").trim();
        let include_ultrafast = body["includeUltrafast"].as_bool().unwrap_or(false);
        let catalog = host::get_pricing_catalog(h).await?;
        let mut updated = 0usize;
        let mut reset_count = 0usize;
        match action {
            "status" => {
                let st = host::analyze_openai_fast_pricing(&catalog);
                return Ok(json!({
                    "ok": true,
                    "action": "status",
                    "updated": 0,
                    "reset": 0,
                    "status": st,
                }));
            }
            "apply_1x" => {
                let batches = host::plan_openai_fast_pricing_1x(&catalog, include_ultrafast);
                for (models, pricing) in batches {
                    let count = models.len();
                    host::update_pricing_models(
                        h,
                        "openai",
                        &models,
                        json!({"action": "replace", "pricing": pricing}),
                    )
                    .await?;
                    updated += count;
                }
            }
            "restore" => {
                let (to_reset, to_replace) =
                    host::plan_openai_fast_pricing_restore(&catalog, include_ultrafast);
                if !to_reset.is_empty() {
                    reset_count += to_reset.len();
                    host::update_pricing_models(h, "openai", &to_reset, json!({"action": "reset"}))
                        .await?;
                }
                for (models, pricing) in to_replace {
                    let count = models.len();
                    host::update_pricing_models(
                        h,
                        "openai",
                        &models,
                        json!({"action": "replace", "pricing": pricing}),
                    )
                    .await?;
                    updated += count;
                }
            }
            _ => {
                return Err(host::fault(
                    "不支持的 Fast 计费操作（仅支持 status / apply_1x / restore）",
                ));
            }
        }
        let refreshed = host::get_pricing_catalog(h).await?;
        let st = host::analyze_openai_fast_pricing(&refreshed);
        return Ok(json!({
            "ok": true,
            "action": action,
            "updated": updated,
            "reset": reset_count,
            "status": st,
        }));
    }
    if route == ("POST", "api/fast-mode/account") {
        let body: Value = if call.payload.is_empty() {
            json!({})
        } else {
            serde_json::from_slice(&call.payload).map_err(|_| host::fault("请求体不是有效JSON"))?
        };
        let account_ids: Vec<String> =
            if let Some(arr) = body.get("accountIds").and_then(Value::as_array) {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && s.len() <= 128)
                    .map(str::to_owned)
                    .collect()
            } else if let Some(id) = body.get("accountId").and_then(Value::as_str).map(str::trim)
                && !id.is_empty()
                && id.len() <= 128
            {
                vec![id.to_owned()]
            } else {
                vec![]
            };
        if account_ids.is_empty() || account_ids.len() > 1000 {
            return Err(host::fault("请提供 1 至 1000 个有效账户 ID"));
        }
        // mode: null / "" / "inherit" clears the per-account override so it follows plan tier rule.
        let parsed_mode: Option<domain::FastModeTier> = match body.get("mode") {
            None | Some(Value::Null) => None,
            Some(Value::String(s))
                if s.trim().is_empty() || s.trim().eq_ignore_ascii_case("inherit") =>
            {
                None
            }
            Some(v) => Some(serde_json::from_value(v.clone()).map_err(|_| {
                host::fault("Fast 档位无效（可选 inherit/default/fast/ultrafast/disabled）")
            })?),
        };
        let enable_global = body.get("enableGlobal").and_then(Value::as_bool);
        let mut m = runtime.state.lock().await;
        m.load(h).await?;
        if let Some(on) = enable_global {
            m.control.config.fast_mode.enabled = on;
        }
        for id in &account_ids {
            if let Some(tier) = parsed_mode {
                m.control.config.fast_mode.accounts.insert(id.clone(), tier);
            } else {
                m.control.config.fast_mode.accounts.remove(id);
            }
        }
        m.control.config.fast_mode.validate().map_err(host::fault)?;
        m.control.config_revision += 1;
        m.save(h).await?;
        let fm = m.control.config.fast_mode.clone();
        let rev = m.control.config_revision;
        m.fast_mode.configure(fm.clone());
        return Ok(json!({
            "ok": true,
            "updated": account_ids.len(),
            "fastMode": fm,
            "revision": rev,
        }));
    }
    if route == ("POST", "api/wecom/preview") {
        let body: Value = if call.payload.is_empty() {
            json!({})
        } else {
            serde_json::from_slice(&call.payload).map_err(|_| host::fault("请求体不是有效JSON"))?
        };
        let draft: Option<wecom::WeComConfig> = body
            .get("wecom")
            .filter(|v| !v.is_null())
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(|_| host::fault("企微配置格式无效"))?;
        let slot_id = body["slotId"].as_str().map(str::to_owned);
        let force_refresh = body["forceRefresh"].as_bool().unwrap_or(false);
        let (cfg, monitor, health_map, total_output_usd, wecom_state) = {
            let mut m = runtime.state.lock().await;
            m.load(h).await?;
            m.wecom_preview_snapshot(h, draft).await?
        };
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let max_age = if force_refresh { 0 } else { 60_000 };
        let (accounts_res, usage_pair) = tokio::join!(
            monitor.accounts_cached(h, max_age, ts),
            wecom::fetch_usage_pair(h, &cfg.wecom.digest_timezone, &cfg.key_id, ts),
        );
        let accounts = accounts_res?;
        let slot = cfg.wecom.slot_by_id(slot_id.as_deref());
        let vars = wecom::build_digest_vars(
            &cfg,
            &accounts,
            &health_map,
            total_output_usd,
            &usage_pair,
            &slot,
            ts,
        );
        let markdown = wecom::render_digest_markdown(&cfg.wecom, &slot, &vars);
        return Ok(json!({
            "markdown": markdown,
            "vars": vars,
            "presets": {
                "brief": wecom::PRESET_BRIEF,
                "standard": wecom::PRESET_STANDARD,
            },
            "state": wecom_state,
        }));
    }
    if route == ("GET", "api/health") {
        let mut m = runtime.state.lock().await;
        m.load(h).await?;
        return Ok(m.health_status());
    }
    if route == ("GET", "api/health/timeline") {
        let account_id = query(&call.request, "accountId");
        if account_id.is_empty() || account_id.len() > 128 {
            return Err(host::fault("缺少有效的账户ID"));
        }
        let mut m = runtime.state.lock().await;
        m.load(h).await?;
        return Ok(m.health_timeline(&account_id));
    }
    if route == ("GET", "api/bootstrap") {
        let (keys_res, groups_res, proxies_res) =
            tokio::join!(host::keys(h), host::groups(h), host::proxies(h));
        let keys = keys_res?;
        let groups = groups_res?;
        let proxies = proxies_res.unwrap_or_default();
        let mut m = runtime.state.lock().await;
        m.load(h).await?;
        return Ok(
            json!({"config":m.control.config,"configRevision":m.control.config_revision,"healthRevision":m.health.revision(),"wecomState":m.control.wecom_state,"banks":m.bank_status(),"keys":keys,"groups":groups,"proxies":proxies,"jobs":m.summaries(),"scheduleStates":m.control.schedule_states,"nextDue":m.control.next_due,"scheduleError":m.control.schedule_error,"lastScheduleAt":m.control.last_schedule_at,"errorTrigger":m.trigger_status()}),
        );
    }

    if route == ("GET", "api/models") {
        let models: gateway_plugin_sdk::call::host::ModelListResult = host::meta(
            h,
            "host.models.list",
            json!({
                "client_key_id":query(&call.request, "keyId"), "protocol":"openai",
                "client_version":concat!("cpr-sentinel/", env!("CARGO_PKG_VERSION"))
            }),
        )
        .await?;
        return Ok(json!({"models": models.models}));
    }

    let body: Value = if call.payload.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&call.payload).map_err(|_| host::fault("请求JSON格式无效"))?
    };
    let settings = matches!(route, ("POST", "api/config" | "api/config/preview"));
    // Only routes that advance, mutate, or replace the probe queue / banks need
    // the queue owner lock. Manual group moves, renew toggles, naming, and
    // lifecycle edits only need `runtime.state`, which `probe_ready` releases
    // during all upstream model I/O, so UI clicks never block behind a 120s wave.
    let needs_queue = matches!(
        route,
        (
            "POST",
            "api/submit"
                | "api/schedules/run"
                | "api/cancel"
                | "api/delete"
                | "api/retry-disable"
                | "api/retry-group"
                | "api/banks/downgrade"
                | "api/banks/check"
                | "api/banks/apply"
                | "api/banks/rollback"
                | "api/banks/builtin"
                | "api/migration/import"
                | "api/snapshot/import"
        )
    );
    let _queue = if needs_queue {
        Some(runtime.queue.lock().await)
    } else {
        None
    };
    let mut m = runtime.state.lock().await;
    m.load(h).await?;
    if route == ("POST", "api/config") {
        let cfg = serde_json::from_value(body["config"].clone())
            .map_err(|_| host::fault("配置字段格式无效"))?;
        let revision = body["revision"]
            .as_u64()
            .ok_or_else(|| host::fault("缺少配置版本"))?;
        return manager::Manager::set_config(m, h, cfg, revision).await;
    }
    let mut guard = ReloadOnCancel {
        flag: m.reload_flag(),
        armed: true,
    };
    let result = handle_locked(&mut m, call, body, busy_on_arrival).await;
    guard.armed = false;
    if result.is_err() && !settings {
        m.loaded = false;
    }
    result
}

async fn handle_locked(
    m: &mut manager::Manager,
    call: TypedCall<ManagementRequest>,
    body: Value,
    busy_on_arrival: &std::collections::BTreeSet<String>,
) -> Result<Value, PluginFault> {
    let h = &call.host;
    match (call.request.method.as_str(), call.request.path.as_str()) {
        ("POST", "api/passive/reset") => {
            let account = body["accountId"]
                .as_str()
                .ok_or_else(|| host::fault("缺少账户 ID"))?;
            let request = body["requestId"]
                .as_str()
                .ok_or_else(|| host::fault("缺少观测 ID"))?;
            m.passive.reset(h, account, request).await?;
            Ok(json!({"ok":true}))
        }
        ("GET", "api/progress") => m
            .progress
            .read(Some(query(&call.request, "since").as_str()), true)
            .ok_or_else(|| host::fault("进度尚未准备")),
        ("GET", "api/jobs") => Ok(
            json!({"jobs":m.summaries(),"banks":m.bank_status(),"scheduleStates":m.control.schedule_states,"nextDue":m.control.next_due,"scheduleError":m.control.schedule_error,"errorTrigger":m.trigger_status()}),
        ),
        ("GET", "api/report") => {
            let id = query(&call.request, "id");
            let j = &m
                .jobs
                .iter()
                .find(|(j, _)| j.id == id)
                .ok_or_else(|| host::fault("报告不存在"))?
                .0;
            let mut value = serde_json::to_value(j).unwrap();
            value.as_object_mut().unwrap().remove("samples");
            value.as_object_mut().unwrap().remove("challenges");
            value.as_object_mut().unwrap().remove("pendingOutcome");
            Ok(value)
        }
        ("POST", "api/config/preview") => {
            let mut config = body["config"].clone();
            domain::Config::strip_legacy_mode(&mut config);
            let had_settings = config.get("passive").is_some();
            let mut cfg: domain::Config =
                serde_json::from_value(config).map_err(|_| host::fault("配置字段格式无效"))?;
            cfg.migrate_passive(had_settings);
            cfg.migrate_schedule();
            cfg.normalize_normal_groups();
            cfg.validate(
                &m.active_bank()
                    .models
                    .iter()
                    .map(|model| model.id.clone())
                    .collect::<Vec<_>>(),
            )
            .map_err(host::fault)?;
            Ok(json!({"config":cfg}))
        }
        ("POST", "api/schedules/run") => {
            if body["revision"].as_u64() != Some(m.control.config_revision) {
                return Err(host::fault("计划已更新，请刷新后重试"));
            }
            m.run_now(
                h,
                body["id"].as_str().unwrap_or_default(),
                body["requestId"].as_str().unwrap_or_default(),
                busy_on_arrival,
            )
            .await
        }
        ("POST", "api/banks/downgrade") => {
            if body["confirm"].as_str() != Some("2.2.1")
                || body["revision"].as_u64() != Some(m.control.config_revision)
            {
                return Err(host::fault("请确认已备份并刷新配置"));
            }
            m.prepare_downgrade(h).await?;
            Ok(m.bank_status())
        }
        ("POST", "api/submit") => {
            let ids: Vec<String> = serde_json::from_value(body["accountIds"].clone())
                .map_err(|_| host::fault("账户列表格式错误"))?;
            let id = body["requestId"]
                .as_str()
                .ok_or_else(|| host::fault("缺少提交ID"))?;
            Ok(json!({"submitted":m.submit(h,ids,id,busy_on_arrival).await?}))
        }
        ("POST", "api/cancel") => {
            m.cancel(h, body["id"].as_str(), cancel_source(&body)?)
                .await?;
            Ok(json!({"ok":true}))
        }
        ("POST", "api/delete") => {
            if body.get("ids").is_some_and(|ids| !ids.is_null()) {
                let ids: Vec<String> = serde_json::from_value(body["ids"].clone())
                    .map_err(|_| host::fault("任务ID列表格式错误"))?;
                Ok(m.delete_jobs(h, &ids).await?)
            } else {
                m.delete_job(
                    h,
                    body["id"]
                        .as_str()
                        .ok_or_else(|| host::fault("缺少任务ID"))?,
                )
                .await?;
                Ok(json!({"ok":true,"deleted":1,"skipped":0}))
            }
        }
        ("POST", "api/health/renew") => {
            let account_id = body["accountId"]
                .as_str()
                .ok_or_else(|| host::fault("缺少账户 ID"))?;
            let will_renew = match body.get("willRenew") {
                Some(v) if v.is_boolean() => v.as_bool(),
                Some(v) if v.is_null() => None,
                _ => return Err(host::fault("willRenew 须为布尔值或 null")),
            };
            m.set_account_renew(h, account_id, will_renew).await
        }
        ("POST", "api/health/region") => {
            let ids: Vec<String> = if let Some(arr) = body.get("accountIds") {
                serde_json::from_value(arr.clone())
                    .map_err(|_| host::fault("账户 ID 列表格式无效"))?
            } else {
                let id = body["accountId"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| host::fault("缺少账户 ID"))?;
                vec![id.to_owned()]
            };
            let region = match body.get("region") {
                None | Some(Value::Null) => None,
                Some(v) => {
                    let s = v
                        .as_str()
                        .map(str::trim)
                        .ok_or_else(|| host::fault("充值地区须为字符串或 null"))?;
                    if s.is_empty() {
                        None
                    } else if s.chars().count() > 20 || s.chars().any(char::is_control) {
                        return Err(host::fault("充值地区名称须为 1–20 个有效字符"));
                    } else {
                        Some(s.to_owned())
                    }
                }
            };
            m.set_account_regions(h, &ids, region).await
        }
        ("POST", "api/wecom/test") => {
            let draft: Option<wecom::WeComConfig> = body
                .get("wecom")
                .filter(|v| !v.is_null())
                .map(|v| serde_json::from_value(v.clone()))
                .transpose()
                .map_err(|_| host::fault("企微配置格式无效"))?;
            let kind = body["kind"].as_str().unwrap_or("test");
            let slot_id = body["slotId"].as_str();
            m.wecom_send_test(h, draft, kind, slot_id).await
        }
        ("POST", "api/naming/apply") => {
            let ids: Option<Vec<String>> = body
                .get("accountIds")
                .filter(|v| !v.is_null())
                .map(|v| serde_json::from_value(v.clone()))
                .transpose()
                .map_err(|_| host::fault("账户列表格式错误"))?;
            m.apply_naming(h, ids.as_deref()).await
        }
        ("POST", "api/subscriptions/sync") => {
            let ids: Option<Vec<String>> = body
                .get("accountIds")
                .filter(|v| !v.is_null())
                .map(|v| serde_json::from_value(v.clone()))
                .transpose()
                .map_err(|_| host::fault("账户列表格式错误"))?;
            m.sync_subscriptions(h, ids.as_deref()).await
        }
        ("GET", "api/lifecycle") => m.lifecycle_snapshot(h).await,
        ("POST", "api/lifecycle/detail") => {
            let req: lifecycle::LifecycleDetailRequest =
                serde_json::from_value(body).map_err(|_| host::fault("档案详情参数无效"))?;
            m.lifecycle_detail(h, req).await
        }
        ("POST", "api/lifecycle/sync") => m.sync_lifecycle(h).await,
        ("POST", "api/lifecycle/reconcile") => m.reconcile_lifecycle(h).await,
        ("POST", "api/lifecycle/update") => {
            let patch: lifecycle::ProfileUpdatePatch =
                serde_json::from_value(body).map_err(|_| host::fault("档案更新参数无效"))?;
            m.update_lifecycle(h, patch).await
        }
        ("POST", "api/lifecycle/delete") => {
            let ids: Vec<String> = if let Some(arr) = body.get("ids") {
                serde_json::from_value(arr.clone())
                    .map_err(|_| host::fault("档案 ID 列表格式无效"))?
            } else {
                let id = body["id"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| host::fault("缺少档案 ID"))?;
                vec![id.to_owned()]
            };
            m.delete_lifecycle(h, &ids).await
        }
        ("POST", "api/lifecycle/reset") => m.reset_lifecycle(h).await,
        ("POST", "api/migration/preview") => {
            let bundle: lifecycle::MigrationBundle =
                serde_json::from_value(body).map_err(|_| host::fault("迁移文件格式无效"))?;
            m.preview_migration(h, bundle).await
        }
        ("POST", "api/migration/import") => {
            let bundle: lifecycle::MigrationBundle =
                serde_json::from_value(body).map_err(|_| host::fault("迁移文件格式无效"))?;
            m.apply_migration(h, bundle).await
        }
        ("GET", "api/snapshot/export") => m.export_snapshot(h).await,
        ("POST", "api/snapshot/import") => {
            let snap: lifecycle::FullSnapshot =
                serde_json::from_value(body).map_err(|_| host::fault("快照文件格式无效"))?;
            m.import_snapshot(h, snap).await
        }
        ("POST", "api/retry-disable") => {
            let id = body["id"].as_str().unwrap_or("");
            let i = m
                .jobs
                .iter()
                .position(|(j, _)| j.id == id && j.disable_state == "failed")
                .ok_or_else(|| host::fault("没有可重试的停用操作"))?;
            m.disable(h, i).await?;
            Ok(json!({"ok":true}))
        }
        ("POST", "api/retry-group") => {
            let id = body["id"].as_str().unwrap_or("");
            let i = m
                .jobs
                .iter()
                .position(|(j, _)| j.id == id && j.group_state == "failed")
                .ok_or_else(|| host::fault("没有可重试的移组操作"))?;
            m.move_group(h, i).await?;
            Ok(json!({"ok":true}))
        }
        ("POST", path @ ("api/move-normal" | "api/move-degraded" | "api/move-original")) => {
            let destination = match path {
                "api/move-original" => manager::Destination::Original,
                "api/move-degraded" => manager::Destination::Degraded,
                _ => manager::Destination::Normal,
            };
            if let Some(ids) = body.get("accountIds") {
                if body.get("accountId").is_some() {
                    return Err(host::fault("请仅提交一个账户列表"));
                }
                let ids: Vec<String> = serde_json::from_value(ids.clone())
                    .map_err(|_| host::fault("账户列表格式错误"))?;
                let targets: Vec<String> = match body.get("targetGroupIds") {
                    Some(value) => serde_json::from_value(value.clone())
                        .map_err(|_| host::fault("目标分组格式错误"))?,
                    None => vec![
                        body["targetGroupId"]
                            .as_str()
                            .ok_or_else(|| host::fault("缺少目标分组"))?
                            .to_owned(),
                    ],
                };
                let moved = m.move_accounts(h, &ids, destination, &targets).await?;
                return Ok(json!({"movedIds":moved}));
            }
            let id = body["accountId"].as_str().unwrap_or("");
            if id.is_empty() || id.len() > 128 {
                return Err(host::fault("账户ID无效"));
            }
            let (moved, name) = m.move_account_group(h, id, destination).await?;
            let mut resp = json!({"moved": moved});
            if let Some(next_name) = name {
                resp["name"] = json!(next_name);
            }
            Ok(resp)
        }
        ("POST", "api/banks/check") => {
            m.check_update(h).await?;
            Ok(m.bank_status())
        }
        ("POST", "api/banks/apply") => {
            m.apply_update(h).await?;
            Ok(m.bank_status())
        }
        ("POST", "api/banks/rollback") => {
            m.switch_bank(h, false).await?;
            Ok(m.bank_status())
        }
        ("POST", "api/banks/builtin") => {
            m.switch_bank(h, true).await?;
            Ok(m.bank_status())
        }
        _ => Err(host::fault("管理接口不存在")),
    }
}
/// All model calls stay inside the owning RPC. New submissions are durable
/// before the UI requests dispatch. Overlapping callers share one queue.
async fn run_queue(
    manager: &Runtime,
    host: &HostClient,
    instance_id: &str,
    maintenance: bool,
) -> Result<(), PluginFault> {
    let remaining = || {
        host.remaining_budget()
            .ok_or_else(|| host::fault("调用预算不可用"))
    };
    let window = remaining()?;
    let mut first = true;
    loop {
        let (owner, mut m) = if maintenance {
            // Queue behind brief management calls instead of silently losing
            // an entire maintenance interval. A fault asks CPR to retry.
            let wait = remaining()?.saturating_sub(Duration::from_secs(6));
            tokio::time::timeout(wait, async {
                let owner = manager.queue.lock().await;
                (owner, manager.state.lock().await)
            })
            .await
            .map_err(|_| host::fault("队列仍在处理其他请求，请稍后重试"))?
        } else {
            let Ok(owner) = manager.queue.try_lock() else {
                return Ok(());
            };
            (owner, manager.state.lock().await)
        };
        let budget = remaining()?;
        if budget < Duration::from_secs(6) {
            return Ok(());
        }
        let mut guard = ReloadOnCancel {
            flag: m.reload_flag(),
            armed: true,
        };
        m.instance_id = instance_id.to_owned();
        let progress = m.progress.clone();
        let result = manager::Manager::tick(m, host, budget, window, maintenance && first).await;
        // An error or cancellation must recover from durable state on the next call.
        guard.armed = result.is_err();
        let Some(delay) = result? else { return Ok(()) };
        first = false;
        drop(owner);
        if delay.is_zero() {
            tokio::task::yield_now().await;
        } else {
            progress.wait_for_queue_change(delay).await;
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut session = PluginSession::accept(
        tokio::io::stdin(),
        tokio::io::stdout(),
        SessionConfig::default(),
    )
    .await?;
    let manifest = Manifest::from_author_slice(include_bytes!("../../plugin.json"))?;
    if session.handshake().plugin_id != manifest.plugin_id()?
        || session.handshake().contributes != manifest.contributes
    {
        return Err("插件握手身份不匹配".into());
    }
    // 默认模型请求需要完整的 120 秒，另留准备、并行结果保存和评分时间。
    // CPR 的管理页面在 180 秒超时，给响应传输留出余量。
    session.set_call_budgets(CallBudgets::from([
        (Stage::Maintenance, 180_000),
        (Stage::Management, 170_000),
    ]))?;
    let progress = Arc::new(progress::Progress::new());
    let metrics = Arc::new(metrics::RuntimeMetrics::new());
    let metrics_mw = metrics.clone();
    let metrics_obs = metrics.clone();
    let manager = manager::Manager::new(progress.clone());
    let passive = manager.passive.clone();
    let fast_mode = manager.fast_mode.clone();
    let fast_mode_mw = fast_mode.clone();
    let reasoning_guard_mw = manager.reasoning_guard.clone();
    let completion = passive.clone();
    let usage_acc = manager.usage_acc.clone();
    let management_reload = manager.reload_flag();
    let manager = Arc::new(Runtime {
        queue: Mutex::new(()),
        state: Mutex::new(manager),
        passive: passive.clone(),
        fast_mode,
        metrics,
        model_catalog: Arc::default(),
        today_usage_cache: Arc::default(),
    });
    let background = manager.clone();
    let shutdown = manager.clone();
    let plugin = PluginBuilder::from_json(include_bytes!("../../plugin.json"))?
        .management(registration(), move |call| {
            let manager = manager.clone();
            let progress = progress.clone();
            let reload_signal = management_reload.clone();
            async move {
                let method = call.request.method.clone();
                let request_query = call.request.query.clone();
                let cached = if call.request.method == "GET" {
                    match call.request.path.as_str() {
                        "api/progress" => progress
                            .read(Some(query(&call.request, "since").as_str()), true)
                            .map(|mut value| {
                                // Computed on every poll, even if only time changed.
                                value["dispatchReady"] =
                                    json!(manager.queue.try_lock().is_ok_and(|_owner| {
                                        manager.state.try_lock().is_ok_and(|m| m.has_due_jobs())
                                    }));
                                value
                            }),
                        "api/jobs" => progress.read(None, false),
                        "api/report" => progress.report(&query(&call.request, "id")),
                        _ => None,
                    }
                } else {
                    None
                };
                let result = if let Some(value) = cached {
                    Ok(value)
                } else if method == "POST" && call.request.path == "api/dispatch" {
                    run_queue(&manager, &call.host, &call.context.instance_id, false)
                        .await
                        .map(|()| json!({"ok":true}))
                } else if call.request.method == "POST" && call.request.path == "api/cancel" {
                    match serde_json::from_slice::<Value>(&call.payload) {
                        Ok(body) => match cancel_source(&body).and_then(|source| {
                            progress.cancel(body["id"].as_str(), source)?;
                            Ok(source)
                        }) {
                            Ok(source) => {
                                if let Ok(_owner) = manager.queue.try_lock()
                                    && let Ok(mut m) = manager.state.try_lock()
                                {
                                    let mut guard = ReloadOnCancel {
                                        flag: reload_signal.clone(),
                                        armed: true,
                                    };
                                    let result = m
                                        .cancel(&call.host, body["id"].as_str(), source)
                                        .await
                                        .map(|()| json!({"ok":true}));
                                    guard.armed = false;
                                    if result.is_err() {
                                        m.loaded = false;
                                    }
                                    result
                                } else {
                                    Ok(json!({"ok":true}))
                                }
                            }
                            Err(error) => Err(error),
                        },
                        Err(_) => Err(host::fault("请求JSON格式无效")),
                    }
                } else {
                    let busy_on_arrival = if matches!(
                        call.request.path.as_str(),
                        "api/submit" | "api/schedules/run"
                    ) {
                        progress.busy_accounts()
                    } else {
                        Default::default()
                    };
                    handle(&manager, call, &busy_on_arrival).await
                };
                management::reply(result, &method, &request_query)
            }
        })?
        .middleware(move |call: gateway_plugin_sdk::client::RequestCall| {
            metrics_mw.observe_middleware(&call, host::now());
            let passive = passive.clone();
            let fast_mode = fast_mode_mw.clone();
            let reasoning_guard = reasoning_guard_mw.clone();
            async move {
                let call = reasoning_guard.apply(call).await;
                let call = fast_mode.apply(call).await;
                passive.inspect(call).await
            }
        })?
        // Keep existing CPR scheduler bindings valid on upgrade. Passive
        // observations can only enqueue tests, never exclude candidates.
        .on(methods::SCHEDULE_ACCOUNT, |_| async {
            Ok(TypedReply::new(
                gateway_plugin_sdk::call::policy::AccountScheduleDecision::Delegate,
            ))
        })?
        .on(methods::OBSERVE, move |call| {
            use gateway_plugin_sdk::call::observation::Event;
            // Older CPR instances may still deliver standalone WebSocket frames.
            if let Event::RequestCompleted(event) = call.request {
                metrics_obs.observe_completed(&event, host::now());
                completion.complete(&event);
                usage_acc.record(&event);
            }
            async { Ok(TypedReply::new(Empty {})) }
        })?
        .on(methods::RECONCILE, move |call| {
            let manager = background.clone();
            async move {
                run_queue(&manager, &call.host, &call.context.instance_id, true).await?;
                Ok(TypedReply::new(Empty {}))
            }
        })?
        .build()?;
    let result = session.run(plugin).await;
    shutdown
        .state
        .lock()
        .await
        .engine
        .cleanup()
        .map_err(|e| std::io::Error::other(e.message))?;
    result?;
    Ok(())
}

fn compute_normal_concurrency(
    accounts: &[domain::Account],
    normal_group_ids: &[String],
    target_group_id: &str,
    group_models: &std::collections::BTreeMap<String, Vec<String>>,
    account_models: &std::collections::BTreeMap<String, Vec<String>>,
    now_ms: u64,
) -> Value {
    use std::collections::{BTreeMap, BTreeSet};

    let has_normal_groups = !normal_group_ids.is_empty();
    let mut normal_group_names = BTreeSet::<String>::new();
    let all_group_models: BTreeSet<String> = group_models
        .values()
        .flat_map(|v| v.iter().cloned())
        .collect();

    let mut total_accounts = 0u64;
    let mut schedulable_accounts = 0u64;
    let mut used_slots = 0u64;
    let mut total_slots = 0u64;
    let mut available_slots = 0u64;

    let mut by_tier: BTreeMap<String, (u64, u64, u64, u64, u64)> = BTreeMap::new();
    let mut by_model: BTreeMap<String, (u64, u64, u64, u64, u64)> = BTreeMap::new();

    for acct in accounts.iter().filter(|a| a.supported) {
        let in_scope = if has_normal_groups {
            let mut matched = false;
            for g in &acct.groups {
                if normal_group_ids.contains(&g.id) {
                    normal_group_names.insert(g.name.clone());
                    matched = true;
                }
            }
            matched
        } else {
            target_group_id.is_empty() || !acct.groups.iter().any(|g| g.id == target_group_id)
        };
        if !in_scope {
            continue;
        }
        total_accounts += 1;
        let schedulable = acct.enabled && acct.status == "normal" && !acct.quota_limit_reached;
        let cap_total = acct.capacity_total.or(acct.concurrency_limit).unwrap_or(0);
        let cap_used = acct.capacity_used.unwrap_or(0);
        let cap_avail = if schedulable {
            cap_total.saturating_sub(cap_used)
        } else {
            0
        };
        if schedulable {
            schedulable_accounts += 1;
            total_slots = total_slots.saturating_add(cap_total);
            used_slots = used_slots.saturating_add(cap_used);
            available_slots = available_slots.saturating_add(cap_avail);
        }

        let tier = naming::normalize_plan_key(acct.plan_type.as_deref());
        let te = by_tier.entry(tier).or_default();
        te.0 += 1;
        if schedulable {
            te.1 += 1;
            te.2 = te.2.saturating_add(cap_used);
            te.3 = te.3.saturating_add(cap_total);
            te.4 = te.4.saturating_add(cap_avail);
        }

        if !schedulable {
            continue;
        }

        let mut grp_allowed = BTreeSet::<String>::new();
        for g in &acct.groups {
            if let Some(ms) = group_models.get(&g.id) {
                grp_allowed.extend(ms.iter().cloned());
            }
        }
        let mut models: BTreeSet<String> = if let Some(discovered) = account_models.get(&acct.id) {
            discovered.iter().cloned().collect()
        } else if !grp_allowed.is_empty() {
            grp_allowed.clone()
        } else {
            all_group_models.clone()
        };

        match acct.model_access_mode.as_deref() {
            Some("allowlist") => {
                let allow: BTreeSet<&str> = acct
                    .model_access_models
                    .iter()
                    .map(String::as_str)
                    .collect();
                if models.is_empty() {
                    models = allow.into_iter().map(str::to_owned).collect();
                } else {
                    models.retain(|m| allow.contains(m.as_str()));
                }
            }
            Some("denylist") => {
                let deny: BTreeSet<&str> = acct
                    .model_access_models
                    .iter()
                    .map(String::as_str)
                    .collect();
                models.retain(|m| !deny.contains(m.as_str()));
            }
            _ => {}
        }

        if !grp_allowed.is_empty() {
            models.retain(|m| grp_allowed.contains(m));
        }

        let cooled: BTreeSet<&str> = acct.model_rate_limits.iter().map(String::as_str).collect();
        for m in models {
            let entry = by_model.entry(m.clone()).or_default();
            if cooled.contains(m.as_str()) {
                entry.4 += 1;
            } else {
                entry.0 = entry.0.saturating_add(cap_avail);
                entry.1 = entry.1.saturating_add(cap_used);
                entry.2 = entry.2.saturating_add(cap_total);
                entry.3 += 1;
            }
        }
    }

    let tier_order = [
        "pro500", "pro200", "pro100", "pro", "team5x", "plus", "team", "go", "free", "unknown",
    ];
    let tier_label = |t: &str| match t {
        "pro500" => "Pro 500",
        "pro200" => "Pro 200",
        "pro100" => "Pro 100",
        "pro" => "Pro",
        "team5x" => "Team 5x",
        "plus" => "Plus",
        "team" => "Team 1x",
        "go" => "Go",
        "free" => "Free",
        _ => "其他",
    };
    let mut tiers_out = Vec::new();
    for t in tier_order {
        if let Some(&(accts, sched, u, tot, av)) = by_tier.get(t) {
            tiers_out.push(json!({
                "tier": t,
                "label": tier_label(t),
                "accounts": accts,
                "schedulable": sched,
                "usedSlots": u,
                "totalSlots": tot,
                "availableSlots": av,
            }));
        }
    }

    let mut models_out: Vec<_> = by_model
        .into_iter()
        .map(|(model, (av, u, tot, sched, cooled))| {
            json!({
                "model": model,
                "availableSlots": av,
                "usedSlots": u,
                "totalSlots": tot,
                "schedulableAccounts": sched,
                "cooledAccounts": cooled,
            })
        })
        .collect();
    models_out.sort_by(|a, b| {
        b["availableSlots"]
            .as_u64()
            .cmp(&a["availableSlots"].as_u64())
            .then_with(|| b["totalSlots"].as_u64().cmp(&a["totalSlots"].as_u64()))
            .then_with(|| {
                a["model"]
                    .as_str()
                    .unwrap_or("")
                    .cmp(b["model"].as_str().unwrap_or(""))
            })
    });

    let group_names_vec: Vec<String> = normal_group_names.into_iter().collect();
    let scope_label = if has_normal_groups {
        if group_names_vec.is_empty() {
            "正常分组".into()
        } else {
            format!("正常分组（{}）", group_names_vec.join(" / "))
        }
    } else {
        "未配置正常分组（按全部非降智号）".into()
    };

    json!({
        "scopeLabel": scope_label,
        "normalGroupNames": group_names_vec,
        "totalAccounts": total_accounts,
        "schedulableAccounts": schedulable_accounts,
        "usedSlots": used_slots,
        "totalSlots": total_slots,
        "availableSlots": available_slots,
        "byTier": tiers_out,
        "models": models_out,
        "updatedAt": now_ms,
    })
}

async fn query_global_usage(
    host: &HostClient,
    start_ms: i64,
    end_ms: i64,
    client_key_ref: Option<&str>,
) -> (
    lifecycle::AccountUsageWindow,
    Vec<(String, lifecycle::AccountUsageWindow)>,
) {
    use gateway_plugin_sdk::call::services::usage::{
        QueryUsageStatistics, UsageGrouping, UsageMetric, UsageReadFilter, UsageReadItem,
        UsageRecordFilter, UsageStatisticsMetrics,
    };
    let mut stats = lifecycle::AccountUsageWindow::default();
    let mut by_model: std::collections::BTreeMap<String, lifecycle::AccountUsageWindow> =
        std::collections::BTreeMap::new();
    if end_ms <= start_ms {
        stats.available = true;
        return (stats, vec![]);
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
        batch_size: Some(256),
    };
    let Ok(mut reader) = host.query_usage_statistics(query).await else {
        return (stats, vec![]);
    };
    let parse_metrics = |m: &UsageStatisticsMetrics| {
        let get = |k: UsageMetric| m.values.get(&k).map_or(0, |c| c.get());
        let input_tokens = get(UsageMetric::InputTokens);
        let output_tokens = get(UsageMetric::OutputTokens);
        let total = get(UsageMetric::TotalTokens);
        let usd = m
            .costs
            .iter()
            .filter(|c| c.currency.eq_ignore_ascii_case("USD"))
            .filter_map(|c| c.amount.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .sum::<f64>()
            .max(0.0);
        lifecycle::AccountUsageWindow {
            available: true,
            requests: get(UsageMetric::RequestCount),
            succeeded: get(UsageMetric::SuccessCount),
            failed: get(UsageMetric::FailureCount),
            cancelled: get(UsageMetric::CancelledCount),
            incomplete: get(UsageMetric::IncompleteCount),
            input_tokens,
            output_tokens,
            cached_tokens: get(UsageMetric::CachedInputTokens),
            cache_write_tokens: get(UsageMetric::CacheWriteInputTokens),
            total_tokens: if total > 0 {
                total
            } else {
                input_tokens.saturating_add(output_tokens)
            },
            usd,
        }
    };
    for _ in 0..16 {
        let Ok(Some(batch)) = reader.next_batch().await else {
            break;
        };
        if batch.items.is_empty() {
            break;
        }
        for item in batch.items {
            if let UsageReadItem::Statistics(row) = item {
                let parsed = parse_metrics(&row.metrics);
                match row.group {
                    None => {
                        stats = parsed;
                    }
                    Some(g) => {
                        let model_name = g
                            .model
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or("其他模型")
                            .to_owned();
                        let entry = by_model.entry(model_name).or_default();
                        entry.available = true;
                        entry.requests = entry.requests.saturating_add(parsed.requests);
                        entry.succeeded = entry.succeeded.saturating_add(parsed.succeeded);
                        entry.failed = entry.failed.saturating_add(parsed.failed);
                        entry.cancelled = entry.cancelled.saturating_add(parsed.cancelled);
                        entry.incomplete = entry.incomplete.saturating_add(parsed.incomplete);
                        entry.input_tokens = entry.input_tokens.saturating_add(parsed.input_tokens);
                        entry.output_tokens =
                            entry.output_tokens.saturating_add(parsed.output_tokens);
                        entry.cached_tokens =
                            entry.cached_tokens.saturating_add(parsed.cached_tokens);
                        entry.cache_write_tokens = entry
                            .cache_write_tokens
                            .saturating_add(parsed.cache_write_tokens);
                        entry.total_tokens = entry.total_tokens.saturating_add(parsed.total_tokens);
                        entry.usd += parsed.usd;
                    }
                }
            }
        }
    }
    let _ = reader.close().await;
    if !stats.available && !by_model.is_empty() {
        stats.available = true;
        for w in by_model.values() {
            stats.requests = stats.requests.saturating_add(w.requests);
            stats.succeeded = stats.succeeded.saturating_add(w.succeeded);
            stats.failed = stats.failed.saturating_add(w.failed);
            stats.cancelled = stats.cancelled.saturating_add(w.cancelled);
            stats.incomplete = stats.incomplete.saturating_add(w.incomplete);
            stats.input_tokens = stats.input_tokens.saturating_add(w.input_tokens);
            stats.output_tokens = stats.output_tokens.saturating_add(w.output_tokens);
            stats.cached_tokens = stats.cached_tokens.saturating_add(w.cached_tokens);
            stats.cache_write_tokens = stats
                .cache_write_tokens
                .saturating_add(w.cache_write_tokens);
            stats.total_tokens = stats.total_tokens.saturating_add(w.total_tokens);
            stats.usd += w.usd;
        }
    }
    (stats, by_model.into_iter().collect())
}

fn parse_optional_quota_limit(
    raw: Option<&Value>,
    label: &str,
) -> Result<Option<Option<u8>>, PluginFault> {
    match raw {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(v) => {
            let n = v
                .as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .filter(|n| (1..=100).contains(n))
                .ok_or_else(|| host::fault(format!("{label} 额度上限须为 1 至 100 的整数")))?;
            Ok(Some(Some(n)))
        }
    }
}

fn subtract_usage_window(
    all: &lifecycle::AccountUsageWindow,
    test: &lifecycle::AccountUsageWindow,
) -> lifecycle::AccountUsageWindow {
    if !all.available {
        return lifecycle::AccountUsageWindow::default();
    }
    if !test.available {
        return all.clone();
    }
    let input_tokens = all.input_tokens.saturating_sub(test.input_tokens);
    let output_tokens = all.output_tokens.saturating_sub(test.output_tokens);
    let cached_tokens = all.cached_tokens.saturating_sub(test.cached_tokens);
    lifecycle::AccountUsageWindow {
        available: true,
        usd: (all.usd - test.usd).max(0.0),
        requests: all.requests.saturating_sub(test.requests),
        succeeded: all.succeeded.saturating_sub(test.succeeded),
        failed: all.failed.saturating_sub(test.failed),
        cancelled: all.cancelled.saturating_sub(test.cancelled),
        incomplete: all.incomplete.saturating_sub(test.incomplete),
        input_tokens,
        output_tokens,
        cached_tokens,
        cache_write_tokens: all
            .cache_write_tokens
            .saturating_sub(test.cache_write_tokens),
        total_tokens: all.total_tokens.saturating_sub(test.total_tokens),
    }
}

fn subtract_model_usage(
    all_models: &[(String, lifecycle::AccountUsageWindow)],
    test_models: &[(String, lifecycle::AccountUsageWindow)],
) -> Vec<(String, lifecycle::AccountUsageWindow)> {
    let test_map: std::collections::BTreeMap<&str, &lifecycle::AccountUsageWindow> =
        test_models.iter().map(|(k, v)| (k.as_str(), v)).collect();
    let empty = lifecycle::AccountUsageWindow {
        available: true,
        ..Default::default()
    };
    all_models
        .iter()
        .filter_map(|(name, all_w)| {
            let test_w = test_map.get(name.as_str()).copied().unwrap_or(&empty);
            let real_w = subtract_usage_window(all_w, test_w);
            if real_w.requests > 0 || real_w.usd > 1e-9 || real_w.total_tokens > 0 {
                Some((name.clone(), real_w))
            } else {
                None
            }
        })
        .collect()
}

fn format_usage_bucket(
    stats: &lifecycle::AccountUsageWindow,
    models: &[(String, lifecycle::AccountUsageWindow)],
) -> Value {
    let denom = stats.input_tokens.max(stats.cached_tokens);
    let cache_hit_rate = (denom > 0).then(|| (stats.cached_tokens as f64) * 100.0 / (denom as f64));
    let mut sorted_models: Vec<&(String, lifecycle::AccountUsageWindow)> = models
        .iter()
        .filter(|(_, w)| w.requests > 0 || w.usd > 1e-9 || w.total_tokens > 0)
        .collect();
    sorted_models.sort_by(|a, b| {
        b.1.usd
            .total_cmp(&a.1.usd)
            .then_with(|| b.1.requests.cmp(&a.1.requests))
            .then_with(|| a.0.cmp(&b.0))
    });
    let total_usd = stats.usd.max(0.0);
    let models_json: Vec<Value> = sorted_models
        .into_iter()
        .map(|(name, w)| {
            let m_denom = w.input_tokens.max(w.cached_tokens);
            let m_cache_rate =
                (m_denom > 0).then(|| (w.cached_tokens as f64) * 100.0 / (m_denom as f64));
            let share_pct = if total_usd > 0.0 {
                (w.usd / total_usd * 100.0).clamp(0.0, 100.0)
            } else if stats.requests > 0 {
                (w.requests as f64 / stats.requests as f64 * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            json!({
                "model": name,
                "usd": w.usd,
                "sharePct": share_pct,
                "requests": w.requests,
                "succeeded": w.succeeded,
                "inputTokens": w.input_tokens,
                "outputTokens": w.output_tokens,
                "cachedTokens": w.cached_tokens,
                "cacheWriteTokens": w.cache_write_tokens,
                "totalTokens": w.total_tokens,
                "cacheHitRate": m_cache_rate,
            })
        })
        .collect();
    json!({
        "available": stats.available,
        "usd": stats.usd,
        "requests": stats.requests,
        "succeeded": stats.succeeded,
        "inputTokens": stats.input_tokens,
        "outputTokens": stats.output_tokens,
        "cachedTokens": stats.cached_tokens,
        "cacheWriteTokens": stats.cache_write_tokens,
        "totalTokens": stats.total_tokens,
        "cacheHitRate": cache_hit_rate,
        "models": models_json,
    })
}

fn format_today_usage_payload(
    all_stats: &lifecycle::AccountUsageWindow,
    all_models: &[(String, lifecycle::AccountUsageWindow)],
    test_stats: &lifecycle::AccountUsageWindow,
    test_models: &[(String, lifecycle::AccountUsageWindow)],
    test_key_id: &str,
    timezone: &str,
    now_ms: u64,
) -> Value {
    let has_test_key = !test_key_id.trim().is_empty();
    let real_stats = if has_test_key {
        subtract_usage_window(all_stats, test_stats)
    } else {
        all_stats.clone()
    };
    let real_models = if has_test_key {
        subtract_model_usage(all_models, test_models)
    } else {
        all_models.to_vec()
    };
    let all_bucket = format_usage_bucket(all_stats, all_models);
    let real_bucket = format_usage_bucket(&real_stats, &real_models);
    let test_bucket = format_usage_bucket(test_stats, test_models);
    json!({
        "available": all_stats.available,
        "hasTestKey": has_test_key,
        "testKeyId": if has_test_key { Value::String(test_key_id.to_owned()) } else { Value::Null },
        "usd": all_bucket["usd"],
        "requests": all_bucket["requests"],
        "succeeded": all_bucket["succeeded"],
        "inputTokens": all_bucket["inputTokens"],
        "outputTokens": all_bucket["outputTokens"],
        "cachedTokens": all_bucket["cachedTokens"],
        "cacheWriteTokens": all_bucket["cacheWriteTokens"],
        "totalTokens": all_bucket["totalTokens"],
        "cacheHitRate": all_bucket["cacheHitRate"],
        "models": all_bucket["models"],
        "all": all_bucket,
        "real": real_bucket,
        "test": test_bucket,
        "timezone": timezone,
        "updatedAt": now_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_exposes_all_account_and_management_routes() {
        let reg = registration();
        let has = |method: &str, path: &str| {
            reg.routes
                .iter()
                .any(|r| r.method == method && r.path == path)
        };
        for (method, path) in [
            ("GET", "api/bootstrap"),
            ("GET", "api/accounts"),
            ("GET", "api/concurrency/models"),
            ("GET", "api/usage/today"),
            ("GET", "api/logs/requests"),
            ("GET", "api/logs/detail"),
            ("GET", "api/logs/upstream-errors"),
            ("POST", "api/accounts/refresh"),
            ("POST", "api/accounts/limits"),
            ("POST", "api/accounts/update"),
            ("POST", "api/accounts/enabled"),
            ("POST", "api/accounts/delete"),
            ("POST", "api/accounts/prompt-test"),
            ("POST", "api/weights/apply"),
            ("POST", "api/fast-mode/account"),
            ("POST", "api/fast-mode/pricing"),
            ("GET", "api/siwc/status"),
            ("POST", "api/siwc/action"),
            ("POST", "api/move-normal"),
            ("POST", "api/move-degraded"),
            ("POST", "api/move-original"),
            ("POST", "api/health/renew"),
            ("POST", "api/health/region"),
            ("POST", "api/lifecycle/detail"),
            ("POST", "api/lifecycle/sync"),
            ("POST", "api/lifecycle/reconcile"),
            ("POST", "api/lifecycle/update"),
            ("POST", "api/lifecycle/delete"),
            ("POST", "api/lifecycle/reset"),
            ("POST", "api/wecom/preview"),
            ("POST", "api/wecom/test"),
        ] {
            assert!(
                has(method, path),
                "missing registered route: {method} {path}"
            );
        }
    }

    #[test]
    fn computes_normal_group_and_per_model_concurrency() {
        let normal_group = domain::Group {
            id: "g-norm".into(),
            name: "正常".into(),
        };
        let deg_group = domain::Group {
            id: "g-deg".into(),
            name: "降智".into(),
        };
        let a1 = domain::Account {
            id: "a1".into(),
            name: "pro500".into(),
            provider: "openai".into(),
            enabled: true,
            status: "normal".into(),
            plan_type: Some("promax".into()),
            groups: vec![normal_group.clone()],
            supported: true,
            capacity_used: Some(1),
            capacity_total: Some(4),
            model_rate_limits: vec!["gpt-5.4-pro".into()],
            ..Default::default()
        };
        let a2 = domain::Account {
            id: "a2".into(),
            name: "plus".into(),
            provider: "openai".into(),
            enabled: true,
            status: "normal".into(),
            plan_type: Some("plus".into()),
            groups: vec![normal_group.clone()],
            supported: true,
            capacity_used: Some(0),
            capacity_total: Some(2),
            model_access_mode: Some("denylist".into()),
            model_access_models: vec!["gpt-5.4-pro".into()],
            ..Default::default()
        };
        let a3 = domain::Account {
            id: "a3".into(),
            name: "degraded".into(),
            provider: "openai".into(),
            enabled: true,
            status: "normal".into(),
            plan_type: Some("pro".into()),
            groups: vec![deg_group],
            supported: true,
            capacity_used: Some(0),
            capacity_total: Some(5),
            ..Default::default()
        };
        let mut group_models = std::collections::BTreeMap::new();
        group_models.insert(
            "g-norm".into(),
            vec!["gpt-5.6-sol".into(), "gpt-5.4-pro".into()],
        );
        let mut acct_models = std::collections::BTreeMap::new();
        acct_models.insert(
            "a1".into(),
            vec!["gpt-5.6-sol".into(), "gpt-5.4-pro".into()],
        );
        acct_models.insert(
            "a2".into(),
            vec!["gpt-5.6-sol".into(), "gpt-5.4-pro".into()],
        );
        let res = compute_normal_concurrency(
            &[a1, a2, a3],
            &["g-norm".into()],
            "g-deg",
            &group_models,
            &acct_models,
            1000,
        );
        assert_eq!(res["totalAccounts"], 2);
        assert_eq!(res["schedulableAccounts"], 2);
        assert_eq!(res["totalSlots"], 6);
        assert_eq!(res["usedSlots"], 1);
        assert_eq!(res["availableSlots"], 5);
        let models = res["models"].as_array().unwrap();
        let sol = models.iter().find(|m| m["model"] == "gpt-5.6-sol").unwrap();
        assert_eq!(sol["availableSlots"], 5);
        assert_eq!(sol["totalSlots"], 6);
        assert_eq!(sol["schedulableAccounts"], 2);
        let pro = models.iter().find(|m| m["model"] == "gpt-5.4-pro").unwrap();
        assert_eq!(pro["availableSlots"], 0);
        assert_eq!(pro["cooledAccounts"], 1);
    }

    #[test]
    fn formats_today_usage_and_cache_hit_rate() {
        let stats = lifecycle::AccountUsageWindow {
            available: true,
            usd: 150.0,
            input_tokens: 1_000_000,
            output_tokens: 200_000,
            cached_tokens: 742_000,
            cache_write_tokens: 10_000,
            total_tokens: 1_200_000,
            requests: 520,
            succeeded: 515,
            failed: 5,
            cancelled: 0,
            incomplete: 0,
        };
        let models = vec![
            (
                "gpt-5.6-sol".into(),
                lifecycle::AccountUsageWindow {
                    available: true,
                    usd: 30.0,
                    input_tokens: 200_000,
                    output_tokens: 50_000,
                    cached_tokens: 120_000,
                    total_tokens: 250_000,
                    requests: 120,
                    succeeded: 118,
                    ..Default::default()
                },
            ),
            (
                "gpt-6.3-astra".into(),
                lifecycle::AccountUsageWindow {
                    available: true,
                    usd: 120.0,
                    input_tokens: 800_000,
                    output_tokens: 150_000,
                    cached_tokens: 622_000,
                    total_tokens: 950_000,
                    requests: 400,
                    succeeded: 397,
                    ..Default::default()
                },
            ),
        ];
        let test_stats = lifecycle::AccountUsageWindow {
            available: true,
            usd: 20.0,
            input_tokens: 100_000,
            output_tokens: 20_000,
            cached_tokens: 22_000,
            cache_write_tokens: 0,
            total_tokens: 120_000,
            requests: 100,
            succeeded: 98,
            failed: 2,
            cancelled: 0,
            incomplete: 0,
        };
        let test_models = vec![(
            "gpt-6.3-astra".into(),
            lifecycle::AccountUsageWindow {
                available: true,
                usd: 20.0,
                input_tokens: 100_000,
                output_tokens: 20_000,
                cached_tokens: 22_000,
                total_tokens: 120_000,
                requests: 100,
                succeeded: 98,
                ..Default::default()
            },
        )];
        let payload = format_today_usage_payload(
            &stats,
            &models,
            &test_stats,
            &test_models,
            "key-meter",
            "Asia/Shanghai",
            12345,
        );
        assert_eq!(payload["available"], true);
        assert_eq!(payload["hasTestKey"], true);
        assert!((payload["usd"].as_f64().unwrap() - 150.0).abs() < 1e-6);
        assert!((payload["cacheHitRate"].as_f64().unwrap() - 74.2).abs() < 1e-6);
        // Real = all - test
        assert!((payload["real"]["usd"].as_f64().unwrap() - 130.0).abs() < 1e-6);
        assert_eq!(payload["real"]["requests"], 420);
        assert!((payload["real"]["cacheHitRate"].as_f64().unwrap() - 80.0).abs() < 1e-6);
        assert!((payload["test"]["usd"].as_f64().unwrap() - 20.0).abs() < 1e-6);
        assert_eq!(payload["test"]["requests"], 100);
        let list = payload["models"].as_array().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["model"], "gpt-6.3-astra");
        assert!((list[0]["sharePct"].as_f64().unwrap() - 80.0).abs() < 1e-6);
        assert!((list[0]["cacheHitRate"].as_f64().unwrap() - 77.75).abs() < 1e-6);
        assert_eq!(list[1]["model"], "gpt-5.6-sol");
        assert!((list[1]["sharePct"].as_f64().unwrap() - 20.0).abs() < 1e-6);
        let real_list = payload["real"]["models"].as_array().unwrap();
        assert_eq!(real_list.len(), 2);
        assert!((real_list[0]["usd"].as_f64().unwrap() - 100.0).abs() < 1e-6);
        assert_eq!(real_list[0]["requests"], 300);
        assert!((real_list[1]["usd"].as_f64().unwrap() - 30.0).abs() < 1e-6);
    }
}
