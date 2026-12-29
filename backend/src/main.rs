mod banks;
mod domain;
mod engine;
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
        ("POST", "api/lifecycle/update"),
        ("POST", "api/migration/preview"),
        ("POST", "api/migration/import"),
        ("GET", "api/snapshot/export"),
        ("POST", "api/snapshot/import"),
        ("GET", "api/passive"),
        ("POST", "api/passive/reset"),
        ("GET", "api/accounts"),
        ("POST", "api/accounts/refresh"),
        ("POST", "api/accounts/limits"),
        ("POST", "api/accounts/update"),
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
struct Runtime {
    queue: Mutex<()>,
    state: Mutex<manager::Manager>,
    passive: Arc<passive::Monitor>,
    metrics: Arc<metrics::RuntimeMetrics>,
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
        runtime.metrics.enrich_accounts(&mut rows, host::now());
        let end = offset.saturating_add(500).min(rows.len());
        if offset > rows.len() {
            return Err(host::fault("账户分页位置无效，请刷新"));
        }
        let accounts = manager::Manager::account_page(h, &rows[offset..end]).await?;
        return Ok(
            json!({"accounts":accounts,"nextOffset":if end<rows.len(){Some(end)}else{None}}),
        );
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
        if concurrency_limit.is_none() && rpm_limit.is_none() && outbound_proxy_id.is_none() {
            return Err(host::fault(
                "请至少指定并发上限、RPM 上限或出口代理中的一项",
            ));
        }
        let updated_ids = host::update_accounts_limits(
            h,
            &account_ids,
            concurrency_limit,
            rpm_limit,
            outbound_proxy_id.as_deref(),
        )
        .await?;
        runtime.passive.patch_cached_accounts_limits(
            &updated_ids,
            concurrency_limit,
            rpm_limit,
            outbound_proxy_id.as_deref(),
        );
        return Ok(json!({
            "ok": true,
            "updatedIds": updated_ids,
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
                        .filter(|&n| (1..=65535).contains(&n))
                        .ok_or_else(|| host::fault("权重须为 1 至 65535 的整数"))?;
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
        };
        let account = host::update_account_settings(h, &patch).await?;
        runtime.passive.invalidate_accounts_cache();
        return Ok(json!({
            "ok": true,
            "account": account,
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
            wecom::fetch_usage_pair(h, &cfg.wecom.digest_timezone, ts),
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
        ("POST", "api/lifecycle/update") => {
            let patch: lifecycle::ProfileUpdatePatch =
                serde_json::from_value(body).map_err(|_| host::fault("档案更新参数无效"))?;
            m.update_lifecycle(h, patch).await
        }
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
    let completion = passive.clone();
    let usage_acc = manager.usage_acc.clone();
    let management_reload = manager.reload_flag();
    let manager = Arc::new(Runtime {
        queue: Mutex::new(()),
        state: Mutex::new(manager),
        passive: passive.clone(),
        metrics,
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
            passive.clone().inspect(call)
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
            ("POST", "api/accounts/refresh"),
            ("POST", "api/accounts/limits"),
            ("POST", "api/accounts/update"),
            ("POST", "api/move-normal"),
            ("POST", "api/move-degraded"),
            ("POST", "api/move-original"),
            ("POST", "api/health/renew"),
            ("POST", "api/health/region"),
            ("POST", "api/lifecycle/detail"),
            ("POST", "api/lifecycle/sync"),
            ("POST", "api/lifecycle/update"),
            ("POST", "api/wecom/preview"),
            ("POST", "api/wecom/test"),
        ] {
            assert!(
                has(method, path),
                "missing registered route: {method} {path}"
            );
        }
    }
}
