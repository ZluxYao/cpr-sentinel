//! Three-state automatic account naming (Normal / Recovering / Degraded).
use crate::health::LifecyclePhase;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NamingTier {
    pub code: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NamingConfig {
    pub enabled: bool,
    /// Supported tokens: {状态码} {状态} {档位码} {套餐} {邮箱} {邮箱前缀}
    pub format: String,
    pub normal_code: String,
    pub recovering_code: String,
    pub degraded_code: String,
    pub tiers: BTreeMap<String, NamingTier>,
}

pub fn default_tiers() -> BTreeMap<String, NamingTier> {
    [
        ("pro500", "1", "pro500"),
        ("pro200", "2", "pro200"),
        ("pro100", "3", "pro100"),
        ("pro", "2", "pro"),
        ("plus", "4", "plus"),
        ("team", "5", "team"),
        ("go", "6", "go"),
        ("free", "9", "free"),
        ("unknown", "0", "unknown"),
    ]
    .into_iter()
    .map(|(k, code, label)| {
        (
            k.to_owned(),
            NamingTier {
                code: code.to_owned(),
                label: label.to_owned(),
            },
        )
    })
    .collect()
}

impl Default for NamingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            format: "{状态码}-{档位码}-{套餐}-{邮箱}".into(),
            normal_code: "0".into(),
            recovering_code: "1".into(),
            degraded_code: "2".into(),
            tiers: default_tiers(),
        }
    }
}

impl NamingConfig {
    pub fn validate(&self) -> Result<(), String> {
        let fmt = self.format.trim();
        if self.enabled && fmt.is_empty() {
            return Err("启用自动改名时，命名模板不能为空".into());
        }
        if fmt.chars().count() > 128 || fmt.chars().any(char::is_control) {
            return Err("命名模板长度须在 128 字符内且不能含控制字符".into());
        }
        for (label, code) in [
            ("正常状态码", &self.normal_code),
            ("观察状态码", &self.recovering_code),
            ("降智状态码", &self.degraded_code),
        ] {
            if code.trim().is_empty()
                || code.chars().count() > 16
                || code.chars().any(char::is_control)
            {
                return Err(format!("{label}须为 1–16 个可见字符"));
            }
        }
        if self.tiers.len() > 32 {
            return Err("套餐档位映射最多 32 项".into());
        }
        for (plan, tier) in &self.tiers {
            if plan.trim().is_empty()
                || tier.code.chars().count() > 16
                || tier.label.chars().count() > 32
                || tier.code.chars().any(char::is_control)
                || tier.label.chars().any(char::is_control)
            {
                return Err(format!("套餐「{plan}」的档位码或名称无效"));
            }
        }
        Ok(())
    }

    pub fn state_code(&self, phase: LifecyclePhase) -> &str {
        match phase {
            LifecyclePhase::Normal => self.normal_code.trim(),
            LifecyclePhase::Recovering => self.recovering_code.trim(),
            LifecyclePhase::Degraded => self.degraded_code.trim(),
        }
    }

    pub fn state_label(phase: LifecyclePhase) -> &'static str {
        match phase {
            LifecyclePhase::Normal => "正常",
            LifecyclePhase::Recovering => "观察",
            LifecyclePhase::Degraded => "降智",
        }
    }
}

pub fn normalize_plan_key(plan_type: Option<&str>) -> String {
    let raw = plan_type.unwrap_or_default().trim().to_ascii_lowercase();
    if raw.is_empty() {
        return "unknown".into();
    }
    if raw.contains("500") || raw.contains("promax") {
        return "pro500".into();
    }
    if raw.contains("200") {
        return "pro200".into();
    }
    if raw.contains("100") {
        return "pro100".into();
    }
    if raw.contains("pro") {
        return "pro".into();
    }
    if raw.contains("plus") {
        return "plus".into();
    }
    if raw.contains("team") || raw.contains("business") || raw.contains("enterprise") {
        return "team".into();
    }
    if raw == "go" || raw.contains("chatgpt_go") {
        return "go".into();
    }
    if raw.contains("free") {
        return "free".into();
    }
    raw
}

/// Renders the target CPR account name for a given phase, plan, and identity.
pub fn render_name(
    cfg: &NamingConfig,
    phase: LifecyclePhase,
    plan_type: Option<&str>,
    email: Option<&str>,
    fallback_name: &str,
) -> Option<String> {
    let template = cfg.format.trim();
    if template.is_empty() {
        return None;
    }
    let key = normalize_plan_key(plan_type);
    let tier = cfg
        .tiers
        .get(&key)
        .or_else(|| cfg.tiers.get("unknown"));
    let tier_code = tier.map(|t| t.code.as_str()).unwrap_or("0");
    let tier_label = tier.map(|t| t.label.as_str()).unwrap_or(key.as_str());
    let email_full = email
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .unwrap_or(fallback_name.trim());
    let email_prefix = email_full
        .split('@')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(email_full);

    let rendered = template
        .replace("{状态码}", cfg.state_code(phase))
        .replace("{通道码}", cfg.state_code(phase))
        .replace("{状态}", NamingConfig::state_label(phase))
        .replace("{档位码}", tier_code)
        .replace("{套餐}", tier_label)
        .replace("{邮箱}", email_full)
        .replace("{邮箱前缀}", email_prefix);
    let trimmed = rendered.trim();
    if trimmed.is_empty() {
        return None;
    }
    let clipped: String = trimmed.chars().take(120).collect();
    Some(clipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_three_state_names() {
        let cfg = NamingConfig::default();
        assert_eq!(
            render_name(
                &cfg,
                LifecyclePhase::Normal,
                Some("plus"),
                Some("alice@example.com"),
                "alice"
            )
            .as_deref(),
            Some("0-4-plus-alice@example.com")
        );
        assert_eq!(
            render_name(
                &cfg,
                LifecyclePhase::Recovering,
                Some("pro"),
                Some("bob@example.com"),
                "bob"
            )
            .as_deref(),
            Some("1-2-pro-bob@example.com")
        );
        assert_eq!(
            render_name(
                &cfg,
                LifecyclePhase::Degraded,
                Some("team"),
                Some("carol@example.com"),
                "carol"
            )
            .as_deref(),
            Some("2-5-team-carol@example.com")
        );
    }

    #[test]
    fn validates_template_and_codes() {
        let mut cfg = NamingConfig::default();
        assert!(cfg.validate().is_ok());
        cfg.enabled = true;
        cfg.format = " ".into();
        assert!(cfg.validate().is_err());
    }
}
