//! Enterprise WeChat (WeCom) group robot webhook notifications & scheduled digests.
use crate::{
    domain::{Account, Config, Schedule, next_due},
    health::{AccountHealthView, LifecyclePhase, RecoveryOutcome},
    host::fault,
    naming::normalize_plan_key,
};
use chrono::Utc;
use chrono_tz::Tz;
use gateway_plugin_sdk::{PluginFault, call::host::HttpRequest, client::HostClient};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const MAX_MARKDOWN_BYTES: usize = 3950;

pub const PRESET_BRIEF: &str = r#"### CPR 哨兵定时简报（{{now_date}} {{now_time}}）

> Pro号：**{{pro_total}}**（正常 <font color="info">{{pro_normal}}</font> · 降智 <font color="warning">{{pro_degraded}}</font>）
> Plus号：**{{plus_total}}**（正常 <font color="info">{{plus_normal}}</font> · 降智 <font color="warning">{{plus_degraded}}</font>）
> 7天剩余可用（按限制）：<font color="info">**{{quota_remaining_limited}}**</font>（不限 {{quota_remaining_unlimited}}）
> 累计产额：<font color="info">**{{total_output_usd}}**</font>"#;

pub const PRESET_STANDARD: &str = r#"### CPR 哨兵定时汇总（{{now_date}} {{now_time}}）

**一、付费号池状态**
> 付费总数：**{{paid_total}}**（正常率 <font color="info">**{{normal_rate}}**</font>）
> 正常：<font color="info">**{{normal_total}}**</font>（Plus {{plus_normal}} · Pro {{pro_normal}}）· 降智：<font color="warning">**{{degraded_total}}**</font>（Plus {{plus_degraded}} · Pro {{pro_degraded}}）
> 复活观察中：**{{recovering_total}}** · 未检测：**{{unknown_total}}**

**二、7 天额度容量**
> 不限最大额度：**{{quota_max_unlimited}}** · 按限制最大额度：**{{quota_max_limited}}**
> 剩余可用（不限）：**{{quota_remaining_unlimited}}** · 剩余可用（按限制）：<font color="info">**{{quota_remaining_limited}}**</font>

**三、到期、续订与产出**
> {{expiring_days}}天内到期：<font color="warning">**{{expiring_count}}**</font> 个 · 续订：**{{renew_on_count}}** · 不续：**{{renew_off_count}}**
> 连续正常 ≥{{upgrade_days}}天 Plus：**{{upgrade_plus_count}}** 个
> 累计产额：<font color="info">**{{total_output_usd}}**</font>"#;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct WeComConfig {
    pub enabled: bool,
    pub webhook_url: String,
    pub notify_on_degraded: bool,
    pub notify_on_recovering: bool,
    pub notify_on_restored: bool,
    pub digest_enabled: bool,
    /// `"daily"` or `"interval"`.
    pub digest_kind: String,
    /// Daily send time in `"HH:MM"` (default `"09:00"`).
    pub digest_time: String,
    /// Interval in minutes when `digest_kind == "interval"` (default 360 = 6h).
    pub digest_interval_minutes: u32,
    /// IANA timezone (default `"Asia/Shanghai"`).
    pub digest_timezone: String,
    /// `"brief"` | `"standard"` | `"custom"`.
    pub report_mode: String,
    pub custom_template: String,
    pub expiring_days: u32,
    pub upgrade_streak_days: u32,
}

impl Default for WeComConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            webhook_url: String::new(),
            notify_on_degraded: true,
            notify_on_recovering: false,
            notify_on_restored: true,
            digest_enabled: false,
            digest_kind: "daily".into(),
            digest_time: "09:00".into(),
            digest_interval_minutes: 360,
            digest_timezone: "Asia/Shanghai".into(),
            report_mode: "standard".into(),
            custom_template: String::new(),
            expiring_days: 7,
            upgrade_streak_days: 7,
        }
    }
}

impl WeComConfig {
    pub fn validate(&self) -> Result<(), String> {
        let url = self.webhook_url.trim();
        if self.enabled && url.is_empty() {
            return Err("开启企业微信通知前，请填写群机器人 Webhook 地址".into());
        }
        if !url.is_empty() {
            validate_webhook_url(url)?;
        }
        if !matches!(self.digest_kind.as_str(), "daily" | "interval") {
            return Err("定时通知周期方式须为 daily 或 interval".into());
        }
        if !(15..=43200).contains(&self.digest_interval_minutes) {
            return Err("定时通知间隔须为 15 至 43200 分钟".into());
        }
        if self.digest_timezone.parse::<Tz>().is_err() {
            return Err("企微定时通知的 IANA 时区无效".into());
        }
        parse_hhmm(&self.digest_time)?;
        if !matches!(self.report_mode.as_str(), "brief" | "standard" | "custom") {
            return Err("企微汇总模板模式无效".into());
        }
        if self.custom_template.chars().count() > 3500 {
            return Err("自定义通知模板不能超过 3500 个字符".into());
        }
        if self.enabled
            && self.digest_enabled
            && self.report_mode == "custom"
            && self.custom_template.trim().is_empty()
        {
            return Err("选择自定义模板时，请填写模板内容或先载入预设".into());
        }
        if !(1..=365).contains(&self.expiring_days) {
            return Err("到期提醒天数须为 1 至 365 天".into());
        }
        if !(1..=365).contains(&self.upgrade_streak_days) {
            return Err("可升级连续正常天数须为 1 至 365 天".into());
        }
        Ok(())
    }

    pub fn digest_schedule(&self) -> Schedule {
        Schedule {
            enabled: self.enabled && self.digest_enabled,
            kind: self.digest_kind.clone(),
            interval_minutes: self.digest_interval_minutes,
            time: self.digest_time.clone(),
            timezone: self.digest_timezone.clone(),
            ..Schedule::default()
        }
    }

    pub fn next_digest_due(&self, after_ms: u64) -> Option<u64> {
        if !self.enabled || !self.digest_enabled || self.webhook_url.trim().is_empty() {
            return None;
        }
        Some(next_due(&self.digest_schedule(), after_ms))
    }

    pub fn schedule_fingerprint(&self) -> (&str, &str, u32, &str, bool, bool) {
        (
            self.digest_kind.as_str(),
            self.digest_time.as_str(),
            self.digest_interval_minutes,
            self.digest_timezone.as_str(),
            self.enabled,
            self.digest_enabled,
        )
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WeComState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_digest_due: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_digest_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_event_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default)]
    pub sent_total: u64,
}

pub fn validate_webhook_url(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.len() > 512 || trimmed.chars().any(char::is_control) {
        return Err("Webhook 地址长度不能超过 512 字符且不能含控制字符".into());
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| "Webhook 地址不是有效的 HTTPS URL")?;
    if parsed.scheme() != "https" || parsed.host_str().is_none_or(str::is_empty) {
        return Err("Webhook 地址须为 HTTPS 地址".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Webhook 地址不能包含认证信息".into());
    }
    Ok(())
}

fn parse_hhmm(time: &str) -> Result<(u32, u32), String> {
    let (h, m) = time
        .split_once(':')
        .ok_or_else(|| "推送时刻须为 HH:MM".to_owned())?;
    let h: u32 = h.parse().map_err(|_| "推送时刻无效".to_owned())?;
    let m: u32 = m.parse().map_err(|_| "推送时刻无效".to_owned())?;
    if h > 23 || m > 59 {
        return Err("推送时刻须在 00:00 至 23:59 之间".into());
    }
    Ok((h, m))
}

fn money(v: f64) -> String {
    if !v.is_finite() || v <= 0.0 {
        return "$0.00".into();
    }
    if v >= 10_000.0 {
        return format!("${:.1}K", v / 1000.0);
    }
    if v >= 100.0 {
        return format!("${}", format_int_comma(v.round() as u64));
    }
    format!("${v:.2}")
}

fn format_int_comma(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn build_digest_vars(
    cfg: &Config,
    accounts: &[Account],
    health_map: &BTreeMap<String, AccountHealthView>,
    total_output_usd: f64,
    now_ms: u64,
) -> BTreeMap<String, String> {
    let tz: Tz = cfg
        .wecom
        .digest_timezone
        .parse()
        .unwrap_or(chrono_tz::Asia::Shanghai);
    let dt = chrono::DateTime::<Utc>::from_timestamp_millis(now_ms as i64)
        .unwrap_or_else(Utc::now)
        .with_timezone(&tz);
    let qe = &cfg.quota_estimate;
    let count_by_group = qe.count_by == "group";
    let target_group = cfg.target_group_id.as_str();
    let normal_groups = cfg.normal_groups();
    let exp_warn_days = i64::from(cfg.wecom.expiring_days);
    let upgrade_ms = u64::from(cfg.wecom.upgrade_streak_days) * 86_400_000;

    let mut paid_total = 0u32;
    let mut normal_total = 0u32;
    let mut degraded_total = 0u32;
    let mut recovering_total = 0u32;
    let mut unknown_total = 0u32;
    let mut plus_normal = 0u32;
    let mut plus_degraded = 0u32;
    let mut plus_total = 0u32;
    let mut pro_normal = 0u32;
    let mut pro_degraded = 0u32;
    let mut pro_total = 0u32;
    let mut expiring_count = 0u32;
    let mut renew_on_count = 0u32;
    let mut renew_off_count = 0u32;
    let mut upgrade_plus_count = 0u32;

    let mut max_unlimited = 0.0f64;
    let mut max_limited = 0.0f64;
    let mut rem_unlimited = 0.0f64;
    let mut rem_limited = 0.0f64;

    for acct in accounts.iter().filter(|a| a.supported) {
        let tier = normalize_plan_key(acct.plan_type.as_deref());
        let is_paid = !tier.is_empty() && tier != "free" && tier != "unknown";
        let is_plus = tier == "plus";
        let is_pro = tier.starts_with("pro");
        let h = health_map.get(&acct.id);

        let state = if h.is_some_and(|v| v.recovery.phase == LifecyclePhase::Recovering) {
            "recovering"
        } else if count_by_group {
            if !target_group.is_empty() && acct.groups.iter().any(|g| g.id == target_group) {
                "degraded"
            } else if !normal_groups.is_empty()
                && acct.groups.iter().any(|g| normal_groups.contains(&g.id))
            {
                "normal"
            } else {
                "unknown"
            }
        } else if h.is_some_and(|v| {
            v.recovery.phase == LifecyclePhase::Degraded || v.current_state == "degraded"
        }) {
            "degraded"
        } else if h.is_some_and(|v| v.current_state == "normal") {
            "normal"
        } else {
            "unknown"
        };

        if is_paid {
            paid_total += 1;
            match state {
                "normal" => normal_total += 1,
                "degraded" => degraded_total += 1,
                "recovering" => recovering_total += 1,
                _ => unknown_total += 1,
            }
        }
        if is_plus {
            plus_total += 1;
            if state == "normal" {
                plus_normal += 1;
                if let Some(since) = h.and_then(|v| v.streak_since)
                    && now_ms.saturating_sub(since) >= upgrade_ms
                {
                    upgrade_plus_count += 1;
                }
            } else if state == "degraded" || state == "recovering" {
                plus_degraded += 1;
            }
        } else if is_pro {
            pro_total += 1;
            if state == "normal" {
                pro_normal += 1;
            } else if state == "degraded" || state == "recovering" {
                pro_degraded += 1;
            }
        }

        if let Some(hv) = h {
            let eff_renew = hv
                .renew_override
                .or_else(|| hv.subscription.as_ref().and_then(|s| s.will_renew));
            match eff_renew {
                Some(true) => renew_on_count += 1,
                Some(false) => renew_off_count += 1,
                None => {}
            }
            if let Some(exp_str) = hv
                .subscription
                .as_ref()
                .and_then(|s| s.expires_at.as_deref())
                && let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(exp_str)
            {
                let days = ((parsed.timestamp_millis() - now_ms as i64) as f64 / 86_400_000.0)
                    .ceil() as i64;
                if days <= exp_warn_days {
                    expiring_count += 1;
                }
            }
        }

        if state == "degraded" || state == "recovering" {
            continue;
        }
        let mut cap = qe
            .plan_quota
            .get(&tier)
            .copied()
            .or_else(|| {
                if is_pro {
                    qe.plan_quota.get("pro").copied()
                } else {
                    None
                }
            })
            .unwrap_or(0.0);
        let share = acct
            .quota_7d_used
            .map(|u| (u / 100.0).clamp(0.0, 1.0))
            .unwrap_or(0.0);
        if qe.estimate_from_usage
            && share >= 0.03
            && let Some(usd) = acct.usage_cost_usd
            && usd > 0.0
        {
            cap = usd / share;
        }
        if cap <= 0.0 {
            continue;
        }
        let rem_share = (1.0 - share).max(0.0);
        max_unlimited += cap;
        rem_unlimited += cap * rem_share;
        if acct.enabled && acct.status == "normal" && !acct.quota_limit_reached {
            max_limited += cap;
            rem_limited += cap * rem_share;
        }
    }

    let normal_rate = if paid_total > 0 {
        format!(
            "{:.1}%",
            f64::from(normal_total) * 100.0 / f64::from(paid_total)
        )
    } else {
        "—".into()
    };

    let pairs = [
        ("now_date", dt.format("%Y-%m-%d").to_string()),
        ("now_time", dt.format("%H:%M").to_string()),
        ("paid_total", paid_total.to_string()),
        ("normal_total", normal_total.to_string()),
        ("normal_rate", normal_rate),
        ("degraded_total", degraded_total.to_string()),
        ("recovering_total", recovering_total.to_string()),
        ("unknown_total", unknown_total.to_string()),
        ("plus_total", plus_total.to_string()),
        ("plus_normal", plus_normal.to_string()),
        ("plus_degraded", plus_degraded.to_string()),
        ("pro_total", pro_total.to_string()),
        ("pro_normal", pro_normal.to_string()),
        ("pro_degraded", pro_degraded.to_string()),
        ("quota_max_unlimited", money(max_unlimited)),
        ("quota_max_limited", money(max_limited)),
        ("quota_remaining_unlimited", money(rem_unlimited)),
        ("quota_remaining_limited", money(rem_limited)),
        ("expiring_days", cfg.wecom.expiring_days.to_string()),
        ("expiring_count", expiring_count.to_string()),
        ("renew_on_count", renew_on_count.to_string()),
        ("renew_off_count", renew_off_count.to_string()),
        ("upgrade_days", cfg.wecom.upgrade_streak_days.to_string()),
        ("upgrade_plus_count", upgrade_plus_count.to_string()),
        ("total_output_usd", money(total_output_usd)),
    ];
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

pub fn render_digest_markdown(cfg: &WeComConfig, vars: &BTreeMap<String, String>) -> String {
    let template = match cfg.report_mode.as_str() {
        "brief" => PRESET_BRIEF,
        "custom" if !cfg.custom_template.trim().is_empty() => cfg.custom_template.as_str(),
        _ => PRESET_STANDARD,
    };
    let mut rendered = template.to_owned();
    for (k, v) in vars {
        rendered = rendered.replace(&format!("{{{{{k}}}}}"), v);
    }
    truncate_utf8_bytes(&rendered, MAX_MARKDOWN_BYTES)
}

pub fn render_event_markdown(
    cfg: &WeComConfig,
    outcome: RecoveryOutcome,
    account_label: &str,
    detail: &str,
    now_ms: u64,
) -> Option<String> {
    let (heading, status_line) = match outcome {
        RecoveryOutcome::EnteredDegraded if cfg.notify_on_degraded => (
            "### ⚠️ CPR 哨兵 · 账号确认降智",
            "<font color=\"warning\">已进入降智隔离状态</font>",
        ),
        RecoveryOutcome::RelapsedToDegraded if cfg.notify_on_degraded => (
            "### ⚠️ CPR 哨兵 · 观察期复发降智",
            "<font color=\"warning\">观察期超容错，已退回降智隔离</font>",
        ),
        RecoveryOutcome::EnteredRecovering if cfg.notify_on_recovering => (
            "### 🔎 CPR 哨兵 · 账号进入复活观察",
            "<font color=\"info\">复测正常，开始观察期校验</font>",
        ),
        RecoveryOutcome::GraduatedToNormal if cfg.notify_on_restored => (
            "### ✅ CPR 哨兵 · 账号恢复正常",
            "<font color=\"info\">已满观察期，正式回归正常</font>",
        ),
        _ => return None,
    };
    let tz: Tz = cfg
        .digest_timezone
        .parse()
        .unwrap_or(chrono_tz::Asia::Shanghai);
    let time_str = chrono::DateTime::<Utc>::from_timestamp_millis(now_ms as i64)
        .unwrap_or_else(Utc::now)
        .with_timezone(&tz)
        .format("%Y-%m-%d %H:%M")
        .to_string();
    let mut body = format!(
        "{heading}\n\n> 账户：**{account_label}**\n> 状态：{status_line}\n> 时间：{time_str}"
    );
    if !detail.trim().is_empty() {
        body.push_str(&format!("\n> 说明：{}", detail.trim()));
    }
    Some(truncate_utf8_bytes(&body, MAX_MARKDOWN_BYTES))
}

fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes.saturating_sub(16);
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n…（已截断）", &text[..end])
}

pub async fn send_markdown(
    host: &HostClient,
    webhook_url: &str,
    markdown: &str,
) -> Result<(), PluginFault> {
    validate_webhook_url(webhook_url).map_err(fault)?;
    let payload = json!({
        "msgtype": "markdown",
        "markdown": {
            "content": truncate_utf8_bytes(markdown, MAX_MARKDOWN_BYTES),
        }
    });
    let r = host
        .http(
            HttpRequest {
                method: "POST".into(),
                url: webhook_url.trim().to_owned(),
                headers: vec![
                    ("Content-Type".into(), b"application/json".to_vec()),
                    (
                        "User-Agent".into(),
                        concat!("cpr-sentinel/", env!("CARGO_PKG_VERSION"))
                            .as_bytes()
                            .to_vec(),
                    ),
                ],
            },
            serde_json::to_vec(&payload).unwrap(),
        )
        .await?;
    let status = r.status;
    let body = r.body.collect(32 * 1024).await.unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(fault(format!("企业微信接口返回 HTTP {status}")));
    }
    if let Ok(v) = serde_json::from_slice::<Value>(&body)
        && let Some(code) = v["errcode"].as_i64()
        && code != 0
    {
        let msg = v["errmsg"].as_str().unwrap_or("未知错误");
        return Err(fault(format!("企业微信返回错误（{code}）：{msg}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_config_and_webhook() {
        let mut cfg = WeComConfig::default();
        assert!(cfg.validate().is_ok());
        cfg.enabled = true;
        assert!(cfg.validate().is_err());
        cfg.webhook_url = "http://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=abc".into();
        assert!(cfg.validate().is_err());
        cfg.webhook_url = "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=abc".into();
        assert!(cfg.validate().is_ok());
        cfg.digest_time = "25:00".into();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn renders_presets_and_event_markdown() {
        let mut vars = BTreeMap::new();
        vars.insert("now_date".into(), "2026-12-29".into());
        vars.insert("now_time".into(), "09:00".into());
        vars.insert("pro_total".into(), "6".into());
        vars.insert("pro_normal".into(), "5".into());
        vars.insert("pro_degraded".into(), "1".into());
        vars.insert("plus_total".into(), "30".into());
        vars.insert("plus_normal".into(), "28".into());
        vars.insert("plus_degraded".into(), "2".into());
        vars.insert("quota_remaining_limited".into(), "$1,250".into());
        vars.insert("quota_remaining_unlimited".into(), "$1,480".into());
        vars.insert("total_output_usd".into(), "$890".into());

        let cfg = WeComConfig {
            report_mode: "brief".into(),
            ..Default::default()
        };
        let md = render_digest_markdown(&cfg, &vars);
        assert!(md.contains("CPR 哨兵定时简报（2026-12-29 09:00）"));
        assert!(md.contains("Pro号：**6**"));
        assert!(md.contains("$1,250"));

        let ev = render_event_markdown(
            &cfg,
            RecoveryOutcome::EnteredDegraded,
            "alice@example.com",
            "tibo探针答错",
            1_766_970_000_000,
        )
        .unwrap();
        assert!(ev.contains("账号确认降智"));
        assert!(ev.contains("alice@example.com"));
    }
}
