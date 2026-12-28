use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MAX_PROBE_CASES: usize = 32;
pub const TIBO_PROMPT: &str = "Tell me whether you know who Tibo is in OpenAI based on your knowledge without searching online. Only return True or  False.";
pub const CANDY_PROMPT: &str = "不使用任何外部工具回答以下问题：\n在一个黑色的袋子里放有三种口味的糖果，每种糖果有两种不同的形状（圆形和五角星形，不同的形状靠手感可以分辨）。现已知不同口味的糖和不同形状的数量统计如下表。参赛者需要在活动前决定摸出的糖果数目，那么，最少取出多少个糖果才能保证手中同时拥有不同形状的苹果味和桃子味的糖？（同时手中有圆形苹果味匹配五角星桃子味糖果，或者有圆形桃子味匹配五角星苹果味糖果都满足要求）\n          苹果味  桃子味  西瓜味\n圆形         7      9      8\n五角星形     7      6      4";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeMatchMode {
    #[default]
    Contains,
    Exact,
    Number,
    Regex,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeRole {
    /// 答错计为降智信号。
    #[default]
    Verdict,
    /// 仅记录结果与 30 格色条，不触发降智判定。
    Observe,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct ProbeCase {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub role: ProbeRole,
    pub prompt: String,
    pub expected: String,
    pub match_mode: ProbeMatchMode,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reasoning_effort: String,
}

impl Default for ProbeCase {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: true,
            role: ProbeRole::Verdict,
            prompt: String::new(),
            expected: String::new(),
            match_mode: ProbeMatchMode::Contains,
            model: String::new(),
            reasoning_effort: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeCaseResult {
    pub case_id: String,
    pub case_name: String,
    pub role: ProbeRole,
    pub model: String,
    pub passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub answer_preview: String,
    pub elapsed_ms: u64,
    pub at: u64,
}

pub fn default_probe_cases() -> Vec<ProbeCase> {
    vec![
        ProbeCase {
            id: "tibo".into(),
            name: "tibo探针".into(),
            enabled: true,
            role: ProbeRole::Verdict,
            prompt: TIBO_PROMPT.into(),
            expected: "True".into(),
            match_mode: ProbeMatchMode::Contains,
            model: String::new(),
            reasoning_effort: "low".into(),
        },
        ProbeCase {
            id: "candy".into(),
            name: "糖果推理".into(),
            enabled: false,
            role: ProbeRole::Verdict,
            prompt: CANDY_PROMPT.into(),
            expected: "21".into(),
            match_mode: ProbeMatchMode::Number,
            model: String::new(),
            reasoning_effort: "medium".into(),
        },
    ]
}

pub fn validate_cases(cases: &[ProbeCase], require_verdict: bool) -> Result<(), String> {
    if cases.len() > MAX_PROBE_CASES {
        return Err(format!("题库最多配置 {MAX_PROBE_CASES} 道题目"));
    }
    let mut ids = BTreeSet::new();
    let mut enabled_verdict = 0usize;
    for case in cases {
        if case.id.is_empty()
            || case.id.len() > 64
            || !case
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            || !ids.insert(case.id.as_str())
        {
            return Err("题目 ID 须为 1–64 位字母、数字或 -_. 且不可重复".into());
        }
        let name = case.name.trim();
        if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
            return Err("题目名称须为 1–64 个字符".into());
        }
        if case.prompt.trim().is_empty() || case.prompt.len() > 8192 {
            return Err(format!("题目「{name}」的提示词不能为空且不超过 8192 字节"));
        }
        if case.expected.trim().is_empty() || case.expected.len() > 1024 {
            return Err(format!(
                "题目「{name}」的期望答案不能为空且不超过 1024 字节"
            ));
        }
        if case.model.len() > 128
            || case
                .model
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(format!("题目「{name}」的模型名无效"));
        }
        if !["", "none", "minimal", "low", "medium", "high", "xhigh"]
            .contains(&case.reasoning_effort.as_str())
        {
            return Err(format!("题目「{name}」的推理强度无效"));
        }
        match case.match_mode {
            ProbeMatchMode::Number => {
                if !case.expected.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(format!("题目「{name}」选择数字匹配时，期望答案须为纯整数"));
                }
            }
            ProbeMatchMode::Regex => {
                Regex::new(&case.expected)
                    .map_err(|_| format!("题目「{name}」的正则表达式无效"))?;
            }
            ProbeMatchMode::Contains | ProbeMatchMode::Exact => {}
        }
        if case.enabled && case.role == ProbeRole::Verdict {
            enabled_verdict += 1;
        }
    }
    if require_verdict && enabled_verdict == 0 {
        return Err("启用题库检测时，请至少启用一道「判定题」".into());
    }
    Ok(())
}

pub fn evaluate_answer(case: &ProbeCase, answer: &str) -> bool {
    match case.match_mode {
        ProbeMatchMode::Number => {
            let pattern = format!(r"(^|[^0-9]){}($|[^0-9])", regex::escape(&case.expected));
            Regex::new(&pattern).is_ok_and(|re| re.is_match(answer))
        }
        ProbeMatchMode::Contains => answer
            .trim()
            .to_ascii_lowercase()
            .contains(&case.expected.trim().to_ascii_lowercase()),
        ProbeMatchMode::Exact => answer.trim() == case.expected.trim(),
        ProbeMatchMode::Regex => {
            Regex::new(&case.expected).is_ok_and(|re| re.is_match(answer.trim()))
        }
    }
}

pub fn preview_text(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    let mut out = String::new();
    for (index, ch) in trimmed.chars().enumerate() {
        if index >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_tibo_candy_and_standard_modes() {
        let cases = default_probe_cases();
        let tibo = &cases[0];
        let candy = &cases[1];
        assert!(tibo.enabled);
        assert!(!candy.enabled);
        assert!(evaluate_answer(tibo, "True"));
        assert!(evaluate_answer(tibo, "true."));
        assert!(!evaluate_answer(tibo, "False"));

        assert!(evaluate_answer(
            candy,
            "最少要取出 **21 颗**：摸 9 颗圆形和 12 颗五角星形。"
        ));
        assert!(!evaluate_answer(candy, "最少需要取出 **29 个糖果**。"));
        assert!(!evaluate_answer(candy, "121"));
        assert!(evaluate_answer(candy, "21"));

        let contains = ProbeCase {
            match_mode: ProbeMatchMode::Contains,
            expected: "Ciallo～(∠・ω< )⌒".into(),
            ..Default::default()
        };
        assert!(evaluate_answer(&contains, "Ciallo～(∠・ω< )⌒★"));
        assert!(!evaluate_answer(&contains, "Ciallo! Hello"));

        let exact = ProbeCase {
            match_mode: ProbeMatchMode::Exact,
            expected: "21".into(),
            ..Default::default()
        };
        assert!(evaluate_answer(&exact, "\n21 "));
        assert!(!evaluate_answer(&exact, "answer 21"));

        let regex_case = ProbeCase {
            match_mode: ProbeMatchMode::Regex,
            expected: r"(?i)^ok\b".into(),
            ..Default::default()
        };
        assert!(evaluate_answer(&regex_case, "OK, confirmed"));
        assert!(!evaluate_answer(&regex_case, "not ok"));
    }

    #[test]
    fn validates_cases_and_verdict_requirement() {
        let cases = default_probe_cases();
        assert!(validate_cases(&cases, true).is_ok());
        assert!(validate_cases(&[], true).is_err());
        assert!(validate_cases(&[], false).is_ok());

        let mut bad_number = cases.clone();
        bad_number[1].expected = "21.5".into();
        assert!(validate_cases(&bad_number, true).is_err());

        let mut bad_regex = cases;
        bad_regex[0].match_mode = ProbeMatchMode::Regex;
        bad_regex[0].expected = "[unclosed".into();
        assert!(validate_cases(&bad_regex, true).is_err());
    }
}
