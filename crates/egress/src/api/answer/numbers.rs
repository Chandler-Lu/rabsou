// SPDX-License-Identifier: AGPL-3.0-only
//! 数值用有效数字和十进制指数表示，避免浮点舍入及大指数展开。
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};
use unicode_normalization::UnicodeNormalization;

static POSITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[(?:[AB])?[0-9]+\]|第\s*[0-9]+\s*(?:页|頁|段|行|张幻灯片|張投影片)").unwrap()
});
static VALUE: LazyLock<Regex> = LazyLock::new(|| {
    let number = r"[+\-]?(?:[0-9]{1,3}(?:,[0-9]{3})+|[0-9]+)(?:\.[0-9]+)?(?:[Ee][+\-]?[0-9]+)?";
    let number = format!(r"(?:{number}|[+\-]?\.[0-9]+(?:[Ee][+\-]?[0-9]+)?)");
    let date = r"(?P<date>(?:[0-9]{4}\s*年\s*)?[0-9]{1,2}\s*月\s*[0-9]{1,2}\s*日|[0-9]{4}[-./][0-9]{1,2}[-./][0-9]{1,2})";
    Regex::new(&format!(r"{date}|(?P<a>{number})(?:\s*(?P<u>[万萬亿億%]))?(?:[ \t]*(?:[-~–—至到])[ \t]*(?P<b>{number})(?:\s*(?P<v>[万萬亿億%]))?)?")).unwrap()
});

fn decimal(raw: &str, unit: &str) -> String {
    let s = raw.replace(',', "");
    let (digits, scale) = s.split_once(['e', 'E']).unwrap_or((&s, "0"));
    let Ok(power) = scale.parse::<i32>() else {
        return format!("raw:{raw}{unit}");
    };
    let sign = if digits.starts_with('-') { "-" } else { "" };
    let digits = digits.trim_start_matches(['-', '+']);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let all = format!("{whole}{fraction}");
    let significant = all.trim_start_matches('0');
    let percent = if unit == "%" { "%" } else { "" };
    if significant.is_empty() {
        return format!("0{percent}");
    }
    let trimmed = significant.trim_end_matches('0');
    let power = i64::from(power) - fraction.len() as i64
        + (significant.len() - trimmed.len()) as i64
        + match unit {
            "万" | "萬" => 4,
            "亿" | "億" => 8,
            _ => 0,
        };
    format!("{sign}{trimmed}e{power}{percent}")
}

pub(super) fn values(text: &str) -> Vec<(String, String)> {
    let input = text
        .nfkc()
        .map(|c| if c == '−' { '-' } else { c })
        .collect::<String>();
    let input = POSITION.replace_all(&input, " ");
    let mut result = Vec::new();
    for c in VALUE.captures_iter(&input) {
        if let Some(date) = c.name("date") {
            let fields = date
                .as_str()
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|field| field.parse::<u32>().ok())
                .collect::<Vec<_>>();
            result.push((date.as_str().into(), format!("date:{fields:?}")));
            continue;
        }
        let u = c.name("u").map(|m| m.as_str());
        let v = c.name("v").map(|m| m.as_str());
        for (name, unit) in [("a", u.or(v)), ("b", v.or(u))] {
            if let Some(m) = c.name(name) {
                let unit = unit.unwrap_or_default();
                result.push((format!("{}{unit}", m.as_str()), decimal(m.as_str(), unit)));
            }
        }
    }
    result
}

pub(super) fn keys(text: &str) -> HashSet<String> {
    values(text).into_iter().map(|(_, key)| key).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quantities_dates_signs_ranges_and_scientific_notation() {
        for (a, b) in [
            ("３．５０", "3.5"),
            ("1,250,000", "125 万"),
            ("1.2 亿", "120000000"),
            ("１２．０ ％", "12%"),
            ("１２．０\n％", "12%"),
            ("1.5\r\n亿", "150000000"),
            ("2026年3月5日", "2026-03-05"),
            ("2026/3/5", "2026.03.05"),
            ("03月05日", "3 月 5 日"),
            ("-3.50", "−3.5"),
            ("-2.5e-3", "-0.0025"),
            ("-3--1", "-3 至 -1"),
            ("12–13%", "12%、13%"),
            ("1.2~1.5万", "12000 到 15000"),
            ("0.000", "-0"),
            ("+4E+2", "400"),
            ("3.10", "3.1"),
            ("3.5万", "３５，０００"),
            (".5", "5e-1"),
        ] {
            assert_eq!(keys(a), keys(b), "{a}");
        }
        for (a, b) in [
            ("12", "12%"),
            ("12", "112"),
            ("3.5", "-3.5"),
            ("1月2日", "1.2 亿"),
            ("2026-03-05", "3月5日"),
            ("9007199254740992", "9007199254740993"),
            ("1e99999999999999999", "1"),
            ("1.25", "1.24"),
        ] {
            assert_ne!(keys(a), keys(b), "{a}");
        }
        assert!(keys("三十五，第 3 页 [9] [A2] [B7]").is_empty());
    }
}
