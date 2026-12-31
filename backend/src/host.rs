use crate::domain::{
    Account, AudioSignal, DetectionMethod, Group, Identity, OutboundProxy, ProbeFailure,
    TriggerCode,
};
use gateway_plugin_sdk::{
    ErrorCode, PluginFault,
    call::{
        host::*,
        middleware::{MiddlewareHeader, http::Version},
        model::WirePayload,
    },
    client::{HostClient, HttpBody, HttpFrame, HttpRequest as DispatchRequest},
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{borrow::Cow, collections::BTreeSet};

pub fn fault(message: impl Into<String>) -> PluginFault {
    PluginFault::new(ErrorCode::Rejected, message)
}
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
pub async fn meta<I: Serialize, O: DeserializeOwned>(
    host: &HostClient,
    method: &str,
    input: I,
) -> Result<O, PluginFault> {
    let r = host
        .call(
            method,
            serde_json::to_value(input).map_err(|_| fault("请求编码失败"))?,
            vec![],
        )
        .await
        .map_err(|e| e.into_plugin_fault())?;
    if !r.payload.is_empty() {
        return Err(fault("宿主元数据格式无效"));
    }
    serde_json::from_value(r.result).map_err(|_| fault("宿主返回格式无效"))
}
pub async fn runtime(host: &HostClient, id: &str) -> Result<AuthRuntimeAccount, PluginFault> {
    let r = host
        .call(
            "host.auth.get_runtime",
            json!({}),
            serde_json::to_vec(&json!({"account_id":id})).unwrap(),
        )
        .await
        .map_err(|e| e.into_plugin_fault())?;
    serde_json::from_slice(&r.payload).map_err(|_| fault("账户运行状态读取失败"))
}
pub fn identity(a: &AuthRuntimeAccount) -> Identity {
    Identity {
        authentication_kind: a.authentication_kind.clone(),
        upstream_user_id: a.upstream_user_id.clone(),
        upstream_account_id: a.upstream_account_id.clone(),
    }
}
pub async fn state_get(
    host: &HostClient,
    ns: &str,
    key: &str,
) -> Result<Option<StateRecord>, PluginFault> {
    let r: StateGetResult = meta(
        host,
        "host.state.get",
        StateGetRequest {
            namespace: ns.into(),
            key: key.into(),
        },
    )
    .await?;
    Ok(r.record)
}
pub const STATE_LIMIT: usize = 250_000;
pub async fn state_put<T: Serialize>(
    host: &HostClient,
    ns: &str,
    key: &str,
    value: &T,
    version: Option<u64>,
) -> Result<u64, PluginFault> {
    let value = serde_json::to_value(value).map_err(|_| fault("状态编码失败"))?;
    if serde_json::to_vec(&value).unwrap().len() > STATE_LIMIT {
        return Err(fault("单条状态超过存储上限"));
    }
    let r: StatePutResult = meta(
        host,
        "host.state.put",
        StatePutRequest {
            namespace: ns.into(),
            key: key.into(),
            value,
            expected_version: version,
        },
    )
    .await?;
    Ok(r.version)
}
pub async fn state_delete(host: &HostClient, ns: &str, key: &str) -> Result<(), PluginFault> {
    if let Some(r) = state_get(host, ns, key).await? {
        let _: StateDeleteResult = meta(
            host,
            "host.state.delete",
            StateDeleteRequest {
                namespace: ns.into(),
                key: key.into(),
                expected_version: r.version,
            },
        )
        .await?;
    }
    Ok(())
}
pub async fn admin(
    host: &HostClient,
    method: &str,
    uri: &str,
    data: Option<Value>,
) -> Result<Value, PluginFault> {
    let body = data
        .map(|v| HttpBody::from_bytes(serde_json::to_vec(&v).unwrap()))
        .unwrap_or_else(HttpBody::empty);
    let mut r = host
        .dispatch_http(DispatchRequest {
            settings: Value::Null,
            method: method.into(),
            uri: uri.into(),
            version: Version::Http11,
            headers: vec![MiddlewareHeader {
                name: "content-type".into(),
                value: b"application/json".to_vec(),
            }],
            timeout_ms: Some(15_000),
            body,
        })
        .await?;
    // CPR 超时可能只返回 408，先保留状态码，避免空响应被误报为格式错误
    if !(200..300).contains(&r.status) {
        let _ = r.body.close().await;
        return Err(fault(match r.status {
            408 | 504 => format!("宿主管理接口超时（HTTP {}）", r.status),
            _ => format!("宿主管理接口失败（HTTP {}）", r.status),
        }));
    }
    let mut bytes = vec![];
    while let Some(frame) = r.body.read().await? {
        if let HttpFrame::Data(c) = frame {
            if bytes.len() + c.len() > 2 * 1024 * 1024 {
                let _ = r.body.close().await;
                return Err(fault("宿主管理接口响应过大"));
            }
            bytes.extend(c);
        }
    }
    let v: Value = serde_json::from_slice(&bytes).map_err(|_| fault("宿主管理接口格式无效"))?;
    if v["code"] != 200 {
        return Err(fault(format!("宿主管理接口失败（HTTP {}）", r.status)));
    }
    Ok(v["data"].clone())
}

#[derive(Clone, Debug)]
pub struct SiwcExtensionTarget {
    pub instance_id: String,
    pub artifact_sha256: String,
    pub revision: u64,
    pub name: String,
    pub version_hint: Option<String>,
}

/// 通过 CPR 官方 `/api/admin/plugins/extensions` 发现已运行的 `personal.cpr-siwc` 扩展实例
pub async fn discover_siwc_extension(
    host: &HostClient,
) -> Result<Option<SiwcExtensionTarget>, PluginFault> {
    let views = admin(host, "GET", "/api/admin/plugins/extensions", None).await?;
    let Some(list) = views.as_array() else {
        return Ok(None);
    };
    for view in list {
        let has_page = view["pages"]
            .as_array()
            .is_some_and(|pages| pages.iter().any(|p| p["id"].as_str() == Some("cpr-siwc")));
        let routes = view["routes"].as_array();
        let has_begin = routes.is_some_and(|rs| {
            rs.iter()
                .any(|r| r["path"].as_str() == Some("api/siwc/begin"))
        });
        let has_toggle = routes.is_some_and(|rs| {
            rs.iter()
                .any(|r| r["path"].as_str() == Some("api/siwc/toggle"))
        });
        if !(has_page && has_begin && has_toggle) {
            continue;
        }
        let target = &view["target"];
        let instance_id = target["instanceId"].as_str().unwrap_or_default().to_owned();
        let artifact_sha256 = target["artifactSha256"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let Some(revision) = target["revision"].as_u64() else {
            continue;
        };
        if instance_id.is_empty() || artifact_sha256.is_empty() {
            continue;
        }
        let version_hint = view["pages"]
            .as_array()
            .and_then(|pages| pages.iter().find(|p| p["id"].as_str() == Some("cpr-siwc")))
            .and_then(|p| p["description"].as_str())
            .map(|s| s.trim().trim_start_matches('v').to_owned())
            .filter(|s| !s.is_empty());
        return Ok(Some(SiwcExtensionTarget {
            instance_id,
            artifact_sha256,
            revision,
            name: view["name"]
                .as_str()
                .unwrap_or("CPR SIWC 双授权")
                .to_owned(),
            version_hint,
        }));
    }
    Ok(None)
}

/// 将 SIWC 管理操作透明转发至已运行的 `cpr-siwc` 插件实例（如遇实例热重载导致 revision 变化或短暂切换则自动重试）
pub async fn call_siwc_extension(
    host: &HostClient,
    method: &str,
    route_path: &str,
    data: Option<Value>,
) -> Result<(SiwcExtensionTarget, Value), PluginFault> {
    let clean_path = route_path.trim_start_matches('/');
    for attempt in 0..3 {
        let Some(target) = discover_siwc_extension(host).await? else {
            if attempt > 0 && attempt < 2 {
                tokio::time::sleep(std::time::Duration::from_millis(450)).await;
                continue;
            }
            return Err(fault(
                "未检测到正在运行的 CPR SIWC 双授权插件（personal.cpr-siwc），请先在 CPR 插件管理安装并启用",
            ));
        };
        let uri = format!(
            "/api/admin/plugins/extensions/{}/{}/{}/api/{clean_path}",
            target.instance_id, target.artifact_sha256, target.revision
        );
        let body = data
            .as_ref()
            .map(|v| HttpBody::from_bytes(serde_json::to_vec(v).unwrap()))
            .unwrap_or_else(HttpBody::empty);
        let headers = if data.is_some() {
            vec![MiddlewareHeader {
                name: "content-type".into(),
                value: b"application/json".to_vec(),
            }]
        } else {
            vec![]
        };
        let mut r = host
            .dispatch_http(DispatchRequest {
                settings: Value::Null,
                method: method.into(),
                uri,
                version: Version::Http11,
                headers,
                timeout_ms: Some(30_000),
                body,
            })
            .await?;
        // 切换 SIWC 开关后 cpr-siwc 会递增 revision 重载，若撞上瞬间过渡期等待 450ms 重查 target 再试
        if attempt < 2 && matches!(r.status, 404 | 409 | 503) {
            let _ = r.body.close().await;
            tokio::time::sleep(std::time::Duration::from_millis(450)).await;
            continue;
        }
        let mut bytes = Vec::new();
        while let Some(frame) = r.body.read().await? {
            if let HttpFrame::Data(c) = frame {
                if bytes.len() + c.len() > 4 * 1024 * 1024 {
                    let _ = r.body.close().await;
                    return Err(fault("SIWC 插件响应过大"));
                }
                bytes.extend_from_slice(&c);
            }
        }
        let parsed = serde_json::from_slice::<Value>(&bytes).ok();
        let err_msg = parsed
            .as_ref()
            .and_then(|v| {
                v["error"]
                    .as_str()
                    .or_else(|| v["error"]["message"].as_str())
                    .or_else(|| v["message"].as_str())
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if !(200..300).contains(&r.status) {
            return Err(fault(match err_msg {
                Some(m) => m,
                None => format!("调用 SIWC 插件失败（HTTP {}）", r.status),
            }));
        }
        let v = parsed.ok_or_else(|| fault("SIWC 插件返回了非 JSON 响应"))?;
        if let Some(err) = v["error"].as_str().filter(|s| !s.trim().is_empty()) {
            return Err(fault(err.to_owned()));
        }
        return Ok((target, v));
    }
    Err(fault("调用 SIWC 插件失败，请稍后重试"))
}
pub async fn refresh_account_token(
    host: &HostClient,
    account_id: &str,
) -> Result<Value, PluginFault> {
    let body =
        HttpBody::from_bytes(serde_json::to_vec(&json!({ "accountId": account_id })).unwrap());
    let mut r = host
        .dispatch_http(DispatchRequest {
            settings: Value::Null,
            method: "POST".into(),
            uri: "/api/admin/accounts/refresh".into(),
            version: Version::Http11,
            headers: vec![MiddlewareHeader {
                name: "content-type".into(),
                value: b"application/json".to_vec(),
            }],
            timeout_ms: Some(30_000),
            body,
        })
        .await?;
    let mut bytes = vec![];
    while let Some(frame) = r.body.read().await? {
        if let HttpFrame::Data(c) = frame {
            if bytes.len() + c.len() > 2 * 1024 * 1024 {
                let _ = r.body.close().await;
                return Err(fault("刷新令牌接口响应过大"));
            }
            bytes.extend(c);
        }
    }
    let parsed = serde_json::from_slice::<Value>(&bytes).ok();
    let host_msg = parsed
        .as_ref()
        .and_then(|v| v["message"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if !(200..300).contains(&r.status) {
        return Err(fault(match (r.status, host_msg.as_deref()) {
            (_, Some(msg)) => format!("刷新令牌失败：{msg}"),
            (408 | 504, None) => format!("刷新令牌超时（HTTP {}）", r.status),
            (_, None) => format!("刷新令牌失败（HTTP {}）", r.status),
        }));
    }
    let v = parsed.ok_or_else(|| fault("刷新令牌接口返回格式无效"))?;
    if v["code"] != 200 {
        let msg = host_msg.as_deref().unwrap_or("宿主返回异常");
        return Err(fault(format!("刷新令牌失败：{msg}")));
    }
    Ok(v["data"].clone())
}
#[derive(Clone, Debug, Default)]
pub struct BatchLimitsOutcome {
    pub updated_ids: Vec<String>,
    pub quota_updated_ids: Vec<String>,
    pub skipped_quota_ids: Vec<String>,
}

async fn send_batch_update(
    host: &HostClient,
    account_ids: &[String],
    concurrency_limit: Option<Option<u64>>,
    rpm_limit: Option<Option<u32>>,
    outbound_proxy_id: Option<&str>,
    quota_settings: Option<&Value>,
) -> Result<Vec<String>, PluginFault> {
    if account_ids.is_empty() {
        return Ok(vec![]);
    }
    let mut updated = Vec::with_capacity(account_ids.len());
    for chunk in account_ids.chunks(1000) {
        let mut payload = serde_json::Map::new();
        payload.insert("accountIds".into(), json!(chunk));
        if let Some(limit) = concurrency_limit {
            payload.insert(
                "concurrencyLimit".into(),
                match limit {
                    Some(v) => json!(v),
                    None => Value::Null,
                },
            );
        }
        if let Some(limit) = rpm_limit {
            payload.insert(
                "rpmLimit".into(),
                match limit {
                    Some(v) => json!(v),
                    None => Value::Null,
                },
            );
        }
        if let Some(proxy_id) = outbound_proxy_id {
            payload.insert("outboundProxyId".into(), json!(proxy_id));
        }
        if let Some(qs) = quota_settings {
            payload.insert("quotaSettings".into(), qs.clone());
        }
        let body = HttpBody::from_bytes(serde_json::to_vec(&Value::Object(payload)).unwrap());
        let mut r = host
            .dispatch_http(DispatchRequest {
                settings: Value::Null,
                method: "POST".into(),
                uri: "/api/admin/accounts/batch-update".into(),
                version: Version::Http11,
                headers: vec![MiddlewareHeader {
                    name: "content-type".into(),
                    value: b"application/json".to_vec(),
                }],
                timeout_ms: Some(20_000),
                body,
            })
            .await?;
        let mut bytes = vec![];
        while let Some(frame) = r.body.read().await? {
            if let HttpFrame::Data(c) = frame {
                if bytes.len() + c.len() > 2 * 1024 * 1024 {
                    let _ = r.body.close().await;
                    return Err(fault("批量更新账户限制接口响应过大"));
                }
                bytes.extend(c);
            }
        }
        let parsed = serde_json::from_slice::<Value>(&bytes).ok();
        let host_msg = parsed
            .as_ref()
            .and_then(|v| v["message"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if !(200..300).contains(&r.status) {
            return Err(fault(match (r.status, host_msg.as_deref()) {
                (_, Some(msg)) => format!("修改账户限制失败：{msg}"),
                (408 | 504, None) => format!("修改账户限制超时（HTTP {}）", r.status),
                (_, None) => format!("修改账户限制失败（HTTP {}）", r.status),
            }));
        }
        let v = parsed.ok_or_else(|| fault("批量更新账户限制接口返回格式无效"))?;
        if v["code"] != 200 {
            let msg = host_msg.as_deref().unwrap_or("宿主返回异常");
            return Err(fault(format!("修改账户限制失败：{msg}")));
        }
        if let Some(ids) = v["data"]["accountIds"].as_array() {
            for id in ids {
                if let Some(s) = id.as_str() {
                    updated.push(s.to_owned());
                }
            }
        } else {
            updated.extend(chunk.iter().cloned());
        }
    }
    Ok(updated)
}

/// Batch updates account weights (`1..=100`) grouped by target weight via CPR's
/// `POST /api/admin/accounts/batch-update`.
pub async fn batch_update_weights(
    host: &HostClient,
    groups: &[(u64, Vec<String>)],
) -> Result<Vec<String>, PluginFault> {
    let mut updated = Vec::new();
    for (weight, account_ids) in groups {
        if account_ids.is_empty() {
            continue;
        }
        if !(1..=crate::domain::MAX_ACCOUNT_WEIGHT).contains(weight) {
            return Err(fault(format!(
                "权重须为 1 至 {} 的整数",
                crate::domain::MAX_ACCOUNT_WEIGHT
            )));
        }
        for chunk in account_ids.chunks(1000) {
            let body = HttpBody::from_bytes(
                serde_json::to_vec(&json!({
                    "accountIds": chunk,
                    "weight": weight,
                }))
                .unwrap(),
            );
            let mut r = host
                .dispatch_http(DispatchRequest {
                    settings: Value::Null,
                    method: "POST".into(),
                    uri: "/api/admin/accounts/batch-update".into(),
                    version: Version::Http11,
                    headers: vec![MiddlewareHeader {
                        name: "content-type".into(),
                        value: b"application/json".to_vec(),
                    }],
                    timeout_ms: Some(20_000),
                    body,
                })
                .await?;
            let mut bytes = vec![];
            while let Some(frame) = r.body.read().await? {
                if let HttpFrame::Data(c) = frame {
                    if bytes.len() + c.len() > 2 * 1024 * 1024 {
                        let _ = r.body.close().await;
                        return Err(fault("批量更新权重接口响应过大"));
                    }
                    bytes.extend(c);
                }
            }
            let parsed = serde_json::from_slice::<Value>(&bytes).ok();
            let host_msg = parsed
                .as_ref()
                .and_then(|v| v["message"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            if !(200..300).contains(&r.status) {
                return Err(fault(match (r.status, host_msg.as_deref()) {
                    (_, Some(msg)) => format!("修改权重失败：{msg}"),
                    (408 | 504, None) => format!("修改权重超时（HTTP {}）", r.status),
                    (_, None) => format!("修改权重失败（HTTP {}）", r.status),
                }));
            }
            let v = parsed.ok_or_else(|| fault("批量更新权重接口返回格式无效"))?;
            if v["code"] != 200 {
                let msg = host_msg.as_deref().unwrap_or("宿主返回异常");
                return Err(fault(format!("修改权重失败：{msg}")));
            }
            if let Some(ids) = v["data"]["accountIds"].as_array() {
                for id in ids {
                    if let Some(s) = id.as_str() {
                        updated.push(s.to_owned());
                    }
                }
            } else {
                updated.extend(chunk.iter().cloned());
            }
        }
    }
    Ok(updated)
}

struct AccountQuotaMeta {
    supported: bool,
    key_5h: Option<String>,
    key_7d: Option<String>,
    settings: Value,
}

async fn accounts_quota_meta(
    host: &HostClient,
    target_ids: &BTreeSet<String>,
) -> Result<std::collections::BTreeMap<String, AccountQuotaMeta>, PluginFault> {
    let mut map = std::collections::BTreeMap::new();
    for page in 1..=1000 {
        let data = admin(
            host,
            "GET",
            &format!("/api/admin/accounts?page={page}&pageSize=100"),
            None,
        )
        .await?;
        let items = data["items"]
            .as_array()
            .ok_or_else(|| fault("账户列表缺少items"))?;
        for a in items {
            let Some(id) = a["id"].as_str() else {
                continue;
            };
            if !target_ids.contains(id) {
                continue;
            }
            let qw = extract_quota_windows(&a["quota"]["windows"]);
            let (key_5h, _, key_7d, _) =
                extract_quota_limits(&a["quotaSettings"], qw.key_5h, qw.key_7d);
            let supported = a["capabilities"]["quotaSettingsSupported"]
                .as_bool()
                .unwrap_or_else(|| a["provider"].as_str() == Some("openai"));
            map.insert(
                id.to_owned(),
                AccountQuotaMeta {
                    supported,
                    key_5h,
                    key_7d,
                    settings: a.get("quotaSettings").cloned().unwrap_or_else(|| json!({})),
                },
            );
        }
        if map.len() >= target_ids.len()
            || items.len() < 100
            || data["total"]
                .as_u64()
                .is_some_and(|total| (page as u64) * 100 >= total)
        {
            return Ok(map);
        }
    }
    Ok(map)
}

pub async fn update_accounts_limits(
    host: &HostClient,
    account_ids: &[String],
    concurrency_limit: Option<Option<u64>>,
    rpm_limit: Option<Option<u32>>,
    outbound_proxy_id: Option<&str>,
    quota_5h_limit: Option<Option<u8>>,
    quota_7d_limit: Option<Option<u8>>,
) -> Result<BatchLimitsOutcome, PluginFault> {
    if account_ids.is_empty() {
        return Ok(BatchLimitsOutcome::default());
    }
    if quota_5h_limit.is_none() && quota_7d_limit.is_none() {
        let updated_ids = send_batch_update(
            host,
            account_ids,
            concurrency_limit,
            rpm_limit,
            outbound_proxy_id,
            None,
        )
        .await?;
        return Ok(BatchLimitsOutcome {
            updated_ids,
            quota_updated_ids: vec![],
            skipped_quota_ids: vec![],
        });
    }

    let target_set: BTreeSet<String> = account_ids.iter().cloned().collect();
    let meta_map = accounts_quota_meta(host, &target_set).await?;
    let mut groups: std::collections::BTreeMap<String, (Value, Vec<String>)> =
        std::collections::BTreeMap::new();
    let mut skipped_quota_ids = Vec::new();
    let mut non_quota_only_ids = Vec::new();
    let has_other_changes =
        concurrency_limit.is_some() || rpm_limit.is_some() || outbound_proxy_id.is_some();

    for id in account_ids {
        let next_qs = meta_map.get(id).and_then(|meta| {
            if !meta.supported {
                return None;
            }
            build_next_quota_settings(
                &meta.settings,
                meta.key_5h.as_deref(),
                meta.key_7d.as_deref(),
                quota_5h_limit,
                quota_7d_limit,
            )
        });
        if let Some(qs) = next_qs {
            let key = serde_json::to_string(&qs).unwrap_or_default();
            groups
                .entry(key)
                .or_insert_with(|| (qs, Vec::new()))
                .1
                .push(id.clone());
        } else {
            skipped_quota_ids.push(id.clone());
            if has_other_changes {
                non_quota_only_ids.push(id.clone());
            }
        }
    }

    if groups.is_empty() && non_quota_only_ids.is_empty() {
        return Err(fault("所选账户均未观测到对应的通用额度窗口，无法设置限额"));
    }

    let mut updated_ids = Vec::with_capacity(account_ids.len());
    let mut quota_updated_ids = Vec::with_capacity(account_ids.len());
    for (_, (qs, ids)) in groups {
        let done = send_batch_update(
            host,
            &ids,
            concurrency_limit,
            rpm_limit,
            outbound_proxy_id,
            Some(&qs),
        )
        .await?;
        quota_updated_ids.extend(done.iter().cloned());
        updated_ids.extend(done);
    }
    if !non_quota_only_ids.is_empty() {
        let done = send_batch_update(
            host,
            &non_quota_only_ids,
            concurrency_limit,
            rpm_limit,
            outbound_proxy_id,
            None,
        )
        .await?;
        updated_ids.extend(done);
    }

    Ok(BatchLimitsOutcome {
        updated_ids,
        quota_updated_ids,
        skipped_quota_ids,
    })
}
pub async fn accounts(host: &HostClient) -> Result<Vec<Account>, PluginFault> {
    let mut result = vec![];
    let mut seen = BTreeSet::new();
    for page in 1..=1000 {
        let data = admin(
            host,
            "GET",
            &format!("/api/admin/accounts?page={page}&pageSize=100"),
            None,
        )
        .await?;
        let items = data["items"]
            .as_array()
            .ok_or_else(|| fault("账户列表缺少items"))?;
        for a in items {
            let id = a["id"]
                .as_str()
                .ok_or_else(|| fault("账户ID无效"))?
                .to_string();
            if !seen.insert(id.clone()) {
                return Err(fault("宿主账户分页重复"));
            }
            let qw = extract_quota_windows(&a["quota"]["windows"]);
            let (quota_5h_key, quota_5h_limit_percent, quota_7d_key, quota_7d_limit_percent) =
                extract_quota_limits(&a["quotaSettings"], qw.key_5h, qw.key_7d);
            let quota_settings_supported = a["capabilities"]["quotaSettingsSupported"]
                .as_bool()
                .unwrap_or_else(|| a["provider"].as_str() == Some("openai"));
            let quota_limit_reached = a["quota"]["limitReached"].as_bool().unwrap_or(false);
            let usage_cost_usd = extract_usage_usd(&a["usage"]);
            let usage_tokens = a["usage"]["totalTokens"].as_u64();
            let usage_requests = a["usage"]["requestCount"].as_u64();
            let upstream_account_id = a["accountId"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let capacity_used = a["capacity"]["usedSlots"].as_u64();
            let capacity_total = a["capacity"]["totalSlots"].as_u64();
            let concurrency_limit = a["concurrencyLimit"].as_u64();
            let rpm_limit = a["rpmLimit"].as_u64().and_then(|v| u32::try_from(v).ok());
            let can_refresh_token = a["capabilities"]["credentialRefresh"]
                .as_bool()
                .unwrap_or(false)
                || a["hasRefreshToken"].as_bool().unwrap_or(false);
            let access_token_expires_at = a["accessTokenExpiresAt"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let notes = a["notes"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let weight = a["weight"].as_u64();
            let outbound_proxy_id = a["outboundProxyId"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let outbound_proxy_endpoint = a["outboundProxyEndpoint"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let proxy_summary = &a["outboundProxySummary"];
            let outbound_proxy_name = proxy_summary["name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let loc = &proxy_summary["detectedLocation"]["location"];
            let proxy_country = loc["country"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let proxy_region = loc["region"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let proxy_city = loc["city"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let proxy_exit_ip = proxy_summary["exitIpv4"]
                .as_str()
                .or_else(|| proxy_summary["detectedLocation"]["exitIpv4"].as_str())
                .or_else(|| proxy_summary["exitIpv6"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let model_access_mode = a["modelAccess"]["mode"]
                .as_str()
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty());
            let model_access_models: Vec<String> = a["modelAccess"]["models"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let now_ms = now() as i64;
            let model_rate_limits: Vec<String> = a["quota"]["modelRateLimits"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            let model = item["model"].as_str()?.trim();
                            if model.is_empty() {
                                return None;
                            }
                            if let Some(until) = item["until"].as_str()
                                && let Ok(dt) = chrono::DateTime::parse_from_rfc3339(until)
                                && dt.timestamp_millis() <= now_ms
                            {
                                return None;
                            }
                            Some(model.to_owned())
                        })
                        .collect()
                })
                .unwrap_or_default();
            result.push(Account {
                id,
                name: a["name"].as_str().unwrap_or_default().into(),
                email: a["email"].as_str().map(str::to_string),
                provider: a["provider"].as_str().unwrap_or_default().into(),
                enabled: a["enabled"].as_bool().unwrap_or(false),
                status: a["status"].as_str().unwrap_or("unknown").into(),
                plan_type: a["planType"].as_str().map(|s| s.trim().to_lowercase()),
                // Missing/malformed memberships cannot safely be recorded as ungrouped.
                groups: serde_json::from_value(a["groups"].clone())
                    .map_err(|_| fault("账户分组信息缺失或格式错误"))?,
                supported: a["provider"] == "openai",
                quota_5h_used: qw.used_5h,
                quota_5h_reset_at: qw.reset_5h,
                quota_5h_key,
                quota_5h_limit_percent,
                quota_7d_used: qw.used_7d,
                quota_7d_reset_at: qw.reset_7d,
                quota_7d_key,
                quota_7d_limit_percent,
                quota_settings_supported,
                quota_limit_reached,
                usage_cost_usd,
                usage_tokens,
                usage_requests,
                upstream_account_id,
                capacity_used,
                capacity_total,
                concurrency_limit,
                rpm_limit,
                active_sessions: None,
                current_rpm: None,
                avg_tps: None,
                error_rate: None,
                stats_requests: None,
                stats_failed: None,
                stats_window: None,
                can_refresh_token,
                access_token_expires_at,
                notes,
                weight,
                outbound_proxy_id,
                outbound_proxy_name,
                outbound_proxy_endpoint,
                proxy_country,
                proxy_region,
                proxy_city,
                proxy_exit_ip,
                model_access_mode,
                model_access_models,
                model_rate_limits,
            });
        }
        if items.len() < 100
            || data["total"]
                .as_u64()
                .is_some_and(|total| result.len() as u64 >= total)
        {
            return Ok(result);
        }
    }
    Err(fault("账户数量超过100000"))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TriggerOrigin {
    Log,
    Passive(u64),
}
impl TriggerOrigin {
    pub fn observed_at(self, fallback: u64) -> u64 {
        match self {
            Self::Log => fallback,
            Self::Passive(at) => at,
        }
    }
}

/// One log entry or a live observation awaiting the same queue checks.
#[derive(Clone, Debug, PartialEq)]
pub struct RequestLog {
    /// Stable identity of the log entry, used for persistent deduplication.
    pub key: String,
    pub origin: TriggerOrigin,
    pub request_id: Option<String>,
    pub account_id: Option<String>,
    pub account_name: Option<String>,
    pub account_email: Option<String>,
    pub codes: Vec<TriggerCode>,
    /// Plugin instance that issued the request, when it was a plugin model call.
    pub plugin_instance: Option<String>,
    /// Short diagnostic shown in the job report.
    pub message: Option<String>,
}

/// Log pages read per maintenance callback; the window is short, so this is
/// only reached by deployments producing hundreds of errors per minute.
const ERROR_LOG_PAGE_SIZE: usize = 50;
const ERROR_LOG_PAGES: usize = 10;

fn first<'a>(item: &'a Value, names: &[&str]) -> Option<&'a Value> {
    names
        .iter()
        .find_map(|name| item.get(*name).filter(|value| !value.is_null()))
}

fn value_string(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| value.as_u64().map(|n| n.to_string()))
}

fn value_code(value: &Value) -> Option<u16> {
    value
        .as_u64()
        .and_then(|n| u16::try_from(n).ok())
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|code| (100..=599).contains(code))
}

fn json_field(value: &Value) -> Cow<'_, Value> {
    value
        .as_str()
        .and_then(|text| serde_json::from_str(text).ok())
        .map_or(Cow::Borrowed(value), Cow::Owned)
}

/// Finds HTTP statuses embedded in diagnostics such as
/// `OpenAI upstream failure: kind=upstream_capacity_unavailable, status=503`.
/// Only a standalone three-digit number directly after `status` is accepted.
pub fn message_codes(text: &str) -> Vec<u16> {
    let lower = text.to_ascii_lowercase();
    let mut codes = vec![];
    let mut offset = 0;
    while let Some(found) = lower[offset..].find("status") {
        let mut rest = &lower[offset + found + "status".len()..];
        for suffix in ["_code", "code"] {
            if let Some(stripped) = rest.strip_prefix(suffix) {
                rest = stripped;
                break;
            }
        }
        let rest = rest.trim_start_matches(['=', ':', ' ', '"', '\'']);
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 3
            && let Ok(code) = rest[..3].parse::<u16>()
            && (100..=599).contains(&code)
            && !codes.contains(&code)
        {
            codes.push(code);
        }
        offset += found + "status".len();
    }
    codes
}

/// Normalizes one entry of CPR's operations error list. Usage-record field
/// names are accepted as well so a proxied or older serializer still works.
pub fn parse_request_log(item: &Value) -> Option<RequestLog> {
    let id = first(item, &["id", "requestId", "request_id"]).and_then(value_string)?;
    let source = item
        .get("metadata")
        .and_then(|m| m.get("source"))
        .and_then(value_string)
        .unwrap_or_else(|| "request".into());
    let account = item.get("account").unwrap_or(&Value::Null);
    let mut codes = vec![];
    for name in [
        "upstreamStatusCode",
        "upstream_status_code",
        "clientStatusCode",
        "client_status_code",
        "statusCode",
        "status_code",
        "errorCode",
        "error_code",
    ] {
        if let Some(code) = item.get(name).and_then(value_code)
            && !codes.contains(&code)
        {
            codes.push(code);
        }
    }
    if let Some(code) = item
        .get("error")
        .and_then(|e| e.get("code"))
        .and_then(value_code)
        && !codes.contains(&code)
    {
        codes.push(code);
    }
    for name in ["message", "errorMessage", "error_message"] {
        if let Some(text) = item.get(name).and_then(Value::as_str) {
            for code in message_codes(text) {
                if !codes.contains(&code) {
                    codes.push(code);
                }
            }
        }
    }
    let plugin_instance = first(item, &["requestKind", "request_kind"])
        .and_then(Value::as_str)
        .filter(|kind| kind.starts_with("plugin_"))
        .and(first(item, &["subagentKind", "subagent_kind"]))
        .and_then(value_string);
    let details =
        json_field(first(item, &["errorDetails", "error_details"]).unwrap_or(&Value::Null));
    let upstream = json_field(&details["upstream"]);
    let mut matches = Vec::new();
    for value in [
        &item["providerErrorCode"],
        &item["provider_error_code"],
        &item["errorCode"],
        &item["error_code"],
        &item["error"]["code"],
        &item["upstreamError"]["code"],
        &details["error"]["code"],
        &upstream["error"]["code"],
        &upstream["response"]["error"]["code"],
    ] {
        if let Some(code) = value.as_str().and_then(TriggerCode::upstream)
            && !matches.contains(&code)
        {
            matches.push(code);
        }
    }
    matches.extend(codes.into_iter().map(TriggerCode::Http));
    Some(RequestLog {
        key: format!("{source}:{id}"),
        origin: TriggerOrigin::Log,
        request_id: first(item, &["requestId", "request_id"])
            .and_then(value_string)
            .or_else(|| (source != "ops_event").then(|| id.clone())),
        account_id: first(item, &["accountId", "account_id"])
            .or_else(|| account.get("id"))
            .and_then(value_string),
        account_name: first(item, &["accountName", "account_name"])
            .or_else(|| account.get("name"))
            .and_then(value_string),
        account_email: first(item, &["accountEmail", "account_email"])
            .or_else(|| account.get("email"))
            .and_then(value_string),
        codes: matches,
        plugin_instance,
        message: first(item, &["message", "errorMessage", "error_message"])
            .and_then(Value::as_str)
            .map(|text| text.chars().take(240).collect()),
    })
}

/// Reads CPR's operations error log since `since_ms`. Unlike usage records,
/// this list carries the upstream HTTP status and also includes intermediate
/// failures that CPR recovered by switching to another account.
pub async fn request_logs(
    host: &HostClient,
    since_ms: u64,
) -> Result<Vec<RequestLog>, PluginFault> {
    let start = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(since_ms as i64)
        .ok_or_else(|| fault("请求日志时间范围无效"))?
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let mut result = vec![];
    for page in 1..=ERROR_LOG_PAGES {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("currentPage", &page.to_string())
            .append_pair("pageSize", &ERROR_LOG_PAGE_SIZE.to_string())
            .append_pair("startTime", &start)
            .finish();
        let data = admin(
            host,
            "GET",
            &format!("/api/admin/operations/errors?{query}"),
            None,
        )
        .await?;
        let items = data["items"]
            .as_array()
            .ok_or_else(|| fault("请求错误日志格式无效"))?;
        result.extend(items.iter().filter_map(parse_request_log));
        if items.len() < ERROR_LOG_PAGE_SIZE
            || data["total"]
                .as_u64()
                .is_some_and(|total| (page * ERROR_LOG_PAGE_SIZE) as u64 >= total)
        {
            break;
        }
    }
    Ok(result)
}

#[derive(Default)]
pub struct UsageRecordsQueryParams<'a> {
    pub page: u32,
    pub page_size: u16,
    pub range: &'a str,
    pub status: &'a str,
    pub error_origin: &'a str,
    pub client_api_key_name: &'a str,
    pub account_search: &'a str,
    pub model: &'a str,
    pub provider: &'a str,
}

#[derive(Default)]
pub struct OpsErrorsQueryParams<'a> {
    pub page: u32,
    pub page_size: u16,
    pub range: &'a str,
    pub search: &'a str,
    pub model: &'a str,
    pub provider: &'a str,
    pub account_id: &'a str,
    pub request_id: &'a str,
}

fn append_time_range_query(
    s: &mut url::form_urlencoded::Serializer<'_, String>,
    range: &str,
    now_ms: u64,
) {
    match range.trim() {
        "1h" | "3h" | "24h" => {
            let span_ms = match range.trim() {
                "1h" => 3_600_000u64,
                "3h" => 3 * 3_600_000u64,
                _ => 24 * 3_600_000u64,
            };
            let start_ms = now_ms.saturating_sub(span_ms);
            if let Some(dt) =
                chrono::DateTime::<chrono::Utc>::from_timestamp_millis(start_ms as i64)
            {
                s.append_pair(
                    "startTime",
                    &dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                );
            } else {
                s.append_pair("period", "today");
            }
        }
        "7d" => {
            s.append_pair("period", "7d");
        }
        "30d" => {
            s.append_pair("period", "30d");
        }
        _ => {
            s.append_pair("period", "today");
        }
    }
}

pub fn build_usage_records_query(p: &UsageRecordsQueryParams<'_>, now_ms: u64) -> String {
    let page = p.page.max(1);
    let page_size = p.page_size.clamp(1, 100);
    let mut s = url::form_urlencoded::Serializer::new(String::new());
    s.append_pair("currentPage", &page.to_string());
    s.append_pair("pageSize", &page_size.to_string());
    let status = match p.status.trim() {
        "success" => "success",
        "error" => "error",
        _ => "all",
    };
    s.append_pair("status", status);
    if status == "error"
        && matches!(
            p.error_origin.trim(),
            "upstream" | "proxy" | "connection" | "unknown"
        )
    {
        s.append_pair("errorOrigin", p.error_origin.trim());
    }
    append_time_range_query(&mut s, p.range, now_ms);
    if !p.client_api_key_name.trim().is_empty() {
        s.append_pair("clientApiKeyName", p.client_api_key_name.trim());
    }
    if !p.account_search.trim().is_empty() {
        s.append_pair("accountSearch", p.account_search.trim());
    }
    if !p.model.trim().is_empty() {
        s.append_pair("model", p.model.trim());
    }
    if !p.provider.trim().is_empty() {
        s.append_pair("provider", p.provider.trim());
    }
    s.finish()
}

pub fn build_ops_errors_query(p: &OpsErrorsQueryParams<'_>, now_ms: u64) -> String {
    let page = p.page.max(1);
    let page_size = p.page_size.clamp(1, 100);
    let mut s = url::form_urlencoded::Serializer::new(String::new());
    s.append_pair("currentPage", &page.to_string());
    s.append_pair("pageSize", &page_size.to_string());
    append_time_range_query(&mut s, p.range, now_ms);
    if !p.search.trim().is_empty() {
        s.append_pair("search", p.search.trim());
    }
    if !p.model.trim().is_empty() {
        s.append_pair("model", p.model.trim());
    }
    if !p.provider.trim().is_empty() {
        s.append_pair("provider", p.provider.trim());
    }
    if !p.account_id.trim().is_empty() {
        s.append_pair("accountId", p.account_id.trim());
    }
    if !p.request_id.trim().is_empty() {
        s.append_pair("requestId", p.request_id.trim());
    }
    s.finish()
}

pub async fn usage_records(
    host: &HostClient,
    params: &UsageRecordsQueryParams<'_>,
) -> Result<Value, PluginFault> {
    let q = build_usage_records_query(params, now());
    admin(host, "GET", &format!("/api/admin/usage/records?{q}"), None).await
}

const LOG_EXCLUDE_FETCH_SIZE: u16 = 100;
const LOG_EXCLUDE_MAX_SCAN_PAGES: u32 = 25;
const LOG_EXCLUDE_EXACT_THRESHOLD: u64 = 1200;
const LOG_EXCLUDE_BATCH_CONCURRENCY: u32 = 4;

struct LogFilterScan {
    filtered: Vec<Value>,
    raw_total: u64,
    raw_scanned: u64,
    hidden_probe: u64,
    exhausted: bool,
}

fn slice_filtered_log_page(
    scan: &LogFilterScan,
    page: u32,
    page_size: u16,
    exclude_key_name: &str,
) -> Value {
    let page = page.max(1);
    let page_size = page_size.clamp(1, 100);
    let need = (page.saturating_sub(1) as usize)
        .saturating_mul(page_size as usize)
        .saturating_add(page_size as usize);

    let total = if scan.exhausted {
        scan.filtered.len() as u64
    } else if scan.raw_scanned == 0 {
        0
    } else {
        let ratio = (scan.filtered.len() as f64) / (scan.raw_scanned as f64);
        let est = (scan.raw_total as f64 * ratio).round() as u64;
        let min_total = if scan.filtered.len() > need {
            (need + 1) as u64
        } else {
            scan.filtered.len() as u64
        };
        est.max(min_total)
            .min(scan.raw_total.saturating_sub(scan.hidden_probe))
    };

    let total_pages = total.div_ceil(u64::from(page_size)).max(1) as u32;
    let actual_page = page.min(total_pages);
    let start = (actual_page.saturating_sub(1) as usize).saturating_mul(page_size as usize);
    let end = start
        .saturating_add(page_size as usize)
        .min(scan.filtered.len());
    let items = if start < scan.filtered.len() {
        scan.filtered[start..end].to_vec()
    } else {
        Vec::new()
    };

    json!({
        "items": items,
        "currentPage": actual_page,
        "pageSize": page_size,
        "total": total,
        "hiddenProbeCount": scan.hidden_probe,
        "totalApproximate": !scan.exhausted,
        "probeKeyName": exclude_key_name,
    })
}

fn append_non_probe_items(
    page_val: &Value,
    exclude_key_name: &str,
    filtered: &mut Vec<Value>,
    raw_scanned: &mut u64,
    hidden_probe: &mut u64,
) -> usize {
    let items = page_val["items"].as_array();
    let count = items.map_or(0, Vec::len);
    *raw_scanned = raw_scanned.saturating_add(count as u64);
    if let Some(arr) = items {
        for item in arr {
            let key_name = item["clientApiKeyName"].as_str().map(str::trim);
            if key_name == Some(exclude_key_name) {
                *hidden_probe = hidden_probe.saturating_add(1);
            } else {
                filtered.push(item.clone());
            }
        }
    }
    count
}

async fn collect_filtered_log_page<F, Fut>(
    page: u32,
    page_size: u16,
    exclude_key_name: &str,
    fetch_page: F,
) -> Result<Value, PluginFault>
where
    F: Fn(u32, u16) -> Fut,
    Fut: std::future::Future<Output = Result<Value, PluginFault>>,
{
    let page = page.max(1);
    let page_size = page_size.clamp(1, 100);
    let exclude = exclude_key_name.trim();
    let need = (page.saturating_sub(1) as usize)
        .saturating_mul(page_size as usize)
        .saturating_add(page_size as usize);

    let first = fetch_page(1, LOG_EXCLUDE_FETCH_SIZE).await?;
    let raw_total = first["total"].as_u64().unwrap_or(0);
    let mut filtered = Vec::with_capacity(page_size as usize * 2);
    let mut raw_scanned = 0u64;
    let mut hidden_probe = 0u64;
    let first_count = append_non_probe_items(
        &first,
        exclude,
        &mut filtered,
        &mut raw_scanned,
        &mut hidden_probe,
    );
    let mut saw_short_page = first_count < LOG_EXCLUDE_FETCH_SIZE as usize;

    let max_src_page = raw_total
        .div_ceil(u64::from(LOG_EXCLUDE_FETCH_SIZE))
        .min(u64::from(LOG_EXCLUDE_MAX_SCAN_PAGES)) as u32;
    let want_exact_total = raw_total <= LOG_EXCLUDE_EXACT_THRESHOLD;

    let mut next_page = 2u32;
    while !saw_short_page && next_page <= max_src_page {
        if !want_exact_total && filtered.len() > need {
            break;
        }
        let batch_end = (next_page + LOG_EXCLUDE_BATCH_CONCURRENCY - 1).min(max_src_page);
        let mut futs = Vec::with_capacity((batch_end - next_page + 1) as usize);
        for p in next_page..=batch_end {
            futs.push(fetch_page(p, LOG_EXCLUDE_FETCH_SIZE));
        }
        let mut results = Vec::with_capacity(futs.len());
        // Run small batches concurrently while preserving strict page order.
        match futs.len() {
            1 => results.push(futs.remove(0).await?),
            2 => {
                let f1 = futs.remove(0);
                let f2 = futs.remove(0);
                let (r1, r2) = tokio::join!(f1, f2);
                results.push(r1?);
                results.push(r2?);
            }
            3 => {
                let f1 = futs.remove(0);
                let f2 = futs.remove(0);
                let f3 = futs.remove(0);
                let (r1, r2, r3) = tokio::join!(f1, f2, f3);
                results.push(r1?);
                results.push(r2?);
                results.push(r3?);
            }
            _ => {
                let f1 = futs.remove(0);
                let f2 = futs.remove(0);
                let f3 = futs.remove(0);
                let f4 = futs.remove(0);
                let (r1, r2, r3, r4) = tokio::join!(f1, f2, f3, f4);
                results.push(r1?);
                results.push(r2?);
                results.push(r3?);
                results.push(r4?);
            }
        }
        for val in &results {
            let n = append_non_probe_items(
                val,
                exclude,
                &mut filtered,
                &mut raw_scanned,
                &mut hidden_probe,
            );
            if n < LOG_EXCLUDE_FETCH_SIZE as usize {
                saw_short_page = true;
                break;
            }
        }
        next_page = batch_end + 1;
    }

    let exhausted = saw_short_page || raw_scanned >= raw_total;
    let scan = LogFilterScan {
        filtered,
        raw_total,
        raw_scanned,
        hidden_probe,
        exhausted,
    };
    Ok(slice_filtered_log_page(&scan, page, page_size, exclude))
}

pub async fn usage_records_excluding_key(
    host: &HostClient,
    params: &UsageRecordsQueryParams<'_>,
    exclude_key_name: &str,
) -> Result<Value, PluginFault> {
    let now_ms = now();
    collect_filtered_log_page(params.page, params.page_size, exclude_key_name, |p, sz| {
        let q = build_usage_records_query(
            &UsageRecordsQueryParams {
                page: p,
                page_size: sz,
                ..*params
            },
            now_ms,
        );
        let path = format!("/api/admin/usage/records?{q}");
        async move { admin(host, "GET", &path, None).await }
    })
    .await
}

pub async fn ops_errors_excluding_key(
    host: &HostClient,
    params: &OpsErrorsQueryParams<'_>,
    exclude_key_name: &str,
) -> Result<Value, PluginFault> {
    let now_ms = now();
    collect_filtered_log_page(params.page, params.page_size, exclude_key_name, |p, sz| {
        let q = build_ops_errors_query(
            &OpsErrorsQueryParams {
                page: p,
                page_size: sz,
                ..*params
            },
            now_ms,
        );
        let path = format!("/api/admin/operations/errors?{q}");
        async move { admin(host, "GET", &path, None).await }
    })
    .await
}

pub async fn usage_record_detail(host: &HostClient, id: &str) -> Result<Value, PluginFault> {
    let clean = id.trim();
    if clean.is_empty() || clean.len() > 256 || clean.chars().any(char::is_control) {
        return Err(fault("请求 ID 无效"));
    }
    let q = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("id", clean)
        .finish();
    admin(
        host,
        "GET",
        &format!("/api/admin/usage/records/detail?{q}"),
        None,
    )
    .await
}

pub async fn ops_errors(
    host: &HostClient,
    params: &OpsErrorsQueryParams<'_>,
) -> Result<Value, PluginFault> {
    let q = build_ops_errors_query(params, now());
    admin(
        host,
        "GET",
        &format!("/api/admin/operations/errors?{q}"),
        None,
    )
    .await
}

pub async fn groups(host: &HostClient) -> Result<Vec<Group>, PluginFault> {
    let mut result = vec![];
    let mut seen = BTreeSet::new();
    for page in 1..=1000 {
        let data = admin(
            host,
            "GET",
            &format!("/api/admin/account-groups/options?page={page}&pageSize=200"),
            None,
        )
        .await?;
        let items = data["items"]
            .as_array()
            .ok_or_else(|| fault("分组列表缺少items"))?;
        for item in items {
            let group: Group =
                serde_json::from_value(item.clone()).map_err(|_| fault("分组信息无效"))?;
            if !seen.insert(group.id.clone()) {
                return Err(fault("宿主分组分页重复"));
            }
            result.push(group);
        }
        if items.len() < 200
            || data["page"]["totalPages"]
                .as_u64()
                .is_some_and(|total| page >= total)
        {
            return Ok(result);
        }
    }
    Err(fault("分组数量超过200000"))
}
pub async fn account_groups(
    host: &HostClient,
    account_id: &str,
) -> Result<Vec<String>, PluginFault> {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("accountId", account_id)
        .finish();
    let data = admin(
        host,
        "GET",
        &format!("/api/admin/accounts/detail?{query}"),
        None,
    )
    .await?;
    if data["account"]["id"].as_str() != Some(account_id) {
        return Err(fault("宿主返回了不同账户，移组已终止"));
    }
    data["account"]["groups"]
        .as_array()
        .ok_or_else(|| fault("账户分组信息缺失"))?
        .iter()
        .map(|g| {
            g["id"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| fault("账户分组ID无效"))
        })
        .collect()
}

pub async fn group_models(host: &HostClient, group_id: &str) -> Result<Vec<String>, PluginFault> {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("id", group_id)
        .finish();
    let data = admin(
        host,
        "GET",
        &format!("/api/admin/account-groups/models?{query}"),
        None,
    )
    .await?;
    Ok(data["models"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m["id"].as_str().or_else(|| m.as_str()))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default())
}

pub async fn account_models(
    host: &HostClient,
    account_id: &str,
) -> Result<Vec<String>, PluginFault> {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("accountId", account_id)
        .finish();
    let data = tokio::time::timeout(
        std::time::Duration::from_secs(6),
        admin(
            host,
            "GET",
            &format!("/api/admin/accounts/models?{query}"),
            None,
        ),
    )
    .await
    .map_err(|_| fault("获取账户模型目录超时"))??;
    Ok(data["models"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m["id"].as_str().or_else(|| m.as_str()))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default())
}

/// Safely renames a CPR account by reading its full settings first and updating only `name`.
pub async fn rename_account(
    host: &HostClient,
    account_id: &str,
    new_name: &str,
) -> Result<bool, PluginFault> {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("accountId", account_id)
        .finish();
    let data = admin(
        host,
        "GET",
        &format!("/api/admin/accounts/detail?{query}"),
        None,
    )
    .await?;
    let acct = &data["account"];
    if acct["id"].as_str() != Some(account_id) {
        return Err(fault("宿主返回了不同账户，改名已终止"));
    }
    if acct["name"].as_str().map(str::trim) == Some(new_name.trim()) {
        return Ok(false);
    }
    let group_ids: Vec<String> = acct["groups"]
        .as_array()
        .ok_or_else(|| fault("账户分组信息缺失"))?
        .iter()
        .filter_map(|g| g["id"].as_str().map(str::to_owned))
        .collect();
    let mut payload = json!({
        "accountId": account_id,
        "name": new_name.trim(),
        "notes": acct.get("notes").cloned().unwrap_or(Value::Null),
        "enabled": acct["enabled"].as_bool().unwrap_or(true),
        "concurrencyLimit": acct.get("concurrencyLimit").cloned().unwrap_or(Value::Null),
        "weight": acct["weight"]
            .as_u64()
            .filter(|&w| (1..=crate::domain::MAX_ACCOUNT_WEIGHT).contains(&w))
            .unwrap_or(1),
        "groupIds": group_ids,
    });
    if let Some(icon) = acct
        .get("platformIcon")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        payload["platformIcon"] = json!(icon);
    }
    if let Some(rpm) = acct.get("rpmLimit") {
        payload["rpmLimit"] = rpm.clone();
    }
    if let Some(ma) = acct.get("modelAccess").filter(|v| !v.is_null()) {
        payload["modelAccess"] = ma.clone();
    }
    if let Some(proxy_id) = acct.get("outboundProxyId").and_then(Value::as_str) {
        payload["outboundProxyId"] = json!(proxy_id);
    }
    admin(host, "POST", "/api/admin/accounts/update", Some(payload)).await?;
    Ok(true)
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSettingsPatch {
    pub account_id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub notes: Option<Option<String>>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub concurrency_limit: Option<Option<u64>>,
    #[serde(default)]
    pub rpm_limit: Option<Option<u32>>,
    #[serde(default)]
    pub weight: Option<u64>,
    #[serde(default)]
    pub group_ids: Option<Vec<String>>,
    /// `Some("")` switches to direct (no proxy); `Some(id)` selects saved proxy; `None` keeps current.
    #[serde(default)]
    pub outbound_proxy_id: Option<String>,
    /// `None` keeps current; `Some(None)` clears 5h limit; `Some(Some(1..=100))` sets 5h limit%.
    #[serde(default)]
    pub quota_5h_limit_percent: Option<Option<u8>>,
    /// `None` keeps current; `Some(None)` clears 7d limit; `Some(Some(1..=100))` sets 7d limit%.
    #[serde(default)]
    pub quota_7d_limit_percent: Option<Option<u8>>,
}

pub(crate) fn build_update_account_payload(
    acct: &Value,
    patch: &AccountSettingsPatch,
) -> Result<Value, PluginFault> {
    let current_groups: Vec<String> = acct["groups"]
        .as_array()
        .ok_or_else(|| fault("账户分组信息缺失"))?
        .iter()
        .filter_map(|g| g["id"].as_str().map(str::to_owned))
        .collect();
    let next_name = match patch.name.as_deref() {
        // Empty string is valid in CPR and clears custom name to display email (common for Antigravity/Gemini OAuth).
        Some(s) => s.trim(),
        None => acct["name"].as_str().unwrap_or_default(),
    };
    let next_notes = match &patch.notes {
        Some(Some(s)) => json!(s.trim()),
        // CPR treats empty string as "clear notes" while null/absent keeps existing notes.
        Some(None) => json!(""),
        None => acct.get("notes").cloned().unwrap_or(Value::Null),
    };
    let next_enabled = patch
        .enabled
        .unwrap_or_else(|| acct["enabled"].as_bool().unwrap_or(true));
    let next_conc = match patch.concurrency_limit {
        Some(Some(v)) => json!(v),
        Some(None) => Value::Null,
        None => acct.get("concurrencyLimit").cloned().unwrap_or(Value::Null),
    };
    let next_weight = match patch.weight {
        Some(w) if (1..=crate::domain::MAX_ACCOUNT_WEIGHT).contains(&w) => w,
        Some(_) => {
            return Err(fault(format!(
                "调度权重须为 1 至 {} 的整数",
                crate::domain::MAX_ACCOUNT_WEIGHT
            )));
        }
        None => acct["weight"]
            .as_u64()
            .filter(|&w| (1..=crate::domain::MAX_ACCOUNT_WEIGHT).contains(&w))
            .unwrap_or(1),
    };
    let next_groups = patch.group_ids.as_ref().unwrap_or(&current_groups);
    let mut payload = json!({
        "accountId": patch.account_id,
        "name": next_name,
        "notes": next_notes,
        "enabled": next_enabled,
        "concurrencyLimit": next_conc,
        "weight": next_weight,
        "groupIds": next_groups,
    });
    if let Some(icon) = acct
        .get("platformIcon")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        payload["platformIcon"] = json!(icon);
    }
    match patch.rpm_limit {
        Some(Some(v)) => payload["rpmLimit"] = json!(v),
        Some(None) => payload["rpmLimit"] = Value::Null,
        None => {
            if let Some(rpm) = acct.get("rpmLimit") {
                payload["rpmLimit"] = rpm.clone();
            }
        }
    }
    if let Some(ma) = acct.get("modelAccess").filter(|v| !v.is_null()) {
        payload["modelAccess"] = ma.clone();
    }
    match patch.outbound_proxy_id.as_deref() {
        Some(proxy_id) => payload["outboundProxyId"] = json!(proxy_id.trim()),
        None => {
            if let Some(proxy_id) = acct.get("outboundProxyId").and_then(Value::as_str) {
                payload["outboundProxyId"] = json!(proxy_id);
            }
        }
    }
    Ok(payload)
}

pub async fn update_account_settings(
    host: &HostClient,
    patch: &AccountSettingsPatch,
) -> Result<Value, PluginFault> {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("accountId", &patch.account_id)
        .finish();
    let data = admin(
        host,
        "GET",
        &format!("/api/admin/accounts/detail?{query}"),
        None,
    )
    .await?;
    let acct = &data["account"];
    if acct["id"].as_str() != Some(patch.account_id.as_str()) {
        return Err(fault("宿主返回了不同账户，更新已终止"));
    }
    let payload = build_update_account_payload(acct, patch)?;
    let body = HttpBody::from_bytes(serde_json::to_vec(&payload).unwrap());
    let mut r = host
        .dispatch_http(DispatchRequest {
            settings: Value::Null,
            method: "POST".into(),
            uri: "/api/admin/accounts/update".into(),
            version: Version::Http11,
            headers: vec![MiddlewareHeader {
                name: "content-type".into(),
                value: b"application/json".to_vec(),
            }],
            timeout_ms: Some(20_000),
            body,
        })
        .await?;
    let mut bytes = vec![];
    while let Some(frame) = r.body.read().await? {
        if let HttpFrame::Data(c) = frame {
            if bytes.len() + c.len() > 2 * 1024 * 1024 {
                let _ = r.body.close().await;
                return Err(fault("更新账户设置响应过大"));
            }
            bytes.extend(c);
        }
    }
    let parsed = serde_json::from_slice::<Value>(&bytes).ok();
    let host_msg = parsed
        .as_ref()
        .and_then(|v| v["message"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if !(200..300).contains(&r.status) {
        return Err(fault(match (r.status, host_msg.as_deref()) {
            (_, Some(msg)) => format!("更新账户设置失败：{msg}"),
            (408 | 504, None) => format!("更新账户设置超时（HTTP {}）", r.status),
            (_, None) => format!("更新账户设置失败（HTTP {}）", r.status),
        }));
    }
    let v = parsed.ok_or_else(|| fault("更新账户设置返回格式无效"))?;
    if v["code"] != 200 {
        let msg = host_msg.as_deref().unwrap_or("宿主返回异常");
        return Err(fault(format!("更新账户设置失败：{msg}")));
    }
    if patch.quota_5h_limit_percent.is_some() || patch.quota_7d_limit_percent.is_some() {
        let quota_supported = acct["capabilities"]["quotaSettingsSupported"]
            .as_bool()
            .unwrap_or_else(|| acct["provider"].as_str() == Some("openai"));
        if !quota_supported {
            return Err(fault("当前提供方暂不支持设置 5h / 7d 额度上限"));
        }
        let qw = extract_quota_windows(&acct["quota"]["windows"]);
        let (key_5h, _, key_7d, _) =
            extract_quota_limits(&acct["quotaSettings"], qw.key_5h, qw.key_7d);
        let existing_qs = acct
            .get("quotaSettings")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let Some(next_qs) = build_next_quota_settings(
            &existing_qs,
            key_5h.as_deref(),
            key_7d.as_deref(),
            patch.quota_5h_limit_percent,
            patch.quota_7d_limit_percent,
        ) else {
            return Err(fault("该账户尚未观测到对应的通用额度窗口，无法设置限额"));
        };
        send_batch_update(
            host,
            std::slice::from_ref(&patch.account_id),
            None,
            None,
            None,
            Some(&next_qs),
        )
        .await?;
    }
    // Re-read account detail so caller gets refreshed proxy summary / groups / capacity / quotaSettings.
    let refreshed = admin(
        host,
        "GET",
        &format!("/api/admin/accounts/detail?{query}"),
        None,
    )
    .await
    .ok();
    Ok(refreshed
        .map(|d| d["account"].clone())
        .unwrap_or_else(|| v["data"]["account"].clone()))
}

pub async fn proxies(host: &HostClient) -> Result<Vec<OutboundProxy>, PluginFault> {
    let mut result = vec![];
    let mut seen = BTreeSet::new();
    for page in 1..=20 {
        let data = admin(
            host,
            "GET",
            &format!("/api/admin/proxies?page={page}&pageSize=100"),
            None,
        )
        .await?;
        let Some(items) = data["items"].as_array() else {
            break;
        };
        for p in items {
            let Some(id) = p["id"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            if !seen.insert(id.to_owned()) {
                continue;
            }
            let loc = if p["detectedLocation"]["location"].is_object() {
                &p["detectedLocation"]["location"]
            } else {
                &p["location"]
            };
            result.push(OutboundProxy {
                id: id.to_owned(),
                name: p["name"].as_str().unwrap_or(id).into(),
                endpoint: p["endpoint"].as_str().unwrap_or_default().into(),
                enabled: p["enabled"].as_bool().unwrap_or(true),
                country: loc["country"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                region: loc["region"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                city: loc["city"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                exit_ip: p["detectedLocation"]["exitIpv4"]
                    .as_str()
                    .or_else(|| p["lastTest"]["exitIpv4"].as_str())
                    .or_else(|| p["lastTest"]["exitIp"].as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            });
        }
        if items.len() < 100 {
            break;
        }
    }
    Ok(result)
}

pub async fn set_account_enabled(
    host: &HostClient,
    account_id: &str,
    enabled: bool,
) -> Result<(), PluginFault> {
    set_accounts_enabled(host, &[account_id.to_owned()], enabled).await
}

pub async fn set_accounts_enabled(
    host: &HostClient,
    account_ids: &[String],
    enabled: bool,
) -> Result<(), PluginFault> {
    if account_ids.is_empty() {
        return Err(fault("请选择要操作的账户"));
    }
    admin(
        host,
        "POST",
        "/api/admin/accounts/batch-update",
        Some(json!({"accountIds": account_ids, "enabled": enabled})),
    )
    .await?;
    Ok(())
}

pub const MAX_DELETE_ACCOUNTS_BATCH: usize = 200;

/// Groups validated account IDs by their CPR provider and chunks each provider to <= 200
/// (CPR's `MAX_ACCOUNT_DELETE_BATCH`).
pub fn group_delete_batches_by_provider(
    account_ids: &[String],
    accounts: &[Account],
) -> Result<Vec<(String, Vec<String>)>, PluginFault> {
    if account_ids.is_empty() {
        return Err(fault("请选择要删除的账户"));
    }
    let lookup: std::collections::BTreeMap<&str, &Account> =
        accounts.iter().map(|a| (a.id.as_str(), a)).collect();
    let mut seen = BTreeSet::new();
    let mut by_provider: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for raw in account_ids {
        let id = raw.trim();
        if id.is_empty() || id.len() > 128 || !id.starts_with("acct_") {
            return Err(fault(format!("账户 ID 格式无效：{id}")));
        }
        if !seen.insert(id.to_owned()) {
            continue;
        }
        let Some(acct) = lookup.get(id) else {
            return Err(fault(format!("账户 {id} 在 CPR 中不存在或已被删除")));
        };
        let provider = acct.provider.trim();
        if provider.is_empty() {
            return Err(fault(format!("账户 {id} 缺少 provider 信息")));
        }
        by_provider
            .entry(provider.to_owned())
            .or_default()
            .push(id.to_owned());
    }
    if by_provider.is_empty() {
        return Err(fault("请选择要删除的账户"));
    }
    let mut batches = Vec::new();
    for (provider, ids) in by_provider {
        for chunk in ids.chunks(MAX_DELETE_ACCOUNTS_BATCH) {
            batches.push((provider.clone(), chunk.to_vec()));
        }
    }
    Ok(batches)
}

/// Permanently deletes accounts from CPR via `POST /api/admin/accounts/delete`.
pub async fn delete_accounts(
    host: &HostClient,
    batches: &[(String, Vec<String>)],
) -> Result<Vec<String>, PluginFault> {
    let mut deleted = Vec::new();
    for (provider, ids) in batches {
        let body = HttpBody::from_bytes(
            serde_json::to_vec(&json!({
                "provider": provider,
                "accountIds": ids,
            }))
            .unwrap(),
        );
        let mut r = host
            .dispatch_http(DispatchRequest {
                settings: Value::Null,
                method: "POST".into(),
                uri: "/api/admin/accounts/delete".into(),
                version: Version::Http11,
                headers: vec![MiddlewareHeader {
                    name: "content-type".into(),
                    value: b"application/json".to_vec(),
                }],
                timeout_ms: Some(30_000),
                body,
            })
            .await?;
        let mut bytes = vec![];
        while let Some(frame) = r.body.read().await? {
            if let HttpFrame::Data(c) = frame {
                if bytes.len() + c.len() > 2 * 1024 * 1024 {
                    let _ = r.body.close().await;
                    return Err(fault("删除账户响应过大"));
                }
                bytes.extend(c);
            }
        }
        let parsed = serde_json::from_slice::<Value>(&bytes).ok();
        let host_msg = parsed
            .as_ref()
            .and_then(|v| v["message"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if !(200..300).contains(&r.status) {
            return Err(fault(match (r.status, host_msg.as_deref()) {
                (_, Some(msg)) => format!("删除账户失败：{msg}"),
                (408 | 504, None) => format!("删除账户超时（HTTP {}）", r.status),
                (_, None) => format!("删除账户失败（HTTP {}）", r.status),
            }));
        }
        let v = parsed.ok_or_else(|| fault("删除账户接口返回格式无效"))?;
        if v["code"] != 200 {
            let msg = host_msg.as_deref().unwrap_or("宿主返回异常");
            return Err(fault(format!("删除账户失败：{msg}")));
        }
        if let Some(arr) = v["data"]["accountIds"].as_array() {
            for item in arr {
                if let Some(id) = item.as_str() {
                    deleted.push(id.to_owned());
                }
            }
        } else {
            deleted.extend(ids.iter().cloned());
        }
    }
    Ok(deleted)
}

/// Reads subscription expiry and renewal info from CPR `/api/admin/accounts/personal-info`.
pub async fn personal_info(
    host: &HostClient,
    account_id: &str,
) -> Result<Option<crate::health::SubscriptionCache>, PluginFault> {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("accountId", account_id)
        .finish();
    let data = admin(
        host,
        "GET",
        &format!("/api/admin/accounts/personal-info?{query}"),
        None,
    )
    .await?;
    let sub = &data["subscription"];
    if sub.is_null() {
        return Ok(None);
    }
    let expires_at = sub["expiresAt"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let will_renew = sub["willRenew"].as_bool();
    let billing_period = sub["billingPeriod"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let billing_currency = sub["billingCurrency"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_uppercase());
    Ok(Some(crate::health::SubscriptionCache {
        expires_at,
        will_renew,
        billing_period,
        billing_currency,
        checked_at: now(),
    }))
}

#[derive(Default)]
struct ExtractedQuotaWindows {
    used_5h: Option<f64>,
    reset_5h: Option<String>,
    key_5h: Option<String>,
    used_7d: Option<f64>,
    reset_7d: Option<String>,
    key_7d: Option<String>,
}

fn classify_quota_key_slot(raw_key: &str) -> Option<&'static str> {
    let key = raw_key.to_ascii_lowercase();
    if key.contains("604800s")
        || key.contains("7d")
        || key.contains("week")
        || key.contains("secondary_window")
    {
        Some("7d")
    } else if key.contains("18000s")
        || key.contains("5h")
        || key.contains("short")
        || key.contains("primary_window")
    {
        Some("5h")
    } else {
        None
    }
}

fn extract_quota_limits(
    quota_settings: &Value,
    mut key_5h: Option<String>,
    mut key_7d: Option<String>,
) -> (Option<String>, Option<u8>, Option<String>, Option<u8>) {
    let Some(obj) = quota_settings.as_object() else {
        return (key_5h, None, key_7d, None);
    };
    let read_pct = |k: &str| {
        obj.get(k)
            .and_then(|v| v["limitPercent"].as_u64())
            .and_then(|n| u8::try_from(n).ok())
            .filter(|n| (1..=100).contains(n))
    };
    let mut lim_5h = key_5h.as_deref().and_then(read_pct);
    let mut lim_7d = key_7d.as_deref().and_then(read_pct);
    for (k, v) in obj {
        let pct = v["limitPercent"]
            .as_u64()
            .and_then(|n| u8::try_from(n).ok())
            .filter(|n| (1..=100).contains(n));
        match classify_quota_key_slot(k) {
            Some("5h") => {
                if key_5h.is_none() {
                    key_5h = Some(k.clone());
                }
                if lim_5h.is_none() {
                    lim_5h = pct;
                }
            }
            Some("7d") => {
                if key_7d.is_none() {
                    key_7d = Some(k.clone());
                }
                if lim_7d.is_none() {
                    lim_7d = pct;
                }
            }
            _ => {}
        }
    }
    (key_5h, lim_5h, key_7d, lim_7d)
}

/// Builds the next CPR `quotaSettings` object while preserving existing `warmup` settings
/// and untouched buckets. Returns `None` when none of the requested patches can apply to
/// this account (for example setting a 5h limit on a Pro account that only has a 7d window).
pub fn build_next_quota_settings(
    existing: &Value,
    key_5h: Option<&str>,
    key_7d: Option<&str>,
    patch_5h: Option<Option<u8>>,
    patch_7d: Option<Option<u8>>,
) -> Option<Value> {
    if patch_5h.is_none() && patch_7d.is_none() {
        return None;
    }
    let mut map: std::collections::BTreeMap<String, Value> = std::collections::BTreeMap::new();
    if let Some(obj) = existing.as_object() {
        for (k, v) in obj {
            let lim = v.get("limitPercent").cloned().unwrap_or(Value::Null);
            let warmup = v.get("warmup").cloned().unwrap_or(Value::Null);
            if !lim.is_null() || !warmup.is_null() {
                map.insert(k.clone(), json!({ "limitPercent": lim, "warmup": warmup }));
            }
        }
    }

    let mut apply_slot = |key: Option<&str>, patch: Option<Option<u8>>| -> bool {
        let Some(p) = patch else {
            return false;
        };
        match p {
            Some(pct) => {
                let Some(k) = key.filter(|s| !s.trim().is_empty()) else {
                    return false;
                };
                let warmup = map
                    .get(k)
                    .and_then(|v| v.get("warmup"))
                    .cloned()
                    .unwrap_or(Value::Null);
                map.insert(
                    k.to_owned(),
                    json!({ "limitPercent": pct, "warmup": warmup }),
                );
                true
            }
            None => {
                if let Some(k) = key.filter(|s| !s.trim().is_empty())
                    && let Some(cur) = map.get(k).cloned()
                {
                    let warmup = cur.get("warmup").cloned().unwrap_or(Value::Null);
                    if warmup.is_null() {
                        map.remove(k);
                    } else {
                        map.insert(
                            k.to_owned(),
                            json!({ "limitPercent": Value::Null, "warmup": warmup }),
                        );
                    }
                }
                true
            }
        }
    };

    let applied_5h = apply_slot(key_5h, patch_5h);
    let applied_7d = apply_slot(key_7d, patch_7d);
    if !applied_5h && !applied_7d {
        return None;
    }
    let mut out = serde_json::Map::new();
    for (k, v) in map {
        out.insert(k, v);
    }
    Some(Value::Object(out))
}

fn extract_quota_windows(windows: &Value) -> ExtractedQuotaWindows {
    let Some(list) = windows.as_array() else {
        return ExtractedQuotaWindows::default();
    };
    let mut out = ExtractedQuotaWindows::default();
    for prefer_account_wide in [true, false] {
        for w in list {
            let is_account_wide = w["accountWide"].as_bool().unwrap_or(true);
            if is_account_wide != prefer_account_wide {
                continue;
            }
            let used = w["usedPercent"]
                .as_f64()
                .or_else(|| w["limitReached"].as_bool().filter(|&b| b).map(|_| 100.0));
            let reset = w["resetAt"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let secs = w["windowSeconds"].as_u64().unwrap_or(0);
            let raw_key = w["key"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let key = raw_key.as_deref().unwrap_or_default().to_ascii_lowercase();
            let role = w["role"].as_str().unwrap_or_default().to_ascii_lowercase();
            let label = w["windowLabelDisplay"]
                .as_str()
                .or_else(|| w["labelDisplay"].as_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            // Classify by explicit window duration first so single-window 7d
            // Pro/ProMax primary windows are never misclassified as 5h.
            let slot = if (518_400..=691_200).contains(&secs) {
                Some("7d")
            } else if (14_400..=21_600).contains(&secs) {
                Some("5h")
            } else if (172_800..2_160_000).contains(&secs) {
                Some("7d")
            } else if secs > 0 {
                Some("5h")
            } else if key.contains("7d")
                || key.contains("week")
                || label.contains("周")
                || label.contains("7d")
                || label.contains("7日")
            {
                Some("7d")
            } else if key.contains("5h")
                || key.contains("short")
                || label.contains("5小时")
                || label.contains("5h")
            {
                Some("5h")
            } else if role == "secondary" {
                Some("7d")
            } else if role == "primary" {
                Some("5h")
            } else {
                None
            };
            match slot {
                Some("5h") => {
                    if is_account_wide && out.key_5h.is_none() && raw_key.is_some() {
                        out.key_5h = raw_key;
                    }
                    if out.used_5h.is_none() && (used.is_some() || reset.is_some()) {
                        out.used_5h = used;
                        out.reset_5h = reset;
                    }
                }
                Some("7d") => {
                    if is_account_wide && out.key_7d.is_none() && raw_key.is_some() {
                        out.key_7d = raw_key;
                    }
                    if out.used_7d.is_none() && (used.is_some() || reset.is_some()) {
                        out.used_7d = used;
                        out.reset_7d = reset;
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn extract_usage_usd(usage: &Value) -> Option<f64> {
    if let Some(list) = usage["costs"].as_array() {
        for item in list {
            if item["currency"]
                .as_str()
                .is_some_and(|c| c.eq_ignore_ascii_case("USD"))
                && let Some(amount) = item["estimatedAmount"]
                    .as_str()
                    .and_then(|s| s.parse::<f64>().ok())
                    .or_else(|| item["estimatedAmount"].as_f64())
                && amount.is_finite()
            {
                return Some(amount);
            }
        }
    }
    usage["billingAmountUsd"]
        .as_str()
        .and_then(|s| s.parse::<f64>().ok())
        .or_else(|| usage["billingAmountUsd"].as_f64())
        .filter(|v| v.is_finite())
}
pub async fn keys(host: &HostClient) -> Result<Vec<ClientKey>, PluginFault> {
    let mut cursor = None;
    let mut keys = vec![];
    let mut seen = BTreeSet::new();
    loop {
        let p = host
            .list_keys(KeyListRequest { cursor, limit: 100 })
            .await?;
        keys.extend(p.keys.into_iter().filter(|k| k.enabled));
        cursor = p.next_cursor;
        let Some(c) = &cursor else { return Ok(keys) };
        if !seen.insert(c.clone()) || seen.len() > 100 {
            return Err(fault("Key分页无效"));
        }
    }
}

pub struct ExecutionError {
    pub request_id: Option<String>,
    pub message: String,
    pub permanent: bool,
    pub diagnostics: crate::domain::ProbeDiagnostics,
}

pub struct ExecutionResult {
    pub request_id: Option<String>,
    pub text: Option<String>,
    pub diagnostics: crate::domain::ProbeDiagnostics,
}

fn failure_token(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|token| {
            !token.is_empty()
                && token.len() <= 96
                && token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        })
        .map(str::to_owned)
}

fn fault_status(error: &PluginFault) -> Option<u16> {
    error
        .http_status
        .or_else(|| error.response.as_ref().map(|r| r.status))
}

fn probe_failure(error: &PluginFault) -> Option<ProbeFailure> {
    let details = error.details.as_ref().unwrap_or(&Value::Null);
    let provider = &details["provider"];
    let failure = ProbeFailure {
        classification: failure_token(&details["kind"]),
        code: failure_token(&provider["code"]).or_else(|| failure_token(&details["code"])),
        retry_after_ms: provider["retry_after_ms"]
            .as_u64()
            .or_else(|| details["retry_after_ms"].as_u64()),
        http_status: fault_status(error),
    };
    (failure.classification.is_some()
        || failure.code.is_some()
        || failure.retry_after_ms.is_some()
        || failure.http_status.is_some())
    .then_some(failure)
}

/// Pin every probe to its submitted account. The host resolves credentials and
/// the account's configured outbound proxy from this account ID; omitting it
/// would allow normal account selection to choose a different route.
fn model_execute_request(account_id: &str, key_id: &str, model: &str) -> ModelExecuteRequest {
    ModelExecuteRequest {
        client_key_id: Some(key_id.into()),
        model: model.into(),
        protocol: "openai".into(),
        operation: ModelOperation::Generate,
        provider: Some("openai".into()),
        account_id: Some(account_id.into()),
        previous_response_id: None,
    }
}

// A generic invalid_value can refer to any parameter. Only match the model's
// explicit modality rejection or the specific short-clip validation result.
fn audio_error(code: Option<&str>, message: &str) -> Option<AudioSignal> {
    let message = message.trim().trim_end_matches('.');
    if code == Some("audio_too_short")
        || message.eq_ignore_ascii_case("The audio input is too short")
    {
        Some(AudioSignal::TooShort)
    } else if message.eq_ignore_ascii_case("Audio input is not supported by this model")
        || code == Some("audio_input_not_supported")
    {
        Some(AudioSignal::Unsupported)
    } else {
        None
    }
}

fn audio_fault(e: &PluginFault) -> Option<AudioSignal> {
    if fault_status(e).is_some_and(|status| !matches!(status, 200 | 400 | 422)) {
        return None;
    }
    let details = e.details.as_ref().unwrap_or(&Value::Null);
    let provider = &details["provider"];
    let code = provider["code"]
        .as_str()
        .or_else(|| details["code"].as_str());
    if let Some(signal) = audio_error(code, &e.message) {
        return Some(signal);
    }
    // RPC v9 carries the raw HTTP response separately from the provider details.
    let from_json = |data: &Value| {
        let error = data
            .get("error")
            .or_else(|| data.pointer("/response/error"))
            .unwrap_or(data);
        audio_error(
            error["code"].as_str(),
            error["message"].as_str().unwrap_or_default(),
        )
    };
    from_json(&json_field(&provider["raw_upstream_error"])).or_else(|| {
        let response = e.response.as_ref()?;
        let data = serde_json::from_slice(&response.body).ok()?;
        from_json(&data)
    })
}

#[derive(Clone, Copy, Default)]
pub struct ExecuteOverrides<'a> {
    pub model: Option<&'a str>,
    pub reasoning: Option<&'a str>,
    pub prefer_buffered: bool,
}

pub async fn execute(
    host: &HostClient,
    job: &crate::domain::Job,
    prompt: &str,
    overrides: ExecuteOverrides<'_>,
    parent_deadline: Option<tokio::time::Instant>,
    target_window: std::time::Duration,
    progress: std::sync::Arc<crate::progress::Progress>,
) -> Result<ExecutionResult, Box<ExecutionError>> {
    let cfg = &job.config;
    let method = job.current_method();
    let model = overrides
        .model
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| {
            if method == DetectionMethod::Fingerprint {
                &cfg.request_model
            } else {
                cfg.effective_probe_model()
            }
        });
    let reasoning = overrides
        .reasoning
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .unwrap_or(cfg.reasoning_effort.as_str());
    let mut stream = None;
    let mut request_id = None;
    let started = tokio::time::Instant::now();
    let mut response = StreamResponse::default();
    let configured_deadline = (cfg.timeout_seconds != 0)
        .then(|| started.checked_add(std::time::Duration::from_secs(cfg.timeout_seconds)))
        .flatten();
    let host_limited = parent_deadline
        .is_some_and(|parent| configured_deadline.is_none_or(|configured| parent <= configured));
    let deadline = match (configured_deadline, parent_deadline) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    let budget_ms = deadline.map(|deadline| {
        deadline
            .saturating_duration_since(started)
            .as_millis()
            .min(u128::from(u64::MAX)) as u64
    });
    let request = async {
        let body = if method == DetectionMethod::Audio {
            use base64::{Engine as _, engine::general_purpose::STANDARD};
            let wav = STANDARD.encode(include_bytes!("../../demo.wav"));
            json!({
                "model": model,
                "input": [{"role":"user","content":[
                    {"type":"input_audio","audio_url":format!("data:audio/wav;base64,{wav}")},
                    {"type":"input_text","text":prompt}
                ]}],
                "instructions": "Answer concisely.",
                "stream": true,
                "store": false
            })
        } else if method == DetectionMethod::TopP {
            // Leave top_p unset so the response reflects the upstream default.
            json!({
                "model": model,
                "input": [{"role":"user","content":[{"type":"input_text","text":prompt}]}],
                "reasoning": {"effort":"low"},
                "stream": true,
                "store": false
            })
        } else {
            let mut body = json!({"model":model,"input":[{"role":"user","content":[{"type":"input_text","text":prompt}]}],"stream":true,"store":false,"max_output_tokens":cfg.max_output_tokens});
            if let Some(t) = cfg.temperature {
                body["temperature"] = json!(t);
            }
            if !reasoning.is_empty() {
                body["reasoning"] = json!({"effort":reasoning});
            }
            body
        };
        let req_params =
            serde_json::to_value(model_execute_request(&job.account_id, &cfg.key_id, model))
                .unwrap();
        let req_body = serde_json::to_vec(&body).unwrap();
        // CPR caps `host.model.execute_stream` at 16 open streams per callback
        // (`MAX_MODEL_STREAMS_PER_CALL`). Waves with <= 16 concurrent probes
        // keep streaming for live byte progress and partial-output salvage on
        // timeout; waves > 16 switch to `host.model.execute` (buffered up to
        // 1 MiB) so up to 100 probes run concurrently without stream exhaustion.
        let prefer_buffered = overrides.prefer_buffered;
        let mut use_stream = !prefer_buffered;
        if prefer_buffered {
            progress.phase(&job.id, "waiting_response", json!({}));
            match host
                .call("host.model.execute", req_params.clone(), req_body.clone())
                .await
                .map_err(|e| e.into_plugin_fault())
            {
                Ok(r) => {
                    let result: ModelExecuteResult = serde_json::from_value(r.result)
                        .map_err(|_| fault("宿主模型执行结果格式无效"))?;
                    request_id = Some(result.request_id);
                    let batch = if r.payload.is_empty() && result.events == 0 {
                        ModelEventBatch::default()
                    } else {
                        ModelEventBatch::decode(&r.payload).map_err(|_| fault("流事件格式无效"))?
                    };
                    if batch.events.len() != result.events as usize {
                        return Err(fault("流事件数量不一致"));
                    }
                    for e in batch.events {
                        if let Some(w) = e.wire {
                            if w.protocol != "openai" {
                                return Err(fault("模型协议无效"));
                            }
                            if response.terminal.is_none() {
                                response.wire(w.payload)?;
                            }
                        }
                    }
                    progress.phase(
                        &job.id,
                        "receiving",
                        json!({"requestId":request_id,"receivedBytes":response.received_bytes,
                            "outputBytes":response.output_bytes(),"reasoningBytes":response.reasoning_bytes()}),
                    );
                }
                Err(err)
                    if err.code == ErrorCode::Capacity
                        && err.message.contains("requires streaming") =>
                {
                    use_stream = true;
                }
                Err(err) => return Err(err),
            }
        }
        if use_stream {
            let r = host
                .call("host.model.execute_stream", req_params, req_body)
                .await
                .map_err(|e| e.into_plugin_fault())?;
            let result: ModelStreamResult =
                serde_json::from_value(r.result).map_err(|_| fault("宿主模型流格式无效"))?;
            request_id = Some(result.request_id);
            progress.phase(&job.id, "waiting_response", json!({"requestId":request_id}));
            stream = Some(result.stream.clone());
            let mut last_update = tokio::time::Instant::now() - std::time::Duration::from_secs(1);
            loop {
                let r = host
                    .call(
                        "host.model.stream_read",
                        json!({"stream":result.stream,"maximum_bytes":262144}),
                        vec![],
                    )
                    .await
                    .map_err(|e| e.into_plugin_fault())?;
                let state: ModelStreamReadResult =
                    serde_json::from_value(r.result).map_err(|_| fault("流状态格式无效"))?;
                let batch = if r.payload.is_empty() && state.events == 0 {
                    ModelEventBatch::default()
                } else {
                    ModelEventBatch::decode(&r.payload).map_err(|_| fault("流事件格式无效"))?
                };
                if batch.events.len() != state.events as usize {
                    return Err(fault("流事件数量不一致"));
                }
                for e in batch.events {
                    if let Some(w) = e.wire {
                        if w.protocol != "openai" {
                            return Err(fault("模型协议无效"));
                        }
                        if response.terminal.is_none() {
                            response.wire(w.payload)?;
                        }
                    }
                }
                if last_update.elapsed() >= std::time::Duration::from_millis(250) || state.end {
                    progress.phase(
                        &job.id,
                        "receiving",
                        json!({"requestId":request_id,"receivedBytes":response.received_bytes,
                            "outputBytes":response.output_bytes(),"reasoningBytes":response.reasoning_bytes()}),
                    );
                    last_update = tokio::time::Instant::now();
                }
                if state.end {
                    stream = None;
                }
                // 终止事件不是宿主 EOF；继续读取让会话完成终结，避免成功请求被 close 成取消。
                if state.end {
                    break;
                }
            }
        }
        Ok::<(), PluginFault>(())
    };
    // Zero disables the plugin deadline. Huge durations that cannot fit the
    // monotonic clock also have no reachable deadline; never overflow Instant.
    let bounded = async {
        match deadline {
            Some(deadline) => tokio::time::timeout_at(deadline, request).await,
            None => Ok(request.await),
        }
    };
    let result = tokio::select! {
        biased;
        ()=progress.cancelled(&job.id)=>Ok(Err(fault("管理员取消检测"))),
        result=bounded=>result,
    };
    if let Some(s) = stream {
        let _ = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            host.call("host.model.stream_close", json!({"stream":s}), vec![]),
        )
        .await;
    }
    // EOF 收尾超时不能覆盖此前已经收到的确定终止原因。
    let timed_out = result.is_err() && response.terminal.is_none();
    let kind = if let Some(terminal) = response.terminal {
        terminal
    } else if timed_out && host_limited {
        "host_budget_timeout"
    } else if timed_out {
        "request_timeout"
    } else {
        response.terminal.unwrap_or("stream_ended")
    };
    let diagnostics = crate::domain::ProbeDiagnostics {
        audio: None,
        method: Some(method),
        top_p: response.top_p,
        kind: kind.into(),
        elapsed_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        received_bytes: response.received_bytes,
        output_bytes: Some(response.output_bytes()),
        reasoning_bytes: Some(response.reasoning_bytes()),
        partial: kind != "completed",
        budget_ms,
        target_budget_ms: Some(target_window.as_millis().min(u128::from(u64::MAX)) as u64),
        full_window: Some(
            budget_ms
                .is_none_or(|ms| u128::from(ms) >= target_window.as_millis().saturating_sub(500)),
        ),
        failure: None,
    };
    if method == DetectionMethod::Audio && !progress.is_cancelled(&job.id) {
        let signal = match &result {
            Ok(Err(e)) => response.audio.or_else(|| audio_fault(e)),
            Ok(Ok(())) if kind == "completed" => response.text().and_then(|text| {
                let reply = text.trim();
                if reply.eq_ignore_ascii_case("AUDIO") {
                    Some(AudioSignal::Accepted)
                } else if reply.eq_ignore_ascii_case("NONE") {
                    Some(AudioSignal::NotDetected)
                } else {
                    None
                }
            }),
            _ => None,
        };
        if let Some(signal) = signal {
            return Ok(ExecutionResult {
                request_id,
                text: None,
                diagnostics: crate::domain::ProbeDiagnostics {
                    audio: Some(signal),
                    kind: "audio".into(),
                    partial: false,
                    ..diagnostics
                },
            });
        }
    }
    if method == DetectionMethod::TopP
        && kind == "completed"
        && !matches!(&result, Ok(Err(_)))
        && !progress.is_cancelled(&job.id)
    {
        return Ok(ExecutionResult {
            request_id,
            text: None,
            diagnostics,
        });
    }
    if method == DetectionMethod::Probe
        && matches!(kind, "completed" | "output_limit")
        && !matches!(&result, Ok(Err(_)))
        && !progress.is_cancelled(&job.id)
        && let Some(text) = response.text()
    {
        return Ok(ExecutionResult {
            request_id,
            text: Some(text),
            diagnostics,
        });
    }
    // Only clean EOF, an output limit, or our own deadline can salvage text.
    // Protocol errors, explicit upstream failures and cancellation stay failures.
    if method == DetectionMethod::Fingerprint
        && (response.terminal.is_some() || timed_out || matches!(&result, Ok(Ok(()))))
        && !progress.is_cancelled(&job.id)
        && let Some(text) = response.text()
    {
        return Ok(ExecutionResult {
            request_id,
            text: Some(text),
            diagnostics,
        });
    }
    let (message, typed_permanent, failure) = match result {
        Ok(Err(e)) => {
            let permanent = matches!(
                e.code,
                ErrorCode::InvalidInput | ErrorCode::PermissionDenied
            ) || matches!(fault_status(&e), Some(400 | 401 | 403 | 404));
            let failure = probe_failure(&e);
            (e.message, permanent, failure)
        }
        Ok(Ok(())) => ("模型回答为空或缺少有效正文".into(), false, None),
        _ => ("模型请求超时".into(), false, None),
    };
    let lower = message.to_lowercase();
    let permanent = typed_permanent
        || [
            "401",
            "403",
            "auth",
            "credential",
            "permission",
            "unauthorized",
            "invalid",
            "unsupported",
            "无效",
            "不存在",
            "停用",
            "参数",
            "不支持",
        ]
        .iter()
        .any(|s| lower.contains(s));
    // Keep raw host faults, provider bodies and headers out of user-visible records.
    let kind = if timed_out && host_limited {
        "host_budget_timeout"
    } else if timed_out {
        "request_timeout"
    } else if permanent {
        "request_rejected"
    } else {
        "upstream_failure"
    };
    Err(Box::new(ExecutionError {
        request_id,
        message: if timed_out && host_limited {
            format!(
                "宿主调用预算超时（本次请求窗口约{:.1}秒，正文{:.1}KB，流数据{:.1}KB）",
                budget_ms.unwrap_or_default() as f64 / 1000.0,
                response.output_bytes() as f64 / 1024.0,
                response.received_bytes as f64 / 1024.0
            )
        } else if permanent {
            if lower.contains("token_revoked") || lower.contains("kind=unauthorized") {
                "上游账户认证失效，请在宿主刷新凭据或重新授权".into()
            } else {
                "账户认证、Key权限或模型参数被拒绝，请检查宿主日志".into()
            }
        } else if failure.as_ref().and_then(|f| f.code.as_deref()) == Some("server_is_overloaded") {
            "Our servers are currently overloaded. Please try again later.".into()
        } else if lower.contains("429") || lower.contains("rate_limit") {
            "上游限流".into()
        } else if lower.contains("超时") {
            "模型请求超时".into()
        } else if failure.as_ref().is_some_and(|f| f.classification.is_some()) {
            message
                .chars()
                .filter(|c| !c.is_control())
                .take(240)
                .collect()
        } else if message == "模型回答为空或缺少有效正文" {
            if method == DetectionMethod::Audio {
                "未收到明确的音频检测信号".into()
            } else {
                message
            }
        } else {
            "模型请求失败或未完整结束，请检查宿主请求记录".into()
        },
        permanent,
        diagnostics: crate::domain::ProbeDiagnostics {
            kind: kind.into(),
            partial: false,
            failure,
            ..diagnostics
        },
    }))
}
/// Accepts Responses JSON, WebSocket messages and complete SSE frames.
/// Terminal snapshots replace deltas so retransmitted text is not counted twice.
#[derive(Default)]
struct StreamResponse {
    audio: Option<AudioSignal>,
    top_p: Option<f64>,
    received_bytes: usize,
    pending: Vec<u8>,
    delta: String,
    output: Option<String>,
    reasoning_delta: String,
    reasoning_output: Option<String>,
    reasoning_delta_bytes: usize,
    reasoning_snapshot_bytes: usize,
    upstream_model: Option<String>,
    usage: Option<PromptTestUsage>,
    raw_error: Option<String>,
    terminal: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptTestUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_tokens: u64,
    pub reasoning_tokens: u64,
}

#[derive(Clone, Debug)]
pub struct PromptTestParams<'a> {
    pub account_id: &'a str,
    pub key_id: &'a str,
    pub model: &'a str,
    pub prompt: &'a str,
    pub system_prompt: &'a str,
    pub reasoning_effort: &'a str,
    pub max_output_tokens: u32,
    pub timeout: std::time::Duration,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptTestResult {
    pub account_id: String,
    pub ok: bool,
    pub status: Option<u16>,
    pub elapsed_ms: u64,
    pub request_id: Option<String>,
    pub upstream_model: Option<String>,
    pub text: String,
    pub reasoning: Option<String>,
    pub partial: bool,
    pub usage: Option<PromptTestUsage>,
    pub error: Option<String>,
    pub raw_error: Option<String>,
}

fn extract_response_usage(response: &Value) -> Option<PromptTestUsage> {
    let u = response.get("usage").filter(|v| v.is_object())?;
    let input_tokens = u["input_tokens"].as_u64().unwrap_or(0);
    let output_tokens = u["output_tokens"].as_u64().unwrap_or(0);
    let cached_tokens = u
        .pointer("/input_tokens_details/cached_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let reasoning_tokens = u
        .pointer("/output_tokens_details/reasoning_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if input_tokens == 0 && output_tokens == 0 && cached_tokens == 0 && reasoning_tokens == 0 {
        return None;
    }
    Some(PromptTestUsage {
        input_tokens,
        output_tokens,
        cached_tokens,
        reasoning_tokens,
    })
}

fn extract_fault_raw_error(err: &PluginFault) -> (Option<u16>, Option<String>) {
    let mut status = err.response.as_ref().map(|r| r.status);
    let mut raw = err
        .response
        .as_ref()
        .and_then(|r| std::str::from_utf8(&r.body).ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(details) = &err.details {
        if status.is_none() {
            status = details
                .pointer("/provider/status")
                .or_else(|| details.pointer("/provider/upstream_status_code"))
                .or_else(|| details.get("status"))
                .and_then(Value::as_u64)
                .and_then(|n| u16::try_from(n).ok());
        }
        if raw.is_none() {
            raw = details
                .pointer("/provider/raw_upstream_error")
                .and_then(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .or_else(|| (!v.is_null()).then(|| v.to_string()))
                })
                .filter(|s| !s.trim().is_empty())
                .or_else(|| Some(serde_json::to_string_pretty(details).unwrap_or_default()))
                .filter(|s| !s.trim().is_empty());
        }
    }
    if status.is_none() {
        status = message_codes(&err.message).into_iter().next();
    }
    (status, raw)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FastPricingStatus {
    pub total_fast_models: usize,
    pub fast_1x_models: usize,
    pub total_ultrafast_models: usize,
    pub ultrafast_1x_models: usize,
    pub fast_overridden_models: usize,
    pub sample_models: Vec<String>,
}

fn pricing_band<'a>(catalog: &'a Value, model: &str, band: &str) -> Option<&'a Value> {
    for layer in ["overrides", "synced", "defaults"] {
        if let Some(v) = catalog
            .get(layer)
            .and_then(|m| m.get("openai"))
            .and_then(|m| m.get(model))
            .and_then(|m| m.get("bands"))
            .and_then(|b| b.get(band))
            .filter(|v| v.is_object())
        {
            return Some(v);
        }
    }
    None
}

fn openai_pricing_models(catalog: &Value) -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    for layer in ["defaults", "synced", "overrides"] {
        if let Some(map) = catalog
            .get(layer)
            .and_then(|m| m.get("openai"))
            .and_then(Value::as_object)
        {
            for k in map.keys() {
                names.insert(k.clone());
            }
        }
    }
    names.into_iter().collect()
}

pub fn analyze_openai_fast_pricing(catalog: &Value) -> FastPricingStatus {
    let mut status = FastPricingStatus::default();
    let overrides = catalog
        .get("overrides")
        .and_then(|m| m.get("openai"))
        .and_then(Value::as_object);
    for model in openai_pricing_models(catalog) {
        let Some(std_band) = pricing_band(catalog, &model, "standard") else {
            continue;
        };
        let long_std = pricing_band(catalog, &model, "long_standard");
        let fast = pricing_band(catalog, &model, "fast");
        let long_fast = pricing_band(catalog, &model, "long_fast");
        if fast.is_some() || long_fast.is_some() {
            status.total_fast_models += 1;
            let fast_ok = fast.is_none_or(|f| f == std_band);
            let long_ok = long_fast.is_none_or(|lf| long_std.is_none_or(|ls| lf == ls));
            if fast_ok && long_ok {
                status.fast_1x_models += 1;
            }
            if status.sample_models.len() < 8 {
                status.sample_models.push(model.clone());
            }
            if let Some(ov_bands) = overrides
                .and_then(|m| m.get(&model))
                .and_then(|m| m.get("bands"))
                .and_then(Value::as_object)
                && (ov_bands.contains_key("fast")
                    || ov_bands.contains_key("long_fast")
                    || ov_bands.contains_key("ultrafast")
                    || ov_bands.contains_key("long_ultrafast"))
            {
                status.fast_overridden_models += 1;
            }
        }
        let ultra = pricing_band(catalog, &model, "ultrafast");
        let long_ultra = pricing_band(catalog, &model, "long_ultrafast");
        if ultra.is_some() || long_ultra.is_some() {
            status.total_ultrafast_models += 1;
            let u_ok = ultra.is_none_or(|u| u == std_band);
            let lu_ok = long_ultra.is_none_or(|lu| long_std.is_none_or(|ls| lu == ls));
            if u_ok && lu_ok {
                status.ultrafast_1x_models += 1;
            }
        }
    }
    status
}

pub fn plan_openai_fast_pricing_1x(
    catalog: &Value,
    include_ultrafast: bool,
) -> Vec<(Vec<String>, Value)> {
    let supported: std::collections::HashSet<&str> = catalog
        .get("supportedBands")
        .and_then(|m| m.get("openai"))
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_else(|| {
            [
                "standard",
                "fast",
                "ultrafast",
                "long_standard",
                "long_fast",
                "long_ultrafast",
            ]
            .into_iter()
            .collect()
        });
    let defaults = catalog
        .get("defaults")
        .and_then(|m| m.get("openai"))
        .and_then(Value::as_object);
    let overrides = catalog
        .get("overrides")
        .and_then(|m| m.get("openai"))
        .and_then(Value::as_object);

    let mut grouped: std::collections::BTreeMap<String, (Vec<String>, Value)> =
        std::collections::BTreeMap::new();
    for model in openai_pricing_models(catalog) {
        let Some(std_band) = pricing_band(catalog, &model, "standard") else {
            continue;
        };
        let long_std = pricing_band(catalog, &model, "long_standard");
        let has_fast = pricing_band(catalog, &model, "fast").is_some();
        let has_long_fast = pricing_band(catalog, &model, "long_fast").is_some();
        let has_ultra = include_ultrafast && pricing_band(catalog, &model, "ultrafast").is_some();
        let has_long_ultra =
            include_ultrafast && pricing_band(catalog, &model, "long_ultrafast").is_some();
        if !(has_fast || has_long_fast || has_ultra || has_long_ultra) {
            continue;
        }
        let existing_ov = overrides.and_then(|m| m.get(&model));
        let multiplier_bps = existing_ov
            .and_then(|o| o.get("multiplierBps"))
            .and_then(Value::as_u64)
            .unwrap_or(10_000);
        let mut bands = existing_ov
            .and_then(|o| o.get("bands"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if !defaults.is_some_and(|d| d.contains_key(&model)) && !bands.contains_key("standard") {
            bands.insert("standard".into(), std_band.clone());
        }
        let mut touched = false;
        if has_fast && supported.contains("fast") {
            bands.insert("fast".into(), std_band.clone());
            touched = true;
        }
        if has_long_fast
            && supported.contains("long_fast")
            && let Some(ls) = long_std
        {
            bands.insert("long_fast".into(), ls.clone());
            touched = true;
        }
        if has_ultra && supported.contains("ultrafast") {
            bands.insert("ultrafast".into(), std_band.clone());
            touched = true;
        }
        if has_long_ultra
            && supported.contains("long_ultrafast")
            && let Some(ls) = long_std
        {
            bands.insert("long_ultrafast".into(), ls.clone());
            touched = true;
        }
        if !touched {
            continue;
        }
        let next = json!({
            "multiplierBps": multiplier_bps,
            "bands": Value::Object(bands),
        });
        if existing_ov == Some(&next) {
            continue;
        }
        let key = serde_json::to_string(&next).unwrap_or_default();
        grouped
            .entry(key)
            .or_insert_with(|| (Vec::new(), next))
            .0
            .push(model);
    }
    grouped.into_values().collect()
}

pub fn plan_openai_fast_pricing_restore(
    catalog: &Value,
    include_ultrafast: bool,
) -> (Vec<String>, Vec<(Vec<String>, Value)>) {
    let defaults = catalog
        .get("defaults")
        .and_then(|m| m.get("openai"))
        .and_then(Value::as_object);
    let Some(overrides) = catalog
        .get("overrides")
        .and_then(|m| m.get("openai"))
        .and_then(Value::as_object)
    else {
        return (Vec::new(), Vec::new());
    };
    let mut to_reset = Vec::new();
    let mut grouped: std::collections::BTreeMap<String, (Vec<String>, Value)> =
        std::collections::BTreeMap::new();
    for (model, ov) in overrides {
        let Some(orig_bands) = ov.get("bands").and_then(Value::as_object) else {
            continue;
        };
        let mut bands = orig_bands.clone();
        let mut removed = bands.remove("fast").is_some() | bands.remove("long_fast").is_some();
        if include_ultrafast {
            removed |=
                bands.remove("ultrafast").is_some() | bands.remove("long_ultrafast").is_some();
        }
        if !removed {
            continue;
        }
        let multiplier_bps = ov
            .get("multiplierBps")
            .and_then(Value::as_u64)
            .unwrap_or(10_000);
        if bands.is_empty()
            && multiplier_bps == 10_000
            && defaults.is_some_and(|d| d.contains_key(model))
        {
            to_reset.push(model.clone());
        } else {
            let next = json!({
                "multiplierBps": multiplier_bps,
                "bands": Value::Object(bands),
            });
            let key = serde_json::to_string(&next).unwrap_or_default();
            grouped
                .entry(key)
                .or_insert_with(|| (Vec::new(), next))
                .0
                .push(model.clone());
        }
    }
    (to_reset, grouped.into_values().collect())
}

pub async fn get_pricing_catalog(host: &HostClient) -> Result<Value, PluginFault> {
    admin(host, "GET", "/api/admin/settings/pricing", None).await
}

pub async fn update_pricing_models(
    host: &HostClient,
    provider: &str,
    models: &[String],
    change: Value,
) -> Result<(), PluginFault> {
    if models.is_empty() {
        return Ok(());
    }
    admin(
        host,
        "POST",
        "/api/admin/settings/pricing/update",
        Some(json!({
            "provider": provider,
            "models": models,
            "change": change,
        })),
    )
    .await?;
    Ok(())
}

/// 面向指定账户即时发送自定义提示词并当场返回正文、思考过程与原始报错；
/// 不入检测队列、不写健康时间线、不触发移组或改名。
pub async fn prompt_test_one(host: &HostClient, params: &PromptTestParams<'_>) -> PromptTestResult {
    let started = tokio::time::Instant::now();
    let mut body = json!({
        "model": params.model,
        "input": [{"role": "user", "content": [{"type": "input_text", "text": params.prompt}]}],
        "stream": true,
        "store": false,
        "max_output_tokens": params.max_output_tokens,
    });
    if !params.system_prompt.trim().is_empty() {
        body["instructions"] = json!(params.system_prompt.trim());
    }
    if !params.reasoning_effort.trim().is_empty() {
        body["reasoning"] = json!({"effort": params.reasoning_effort.trim()});
    }
    let req_params = serde_json::to_value(model_execute_request(
        params.account_id,
        params.key_id,
        params.model,
    ))
    .unwrap();
    let req_body = serde_json::to_vec(&body).unwrap();
    let mut response = StreamResponse::default();
    let mut request_id: Option<String> = None;
    let mut open_stream: Option<String> = None;

    let run = async {
        let mut use_stream = false;
        match host
            .call("host.model.execute", req_params.clone(), req_body.clone())
            .await
            .map_err(|e| e.into_plugin_fault())
        {
            Ok(r) => {
                let result: ModelExecuteResult = serde_json::from_value(r.result)
                    .map_err(|_| fault("宿主模型执行结果格式无效"))?;
                request_id = Some(result.request_id);
                let batch = if r.payload.is_empty() && result.events == 0 {
                    ModelEventBatch::default()
                } else {
                    ModelEventBatch::decode(&r.payload).map_err(|_| fault("流事件格式无效"))?
                };
                if batch.events.len() != result.events as usize {
                    return Err(fault("流事件数量不一致"));
                }
                for e in batch.events {
                    if let Some(w) = e.wire {
                        if w.protocol != "openai" {
                            return Err(fault("模型协议无效"));
                        }
                        if response.terminal.is_none() {
                            response.wire(w.payload)?;
                        }
                    }
                }
            }
            Err(err)
                if err.code == ErrorCode::Capacity
                    && err.message.contains("requires streaming") =>
            {
                use_stream = true;
            }
            Err(err) => return Err(err),
        }
        if use_stream {
            let r = host
                .call("host.model.execute_stream", req_params, req_body)
                .await
                .map_err(|e| e.into_plugin_fault())?;
            let result: ModelStreamResult =
                serde_json::from_value(r.result).map_err(|_| fault("宿主模型流格式无效"))?;
            request_id = Some(result.request_id);
            open_stream = Some(result.stream.clone());
            loop {
                let r = host
                    .call(
                        "host.model.stream_read",
                        json!({"stream": result.stream, "maximum_bytes": 262144}),
                        vec![],
                    )
                    .await
                    .map_err(|e| e.into_plugin_fault())?;
                let state: ModelStreamReadResult =
                    serde_json::from_value(r.result).map_err(|_| fault("流状态格式无效"))?;
                let batch = if r.payload.is_empty() && state.events == 0 {
                    ModelEventBatch::default()
                } else {
                    ModelEventBatch::decode(&r.payload).map_err(|_| fault("流事件格式无效"))?
                };
                if batch.events.len() != state.events as usize {
                    return Err(fault("流事件数量不一致"));
                }
                for e in batch.events {
                    if let Some(w) = e.wire {
                        if w.protocol != "openai" {
                            return Err(fault("模型协议无效"));
                        }
                        if response.terminal.is_none() {
                            response.wire(w.payload)?;
                        }
                    }
                }
                if state.end {
                    open_stream = None;
                    break;
                }
            }
        }
        Ok::<(), PluginFault>(())
    };

    let outcome = tokio::time::timeout(params.timeout, run).await;
    if let Some(s) = open_stream {
        let _ = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            host.call("host.model.stream_close", json!({"stream": s}), vec![]),
        )
        .await;
    }

    let elapsed_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
    let text = response.raw_text();
    let reasoning = response.raw_reasoning();
    let upstream_model = response.upstream_model.clone();
    let usage = response.usage.clone();

    match outcome {
        Ok(Ok(())) => {
            let partial = response.terminal != Some("completed");
            let error = if response.terminal == Some("output_limit") {
                Some("输出达到最大 Token 上限（max_output_tokens），内容已截断".into())
            } else if response.terminal.is_none() && text.is_empty() {
                Some("上游流已结束但未返回任何文本内容".into())
            } else {
                None
            };
            PromptTestResult {
                account_id: params.account_id.to_owned(),
                ok: response.terminal == Some("completed")
                    || response.terminal == Some("output_limit")
                    || !text.is_empty(),
                status: Some(200),
                elapsed_ms,
                request_id,
                upstream_model,
                text,
                reasoning,
                partial,
                usage,
                error,
                raw_error: response.raw_error,
            }
        }
        Ok(Err(err)) => {
            let (status, fault_raw) = extract_fault_raw_error(&err);
            PromptTestResult {
                account_id: params.account_id.to_owned(),
                ok: false,
                status,
                elapsed_ms,
                request_id,
                upstream_model,
                text,
                reasoning,
                partial: !response.raw_text().is_empty(),
                usage,
                error: Some(err.message),
                raw_error: response.raw_error.or(fault_raw),
            }
        }
        Err(_) => PromptTestResult {
            account_id: params.account_id.to_owned(),
            ok: false,
            status: Some(504),
            elapsed_ms,
            request_id,
            upstream_model,
            text,
            reasoning,
            partial: !response.raw_text().is_empty(),
            usage,
            error: Some(format!(
                "请求超时（{}s），已返回超时前收到的内容",
                params.timeout.as_secs()
            )),
            raw_error: response.raw_error,
        },
    }
}

impl StreamResponse {
    fn wire(&mut self, payload: WirePayload) -> Result<(), PluginFault> {
        match payload {
            WirePayload::Json { data, .. } => {
                self.add_bytes(data.to_string().len() + 8)?;
                self.event(data)
            }
            WirePayload::WebSocket { data, message, .. } => {
                self.add_bytes(message.len())?;
                // RPC v5 preserves native WebSocket messages. The host may also
                // provide a parsed view; decode the complete message otherwise.
                let data = match data {
                    Some(data) => data,
                    None => serde_json::from_slice(&message)
                        .map_err(|_| fault("模型WebSocket JSON无效"))?,
                };
                self.event(data)
            }
            WirePayload::RawSse { frame } => self.sse(&frame),
            _ => Err(fault("模型未返回Responses事件")),
        }
    }

    fn add_bytes(&mut self, bytes: usize) -> Result<(), PluginFault> {
        self.received_bytes += bytes;
        if self.received_bytes > 1024 * 1024 {
            return Err(fault("回答超过1MiB"));
        }
        Ok(())
    }

    fn sse(&mut self, bytes: &[u8]) -> Result<(), PluginFault> {
        self.add_bytes(bytes.len())?;
        self.pending.extend_from_slice(bytes);
        // Scan line endings as bytes: UTF-8 and CRLF may cross read boundaries.
        while let Some(end) = self
            .pending
            .windows(2)
            .position(|w| w == b"\n\n")
            .map(|i| (i, 2))
            .into_iter()
            .chain(
                self.pending
                    .windows(4)
                    .position(|w| w == b"\r\n\r\n")
                    .map(|i| (i, 4)),
            )
            .min_by_key(|(i, _)| *i)
        {
            let frame = self.pending.drain(..end.0 + end.1).collect::<Vec<_>>();
            let frame = std::str::from_utf8(&frame).map_err(|_| fault("流编码无效"))?;
            let data = frame
                .lines()
                .filter_map(|l| l.strip_prefix("data:").map(str::trim_start))
                .collect::<Vec<_>>()
                .join("\n");
            if !data.is_empty() && data != "[DONE]" {
                let value = serde_json::from_str(&data).map_err(|_| fault("模型流JSON无效"))?;
                self.event(value)?;
            }
        }
        Ok(())
    }

    fn event(&mut self, value: Value) -> Result<(), PluginFault> {
        match value["type"].as_str().unwrap_or("") {
            "response.created" => {
                self.top_p = value.pointer("/response/top_p").and_then(Value::as_f64);
                if let Some(m) = value.pointer("/response/model").and_then(Value::as_str)
                    && !m.trim().is_empty()
                {
                    self.upstream_model = Some(m.trim().to_owned());
                }
            }
            "response.output_text.delta" => {
                self.delta.push_str(value["delta"].as_str().unwrap_or(""));
            }
            "response.reasoning_text.delta" | "response.reasoning_summary_text.delta" => {
                let d = value["delta"].as_str().unwrap_or("");
                self.reasoning_delta_bytes += d.len();
                if self.reasoning_delta.len() < 64 * 1024 {
                    self.reasoning_delta.push_str(d);
                }
            }
            "response.completed" | "response.incomplete" => {
                self.snapshot(&value["response"]);
                if let Some(m) = value.pointer("/response/model").and_then(Value::as_str)
                    && !m.trim().is_empty()
                {
                    self.upstream_model = Some(m.trim().to_owned());
                }
                if let Some(u) = extract_response_usage(&value["response"]) {
                    self.usage = Some(u);
                }
                if value["type"] == "response.completed" {
                    if value["response"]["status"]
                        .as_str()
                        .is_some_and(|s| s != "completed")
                        || !value["response"]["error"].is_null()
                    {
                        self.raw_error = serde_json::to_string_pretty(&value["response"]).ok();
                        return Err(fault("模型未完整结束 upstream_error"));
                    }
                    self.top_p = value
                        .pointer("/response/top_p")
                        .and_then(Value::as_f64)
                        .or(self.top_p);
                    self.terminal = Some("completed");
                } else if value["response"]["incomplete_details"]["reason"] == "max_output_tokens" {
                    self.terminal = Some("output_limit");
                } else {
                    self.raw_error = serde_json::to_string_pretty(&value["response"]).ok();
                    return Err(fault("模型未完整结束 upstream_error"));
                }
            }
            "response.failed" | "error" => {
                self.raw_error = serde_json::to_string_pretty(&value).ok();
                let error = value
                    .get("error")
                    .filter(|e| e.is_object())
                    .or_else(|| value.pointer("/response/error"))
                    .unwrap_or(&value);
                let code = failure_token(&error["code"]);
                self.audio = audio_error(
                    code.as_deref(),
                    error["message"].as_str().unwrap_or_default(),
                );
                let retry_header = |name: &str| {
                    [&error["headers"][name], &value["headers"][name]]
                        .into_iter()
                        .find_map(|v| v.as_u64().or_else(|| v.as_str()?.parse::<u64>().ok()))
                };
                let retry_after_ms = retry_header("retry-after-ms")
                    .or_else(|| retry_header("retry-after")?.checked_mul(1000));
                let mut failure = fault(format!(
                    "模型返回错误 {}",
                    code.as_deref().unwrap_or("upstream_error")
                ));
                failure.details = Some(json!({
                    "kind": if code.as_deref() == Some("server_is_overloaded") { "upstream_unavailable" } else { "upstream_failure" },
                    "code": code,
                    "retry_after_ms": retry_after_ms,
                }));
                return Err(failure);
            }
            _ => {}
        }
        Ok(())
    }

    fn snapshot(&mut self, response: &Value) {
        let mut output = Vec::new();
        let mut reasoning = 0;
        let mut reasoning_parts = Vec::new();
        if let Some(items) = response["output"].as_array() {
            for item in items {
                if item["type"] == "reasoning" {
                    for key in ["content", "summary"] {
                        if let Some(parts) = item[key].as_array() {
                            for p in parts {
                                if let Some(t) = p["text"].as_str() {
                                    reasoning += t.len();
                                    if !t.trim().is_empty() {
                                        reasoning_parts.push(t);
                                    }
                                }
                            }
                        }
                    }
                } else if let Some(parts) = item["content"].as_array() {
                    output.extend(
                        parts
                            .iter()
                            .filter(|p| p["type"] == "output_text")
                            .filter_map(|p| p["text"].as_str()),
                    );
                }
            }
        }
        if !output.is_empty() {
            self.output = Some(output.join("\n"));
        }
        if !reasoning_parts.is_empty() {
            self.reasoning_output = Some(reasoning_parts.join("\n"));
        }
        self.reasoning_snapshot_bytes = reasoning;
    }

    fn raw_text(&self) -> String {
        self.output.as_ref().unwrap_or(&self.delta).clone()
    }

    fn raw_reasoning(&self) -> Option<String> {
        let s = self
            .reasoning_output
            .as_deref()
            .unwrap_or(self.reasoning_delta.as_str())
            .trim();
        (!s.is_empty()).then(|| s.to_owned())
    }

    fn output_bytes(&self) -> usize {
        self.output.as_ref().unwrap_or(&self.delta).len()
    }

    fn reasoning_bytes(&self) -> usize {
        self.reasoning_delta_bytes
            .max(self.reasoning_snapshot_bytes)
    }

    fn text(&self) -> Option<String> {
        let text = self.output.as_ref().unwrap_or(&self.delta);
        let text = if self.terminal == Some("completed") {
            text.as_str()
        } else {
            // The last integer may be split across tokens (e.g. 35 -> 355).
            // Drop an unterminated numeric suffix before sample validation.
            text.trim_end_matches(char::is_numeric)
        };
        (!text.trim().is_empty()).then(|| text.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_pricing_1x_plan_and_restore_preserve_custom_bands_and_multiplier() {
        let catalog = json!({
            "supportedBands": {
                "openai": ["standard", "fast", "ultrafast", "long_standard", "long_fast", "long_ultrafast"]
            },
            "defaults": {
                "openai": {
                    "gpt-6.3-astra": {
                        "multiplierBps": 10000,
                        "bands": {
                            "standard": {"input": "2.5", "output": "15", "cacheRead": "0.25", "cacheWrite": "0"},
                            "fast": {"input": "5", "output": "30", "cacheRead": "0.5", "cacheWrite": "0"},
                            "long_standard": {"input": "5", "output": "22.5", "cacheRead": "0.5", "cacheWrite": "0"},
                            "long_fast": {"input": "10", "output": "45", "cacheRead": "1", "cacheWrite": "0"}
                        }
                    },
                    "gpt-5.6-sol": {
                        "multiplierBps": 10000,
                        "bands": {
                            "standard": {"input": "1.25", "output": "10", "cacheRead": "0.125", "cacheWrite": "0"},
                            "fast": {"input": "2.5", "output": "20", "cacheRead": "0.25", "cacheWrite": "0"}
                        }
                    }
                }
            },
            "synced": {},
            "overrides": {
                "openai": {
                    "gpt-5.6-sol": {
                        "multiplierBps": 12000,
                        "bands": {
                            "standard": {"input": "1.5", "output": "12", "cacheRead": "0.15", "cacheWrite": "0"}
                        }
                    }
                }
            }
        });
        let st = analyze_openai_fast_pricing(&catalog);
        assert_eq!(st.total_fast_models, 2);
        assert_eq!(st.fast_1x_models, 0);

        let updates = plan_openai_fast_pricing_1x(&catalog, false);
        assert_eq!(updates.len(), 2);
        let astra = updates
            .iter()
            .find(|(ms, _)| ms.contains(&"gpt-6.3-astra".to_owned()))
            .unwrap();
        assert_eq!(astra.1["bands"]["fast"]["input"], "2.5");
        assert_eq!(astra.1["bands"]["long_fast"]["input"], "5");
        let sol = updates
            .iter()
            .find(|(ms, _)| ms.contains(&"gpt-5.6-sol".to_owned()))
            .unwrap();
        assert_eq!(sol.1["multiplierBps"], 12000);
        assert_eq!(sol.1["bands"]["standard"]["input"], "1.5");
        assert_eq!(sol.1["bands"]["fast"]["input"], "1.5");

        let mut after = catalog.clone();
        after["overrides"]["openai"]["gpt-6.3-astra"] = astra.1.clone();
        after["overrides"]["openai"]["gpt-5.6-sol"] = sol.1.clone();
        let st2 = analyze_openai_fast_pricing(&after);
        assert_eq!(st2.fast_1x_models, 2);
        assert_eq!(st2.fast_overridden_models, 2);

        let (to_reset, to_replace) = plan_openai_fast_pricing_restore(&after, false);
        assert_eq!(to_reset, vec!["gpt-6.3-astra"]);
        assert_eq!(to_replace.len(), 1);
        assert_eq!(to_replace[0].0, vec!["gpt-5.6-sol"]);
        assert_eq!(to_replace[0].1["multiplierBps"], 12000);
        assert!(to_replace[0].1["bands"].get("fast").is_none());
        assert_eq!(to_replace[0].1["bands"]["standard"]["input"], "1.5");
    }

    #[test]
    fn stream_response_preserves_raw_text_reasoning_usage_and_model_for_prompt_test() {
        let mut sr = StreamResponse::default();
        sr.event(json!({
            "type": "response.created",
            "response": { "model": "gpt-6.3-astra" }
        }))
        .unwrap();
        sr.event(json!({
            "type": "response.reasoning_summary_text.delta",
            "delta": "先想一下"
        }))
        .unwrap();
        sr.event(json!({
            "type": "response.output_text.delta",
            "delta": "答案是 42"
        }))
        .unwrap();
        sr.event(json!({
            "type": "response.incomplete",
            "response": {
                "status": "incomplete",
                "model": "gpt-6.3-astra",
                "incomplete_details": { "reason": "max_output_tokens" },
                "output": [
                    { "type": "reasoning", "summary": [{ "text": "先想一下" }] },
                    { "type": "message", "content": [{ "type": "output_text", "text": "答案是 42" }] }
                ],
                "usage": {
                    "input_tokens": 12,
                    "output_tokens": 34,
                    "input_tokens_details": { "cached_tokens": 5 },
                    "output_tokens_details": { "reasoning_tokens": 9 }
                }
            }
        }))
        .unwrap();
        assert_eq!(sr.raw_text(), "答案是 42");
        assert_eq!(sr.raw_reasoning().as_deref(), Some("先想一下"));
        assert_eq!(sr.upstream_model.as_deref(), Some("gpt-6.3-astra"));
        assert_eq!(
            sr.usage,
            Some(PromptTestUsage {
                input_tokens: 12,
                output_tokens: 34,
                cached_tokens: 5,
                reasoning_tokens: 9,
            })
        );
    }

    #[test]
    fn status_is_read_from_upstream_failure_message() {
        let text = "OpenAI upstream failure: kind=upstream_capacity_unavailable, status=503";
        assert_eq!(message_codes(text), vec![503]);
        assert_eq!(message_codes("statusCode: 429; status=429"), vec![429]);
        assert_eq!(message_codes("status=none"), Vec::<u16>::new());
        assert_eq!(message_codes("status=5030 status=99"), Vec::<u16>::new());
        assert_eq!(message_codes("request 503 failed"), Vec::<u16>::new());
    }

    #[test]
    fn cpr_error_log_entry_matches_status_and_account() {
        // Shape of /api/admin/operations/errors items in CPR 3.39.1.
        let item = json!({
            "id": "req-1", "requestId": "req-1", "kind": "model_request",
            "accountId": "acct-7", "accountName": "worker", "accountEmail": "w@example.com",
            "clientStatusCode": 502, "upstreamStatusCode": 503,
            "providerErrorCode": "server_is_overloaded",
            "requestKind": null, "subagentKind": null,
            "message": "OpenAI upstream failure: kind=upstream_capacity_unavailable, status=503",
            "metadata": {"source": "model_request"}
        });
        let log = parse_request_log(&item).unwrap();
        assert_eq!(log.key, "model_request:req-1");
        assert_eq!(log.account_id.as_deref(), Some("acct-7"));
        assert_eq!(
            log.codes,
            vec![
                TriggerCode::Upstream("server_is_overloaded".into()),
                TriggerCode::Http(503),
                TriggerCode::Http(502)
            ]
        );
        assert_eq!(log.plugin_instance, None);
        // Intermediate failures are ops events: status only in the message.
        let event = json!({
            "id": "evt-9", "requestId": "req-2", "accountId": "acct-8",
            "upstreamStatusCode": null, "providerErrorCode": "server_is_overloaded",
            "message": "OpenAI upstream failure: kind=upstream_capacity_unavailable, status=503",
            "metadata": {"source": "ops_event"}
        });
        let log = parse_request_log(&event).unwrap();
        assert_eq!(log.key, "ops_event:evt-9");
        assert_eq!(log.request_id.as_deref(), Some("req-2"));
        assert_eq!(
            log.codes,
            vec![
                TriggerCode::Upstream("server_is_overloaded".into()),
                TriggerCode::Http(503)
            ]
        );
    }

    #[test]
    fn plugin_requests_and_legacy_usage_fields_are_recognized() {
        let own = json!({"id":"r","accountId":"a","upstreamStatusCode":503,
            "requestKind":"plugin_bound_model","subagentKind":"instance-1"});
        assert_eq!(
            parse_request_log(&own).unwrap().plugin_instance.as_deref(),
            Some("instance-1")
        );
        let legacy = json!({"request_id":"r","account":{"id":"a","name":"n"},"errorCode":"503"});
        let log = parse_request_log(&legacy).unwrap();
        assert_eq!(
            (log.account_id.as_deref(), log.codes),
            (Some("a"), vec![TriggerCode::Http(503)])
        );
        // A provider error code string is not an HTTP status.
        let text = json!({"id":"r","errorCode":"server_is_overloaded"});
        assert_eq!(
            parse_request_log(&text).unwrap().codes,
            vec![TriggerCode::Upstream("server_is_overloaded".into())]
        );
        assert!(parse_request_log(&json!({"accountId":"a"})).is_none());
    }

    #[test]
    fn audio_fault_requires_specific_evidence() {
        let mut error = fault("Invalid upstream request.");
        error.http_status = Some(400);
        error.details = Some(json!({"provider":{"code":"invalid_value"}}));
        assert_eq!(audio_fault(&error), None);
        let bytes = br#"{"error":{"code":"invalid_value","message":"Audio input is not supported by this model."}}"#;
        error.http_status = None;
        error.response = Some(Box::new(gateway_plugin_sdk::FaultResponse {
            status: 400,
            content_type: None,
            headers: vec![],
            body: bytes.to_vec(),
        }));
        assert_eq!(audio_fault(&error), Some(AudioSignal::Unsupported));
        error.response.as_mut().unwrap().status = 403;
        assert_eq!(audio_fault(&error), None);
        error.response = None;
        error.details = Some(json!({"provider":{"code":"audio_too_short"}}));
        assert_eq!(audio_fault(&error), Some(AudioSignal::TooShort));
    }

    #[test]
    fn audio_errors_survive_fragmented_sse_without_exposing_content() {
        let mut response = StreamResponse::default();
        response
            .sse(br#"data: {"type":"error","error":{"code":"invalid_value","message":"Audio "#)
            .unwrap();
        let error = response
            .sse(b"input is not supported by this model.\"}}\n\n")
            .unwrap_err();
        assert_eq!(response.audio, Some(AudioSignal::Unsupported));
        assert!(!error.message.contains("Audio input"));
    }

    #[test]
    fn model_request_pins_account_for_proxy_routing() {
        let request = model_execute_request("account-with-proxy", "", "gpt-6.1-sol");
        let value = serde_json::to_value(request).unwrap();
        assert_eq!(value["account_id"], "account-with-proxy");
        assert_eq!(value["provider"], "openai");
    }

    #[test]
    fn websocket_metadata_and_output_use_native_message_bytes() {
        let mut response = StreamResponse::default();
        let mut bytes = 0;
        for data in [
            json!({"type":"codex.response.metadata","headers":{"x-models-etag":"test"}}),
            json!({"type":"response.output_text.delta","delta":"12,35"}),
            json!({"type":"response.completed","response":{"output":[
                {"content":[{"type":"output_text","text":"12,35"}]}
            ]}}),
        ] {
            let message = serde_json::to_vec_pretty(&data).unwrap();
            bytes += message.len();
            response
                .wire(WirePayload::WebSocket {
                    event: None,
                    data: Some(data),
                    message,
                })
                .unwrap();
        }
        assert_eq!(response.text().as_deref(), Some("12,35"));
        assert_eq!(response.terminal, Some("completed"));
        assert_eq!(response.received_bytes, bytes);
        assert_eq!(response.output_bytes(), 5);
    }

    #[test]
    fn websocket_without_parsed_view_decodes_complete_message() {
        let mut response = StreamResponse::default();
        response
            .wire(WirePayload::WebSocket {
                event: None,
                data: None,
                message: br#"{"type":"response.output_text.delta","delta":"12,35,"}"#.to_vec(),
            })
            .unwrap();
        assert_eq!(response.text().as_deref(), Some("12,35,"));
    }

    #[test]
    fn websocket_rejects_malformed_failed_and_oversized_messages() {
        for message in [
            b"not json".to_vec(),
            br#"{"type":"response.failed"}"#.to_vec(),
            vec![b' '; 1024 * 1024 + 1],
        ] {
            assert!(
                StreamResponse::default()
                    .wire(WirePayload::WebSocket {
                        event: None,
                        data: None,
                        message,
                    })
                    .is_err()
            );
        }
    }

    #[test]
    fn fragmented_sse_counts_utf8_and_ignores_unfinished_frames() {
        let s = "data: {\"type\":\"response.reasoning_text.delta\",\"delta\":\"推理\"}\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"12,35\"}\r\n\r\ndata: {\"type\":";
        let mut response = StreamResponse::default();
        for byte in s.as_bytes() {
            response.sse(&[*byte]).unwrap();
        }
        assert_eq!(response.text().unwrap(), "12,");
        assert_eq!(response.output_bytes(), 5);
        assert_eq!(response.reasoning_bytes(), 6);
        assert_eq!(response.received_bytes, s.len());
    }

    #[test]
    fn completed_snapshot_does_not_double_count_deltas() {
        let mut response = StreamResponse::default();
        response
            .event(json!({"type":"response.output_text.delta","delta":"123"}))
            .unwrap();
        response
            .event(json!({"type":"response.reasoning_summary_text.delta","delta":"思考"}))
            .unwrap();
        response
            .event(json!({"type":"response.completed","response":{"output":[
                {"type":"reasoning","summary":[{"type":"summary_text","text":"思考"}]},
                {"type":"message","content":[{"type":"output_text","text":"123"}]}
            ]}}))
            .unwrap();
        assert_eq!(response.text().unwrap(), "123");
        assert_eq!(response.output_bytes(), 3);
        assert_eq!(response.reasoning_bytes(), 6);
    }

    #[test]
    fn only_output_limit_is_a_salvageable_incomplete_event() {
        let mut response = StreamResponse::default();
        response
            .event(json!({"type":"response.incomplete","response":{
                "incomplete_details":{"reason":"max_output_tokens"},
                "output":[{"content":[{"type":"output_text","text":"12,35"}]}]
            }}))
            .unwrap();
        assert_eq!(response.terminal, Some("output_limit"));
        assert_eq!(response.text().unwrap(), "12,");
        for event in [
            json!({"type":"response.failed"}),
            json!({"type":"error"}),
            json!({"type":"response.incomplete","response":{"incomplete_details":{"reason":"content_filter"}}}),
        ] {
            assert!(StreamResponse::default().event(event).is_err());
        }
        let mut reasoning = StreamResponse::default();
        reasoning
            .event(json!({"type":"response.reasoning_text.delta","delta":"1,2,3,"}))
            .unwrap();
        assert!(reasoning.text().is_none());
    }

    #[test]
    fn extract_quota_windows_respects_duration_and_account_wide_priority() {
        // Pro/ProMax single 7-day primary window must map to 7d, not 5h.
        let single_7d = json!([
            {
                "accountWide": true,
                "key": "codex.primary",
                "role": "primary",
                "windowSeconds": 604800,
                "usedPercent": 23.0,
                "resetAt": "2027-01-03T14:00:00Z"
            }
        ]);
        let qw = extract_quota_windows(&single_7d);
        assert_eq!(qw.used_5h, None);
        assert_eq!(qw.reset_5h, None);
        assert_eq!(qw.key_5h, None);
        assert_eq!(qw.used_7d, Some(23.0));
        assert_eq!(qw.reset_7d.as_deref(), Some("2027-01-03T14:00:00Z"));
        assert_eq!(qw.key_7d.as_deref(), Some("codex.primary"));

        // Account-wide windows must win over per-model windows listed earlier.
        let mixed = json!([
            {
                "accountWide": false,
                "key": "spark.primary",
                "role": "primary",
                "windowSeconds": 18000,
                "usedPercent": 99.0,
                "resetAt": "2027-01-01T01:00:00Z"
            },
            {
                "accountWide": true,
                "key": "codex.primary",
                "role": "primary",
                "windowSeconds": 18000,
                "usedPercent": 12.0,
                "resetAt": "2027-01-01T05:00:00Z"
            },
            {
                "accountWide": true,
                "key": "codex.secondary",
                "role": "secondary",
                "windowSeconds": 604800,
                "usedPercent": 45.0,
                "resetAt": "2027-01-07T00:00:00Z"
            }
        ]);
        let qw = extract_quota_windows(&mixed);
        assert_eq!(qw.used_5h, Some(12.0));
        assert_eq!(qw.reset_5h.as_deref(), Some("2027-01-01T05:00:00Z"));
        assert_eq!(qw.key_5h.as_deref(), Some("codex.primary"));
        assert_eq!(qw.used_7d, Some(45.0));
        assert_eq!(qw.reset_7d.as_deref(), Some("2027-01-07T00:00:00Z"));
        assert_eq!(qw.key_7d.as_deref(), Some("codex.secondary"));
    }

    #[test]
    fn build_next_quota_settings_preserves_warmup_and_skips_missing_windows() {
        let existing = json!({
            "codex:604800s": { "limitPercent": 90, "warmup": { "model": "gpt-6.3-astra" } }
        });
        // Setting 5h=80 and 7d=85 preserves existing warmup on 7d.
        let next = build_next_quota_settings(
            &existing,
            Some("codex:18000s"),
            Some("codex:604800s"),
            Some(Some(80)),
            Some(Some(85)),
        )
        .unwrap();
        assert_eq!(next["codex:18000s"]["limitPercent"], 80);
        assert_eq!(next["codex:604800s"]["limitPercent"], 85);
        assert_eq!(next["codex:604800s"]["warmup"]["model"], "gpt-6.3-astra");

        // Clearing 7d limit keeps warmup entry intact while setting limitPercent to null.
        let cleared = build_next_quota_settings(
            &next,
            Some("codex:18000s"),
            Some("codex:604800s"),
            Some(None),
            Some(None),
        )
        .unwrap();
        assert!(cleared.get("codex:18000s").is_none());
        assert!(cleared["codex:604800s"]["limitPercent"].is_null());
        assert_eq!(cleared["codex:604800s"]["warmup"]["model"], "gpt-6.3-astra");

        // Pro account with no 5h window: setting only 5h returns None so batch skips it safely.
        assert!(
            build_next_quota_settings(
                &json!({}),
                None,
                Some("codex:604800s"),
                Some(Some(85)),
                None
            )
            .is_none()
        );
        // Setting both 5h and 7d on a Pro account applies 7d cleanly without inventing a 5h key.
        let pro_only = build_next_quota_settings(
            &json!({}),
            None,
            Some("codex:604800s"),
            Some(Some(80)),
            Some(Some(85)),
        )
        .unwrap();
        assert!(pro_only.get("codex:18000s").is_none());
        assert_eq!(pro_only["codex:604800s"]["limitPercent"], 85);
    }

    #[test]
    fn build_update_account_payload_supports_antigravity_empty_name_clear_notes_and_platform_icon()
    {
        let acct = json!({
            "id": "acct_ag_1",
            "provider": "antigravity",
            "name": "",
            "email": "gemini@example.com",
            "platformIcon": "Gemini",
            "notes": "legacy note",
            "enabled": true,
            "concurrencyLimit": null,
            "rpmLimit": null,
            "weight": 1,
            "groups": [{ "id": "grp_1", "name": "Gemini" }],
            "outboundProxyId": "px_1",
            "modelAccess": { "mode": "allowlist", "models": ["gemini-2.5-pro"] }
        });
        let patch = AccountSettingsPatch {
            account_id: "acct_ag_1".into(),
            name: Some(String::new()),
            notes: Some(None),
            enabled: Some(false),
            concurrency_limit: Some(Some(3)),
            rpm_limit: Some(Some(60)),
            weight: Some(50),
            group_ids: Some(vec!["grp_1".into()]),
            outbound_proxy_id: Some(String::new()),
            quota_5h_limit_percent: None,
            quota_7d_limit_percent: None,
        };
        let payload = build_update_account_payload(&acct, &patch).unwrap();
        assert_eq!(payload["accountId"], "acct_ag_1");
        assert_eq!(payload["name"], "");
        assert_eq!(payload["notes"], "");
        assert_eq!(payload["platformIcon"], "Gemini");
        assert_eq!(payload["enabled"], false);
        assert_eq!(payload["concurrencyLimit"], 3);
        assert_eq!(payload["rpmLimit"], 60);
        assert_eq!(payload["weight"], 50);
        assert_eq!(payload["outboundProxyId"], "");
        assert_eq!(payload["modelAccess"]["mode"], "allowlist");
    }

    #[test]
    fn builds_valid_usage_records_and_ops_errors_queries() {
        let now_ms = 1_798_650_000_000u64;
        let q1 = build_usage_records_query(
            &UsageRecordsQueryParams {
                page: 1,
                page_size: 30,
                range: "1h",
                status: "all",
                error_origin: "upstream", // must be omitted when status != "error"
                account_search: "alice@example.com",
                ..Default::default()
            },
            now_ms,
        );
        assert!(q1.contains("status=all"));
        assert!(q1.contains("startTime="));
        assert!(!q1.contains("period="));
        assert!(!q1.contains("errorOrigin="));
        assert!(q1.contains("accountSearch=alice%40example.com"));

        let q2 = build_usage_records_query(
            &UsageRecordsQueryParams {
                page: 2,
                page_size: 50,
                range: "today",
                status: "error",
                error_origin: "upstream",
                ..Default::default()
            },
            now_ms,
        );
        assert!(q2.contains("status=error"));
        assert!(q2.contains("errorOrigin=upstream"));
        assert!(q2.contains("period=today"));
        assert!(!q2.contains("startTime="));

        let q3 = build_ops_errors_query(
            &OpsErrorsQueryParams {
                page: 1,
                page_size: 20,
                range: "3h",
                search: "429",
                ..Default::default()
            },
            now_ms,
        );
        assert!(q3.contains("startTime="));
        assert!(!q3.contains("period="));
        assert!(q3.contains("search=429"));
    }

    #[test]
    fn groups_account_deletes_by_provider_and_chunks_200() {
        let mut accounts = Vec::new();
        let mut ids = Vec::new();
        for i in 0..205 {
            let id = format!("acct_oa_{i}");
            ids.push(id.clone());
            accounts.push(Account {
                id,
                provider: "openai".into(),
                ..Default::default()
            });
        }
        ids.push("acct_oa_0".into()); // duplicate must be deduplicated
        ids.push("acct_ag_1".into());
        accounts.push(Account {
            id: "acct_ag_1".into(),
            provider: "antigravity".into(),
            ..Default::default()
        });

        let batches = group_delete_batches_by_provider(&ids, &accounts).unwrap();
        assert_eq!(batches.len(), 3);
        assert_eq!(batches[0].0, "antigravity");
        assert_eq!(batches[0].1, vec!["acct_ag_1"]);
        assert_eq!(batches[1].0, "openai");
        assert_eq!(batches[1].1.len(), 200);
        assert_eq!(batches[2].0, "openai");
        assert_eq!(batches[2].1.len(), 5);

        assert!(group_delete_batches_by_provider(&["bad_id".into()], &accounts).is_err());
        assert!(group_delete_batches_by_provider(&["acct_missing".into()], &accounts).is_err());
    }

    #[tokio::test]
    async fn collect_filtered_log_page_backfills_full_pages_and_exact_total() {
        // Simulate 669 raw failed records where 90% belong to the probe key (67 real + 602 probe)
        let mut all_rows = Vec::with_capacity(669);
        for i in 0..669usize {
            let is_real = i % 10 == 0; // 0, 10, 20, ..., 660 -> 67 real rows
            all_rows.push(json!({
                "id": format!("req-{i}"),
                "clientApiKeyName": if is_real { "正常" } else { "探针测试Key" },
            }));
        }
        let all = std::sync::Arc::new(all_rows);

        let fetch = |p: u32, sz: u16| {
            let all = std::sync::Arc::clone(&all);
            async move {
                let start = ((p.saturating_sub(1)) as usize) * (sz as usize);
                let end = (start + sz as usize).min(all.len());
                let slice = if start < all.len() {
                    all[start..end].to_vec()
                } else {
                    vec![]
                };
                Ok(json!({
                    "items": slice,
                    "currentPage": p,
                    "pageSize": sz,
                    "total": all.len(),
                }))
            }
        };

        // Page 1 (30/page) must backfill a FULL 30 real records, not 3!
        let p1 = collect_filtered_log_page(1, 30, "探针测试Key", fetch)
            .await
            .unwrap();
        assert_eq!(p1["items"].as_array().unwrap().len(), 30);
        assert_eq!(p1["total"], 67);
        assert_eq!(p1["hiddenProbeCount"], 602);
        assert_eq!(p1["totalApproximate"], false);
        assert_eq!(p1["items"][0]["id"], "req-0");
        assert_eq!(p1["items"][29]["id"], "req-290");

        // Page 3 gets the remaining 7 real records
        let p3 = collect_filtered_log_page(3, 30, "探针测试Key", fetch)
            .await
            .unwrap();
        assert_eq!(p3["currentPage"], 3);
        assert_eq!(p3["items"].as_array().unwrap().len(), 7);
        assert_eq!(p3["items"][0]["id"], "req-600");

        // Out-of-range page 9 clamps cleanly to last page 3
        let p9 = collect_filtered_log_page(9, 30, "探针测试Key", fetch)
            .await
            .unwrap();
        assert_eq!(p9["currentPage"], 3);
        assert_eq!(p9["items"].as_array().unwrap().len(), 7);
    }
}
