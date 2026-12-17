// SPDX-License-Identifier: AGPL-3.0-only
//! 从缩写命中的附近提取全称。只接受原文中的短名称，不能生成新查询语法。
use regex::Regex;
use serde::Deserialize;
use std::collections::BTreeSet;

pub fn abbreviation(word: &str) -> bool {
    (2..=12).contains(&word.len())
        && word.bytes().all(|b| b.is_ascii_alphanumeric())
        && word.bytes().filter(u8::is_ascii_alphabetic).count() >= 2
        && ![
            "or", "pdf", "doc", "docx", "ppt", "pptx", "xls", "xlsx", "txt", "csv", "html", "png",
            "jpg",
        ]
        .iter()
        .any(|s| word.eq_ignore_ascii_case(s))
        && (word.bytes().any(|b| b.is_ascii_digit())
            || word.bytes().filter(u8::is_ascii_uppercase).count() >= 2
            || !word.bytes().any(|b| b"aeiouAEIOU".contains(&b)))
}

pub struct Window {
    pub start: usize,
    pub end: usize,
    pub definition: Option<String>,
    pub conflicting: bool,
}

pub struct Finder {
    pattern: Regex,
}

fn valid_name(term: &str, name: &str) -> bool {
    (2..=48).contains(&name.chars().count())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || " -·&".contains(c))
        && name.chars().any(char::is_alphabetic)
        && !name.starts_with('-')
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && !name.eq_ignore_ascii_case("OR")
        && !name
            .split_whitespace()
            .any(|w| w.eq_ignore_ascii_case(term))
}

fn definition(left: &str, term: &str, right: &str) -> Option<String> {
    let left = left.trim_end().trim_end_matches(['“', '"']).trim_end();
    let right = right
        .trim_start()
        .trim_start_matches(['”', '"'])
        .trim_start();
    let open = ['(', '（'];
    let close = [')', '）'];
    let candidate = if right.starts_with(open) {
        let (value, _) = right.trim_start_matches(open).split_once(close)?;
        value.trim()
    } else if right.starts_with(close) {
        let label = ["以下简称", "英文简称", "简称为", "简称", "下称"]
            .into_iter()
            .find_map(|suffix| left.strip_suffix(suffix))
            .unwrap_or(left)
            .trim_end();
        let before = label.strip_suffix(open)?.trim_end();
        let phrase = before
            .rsplit(['，', '。', '、', '；', '：', ':', ',', ';', '\n', '！'])
            .next()?
            .trim();
        let words = phrase.split_whitespace().collect::<Vec<_>>();
        if words.len() >= term.len() {
            let tail = &words[words.len() - term.len()..];
            if tail
                .iter()
                .zip(term.bytes())
                .all(|(w, b)| w.as_bytes()[0].eq_ignore_ascii_case(&b))
            {
                return Some(tail.join(" ")).filter(|s| valid_name(term, s));
            }
        }
        // 英文长名称若首字母对不上，不能把括号前最后一个单词当成全称。
        if phrase.is_ascii() {
            return None;
        }
        phrase.rsplit([' ', '的']).next()?
    } else {
        let value = [
            "全称为",
            "全称是",
            "全称",
            "是指",
            "即为",
            "又称",
            "指的是",
            "代表的是",
        ]
        .into_iter()
        .find_map(|prefix| right.strip_prefix(prefix))?;
        value
            .trim_start_matches(['为', '是', ':', '：', ' ', '“'])
            .split(['”', '，', '。', '；', '\n', '（', '(', ',', ';'])
            .next()?
            .trim()
    };
    let value = candidate.trim_start_matches("简称").trim();
    (valid_name(term, value)
        && value.chars().count() <= 32
        && ![
            "项目",
            "公司",
            "内部",
            "内部使用",
            "代码",
            "以下简称",
            "测试",
            "草稿",
            "终版",
            "初稿",
            "最新版",
            "修订版",
        ]
        .contains(&value)
        && !value.contains(['是', '了', '的', '在']))
    .then(|| value.into())
}

impl Finder {
    pub fn new(term: &str) -> Option<Self> {
        if !abbreviation(term) {
            return None;
        }
        Some(Self {
            pattern: Regex::new(&format!("(?i){term}")).ok()?,
        })
    }

    pub fn best(&self, text: &str) -> Option<Window> {
        let mut best: Option<Window> = None;
        for hit in self.pattern.find_iter(text).take(48) {
            let before = &text[..hit.start()];
            let after = &text[hit.end()..];
            if before.ends_with(|c: char| c.is_ascii_alphanumeric())
                || after.starts_with(|c: char| c.is_ascii_alphanumeric())
            {
                continue;
            }
            let start = before.char_indices().rev().nth(95).map_or(0, |(i, _)| i);
            let end = hit.end() + after.char_indices().nth(96).map_or(after.len(), |(i, _)| i);
            let definition = definition(
                &text[start..hit.start()],
                hit.as_str(),
                &text[hit.end()..end],
            );
            if let Some(previous) = &mut best {
                if let Some(found) = &previous.definition {
                    if definition
                        .as_ref()
                        .is_some_and(|other| !found.eq_ignore_ascii_case(other))
                    {
                        previous.conflicting = true;
                        break;
                    }
                    continue;
                }
                if definition.is_none() {
                    continue;
                }
            }
            best = Some(Window {
                start,
                end,
                definition,
                conflicting: false,
            });
        }
        best
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Alias {
    id: usize,
    term: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    aliases: Vec<Alias>,
}

/// 同一缩写有冲突时，保留原词。模型建议必须在实际获准发送的对应片段中出现。
pub fn alternatives(
    term: &str,
    definitions: &BTreeSet<String>,
    reply: &str,
    sources: &[&str],
) -> Vec<String> {
    if !abbreviation(term) || definitions.len() > 1 {
        return vec![];
    }
    let mut result = Vec::<String>::new();
    let mut push = |name: &str| {
        if result.len() < 3
            && valid_name(term, name)
            && !result.iter().any(|s| s.eq_ignore_ascii_case(name))
        {
            result.push(name.into());
        }
    };
    for name in definitions {
        push(name);
    }
    if let Some(answer) = super::rewrite::json_reply::<Reply>(reply, 4096) {
        for alias in answer.aliases {
            let name = alias.term.trim();
            if let Some(index) = alias.id.checked_sub(1)
                && let Some(source) = sources.get(index)
                && source.contains(name)
            {
                push(name);
            }
        }
    }
    result
        .iter()
        .filter_map(|name| super::rewrite::literal(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn definitions_are_bounded_and_checked_for_conflicts() {
        let finder = Finder::new("dsth").unwrap();
        for word in ["battery", "docx", "pdf", "OR", "..", "123", "a/b"] {
            assert!(Finder::new(word).is_none());
        }
        assert!(finder.best("XDSTH DSTH1").is_none());
        for line in [
            "动态试验台（DSTH）",
            "动态试验台（以下简称“DSTH”）",
            "dsth (动态试验台)",
            "DSTH 全称为“动态试验台”",
        ] {
            let text = format!(
                "dsth 记录。{}。{line}。{}",
                "💡".repeat(200),
                "文".repeat(200)
            );
            let hit = finder.best(&text).unwrap();
            assert_eq!(hit.definition.as_deref(), Some("动态试验台"));
            assert!(!hit.conflicting);
            let selection = &text[hit.start..hit.end];
            assert!(selection.contains(line) && selection.chars().count() <= 196);
        }
        let english = finder.best("The Dynamic System Test Hub (DSTH)").unwrap();
        assert_eq!(
            english.definition.as_deref(),
            Some("Dynamic System Test Hub")
        );
        assert!(finder.best("DSTH（2026版）").unwrap().definition.is_none());
        assert!(
            finder
                .best("动态试验台（DSTH）。电子图书馆（DSTH）。")
                .unwrap()
                .conflicting
        );
    }

    #[test]
    fn aliases_require_exact_approved_evidence_and_cannot_add_syntax() {
        let local = BTreeSet::from(["动态试验台".to_owned()]);
        let body = [
            "DSTH 与 Dynamic System Test Hub 对应。",
            "DSTH 资料中有测试平台，另有 -初稿 和 错误\"条件",
        ];
        let reply = r#"{"aliases":[{"id":1,"term":"Dynamic System Test Hub"},{"id":1,"term":"测试平台"},{"id":2,"term":"假设名称"},{"id":0,"term":"动态数据"},{"id":2,"term":"-初稿"},{"id":2,"term":"错误\"条件"},{"id":2,"term":"dsth"}]}"#;
        assert_eq!(
            alternatives("dsth", &local, reply, &body),
            ["动态试验台", r#""Dynamic System Test Hub""#]
        );
        assert_eq!(
            alternatives("dsth", &local, "无效回复", &body),
            ["动态试验台"]
        );
        assert!(alternatives("dsth", &BTreeSet::new(), reply, &[]).is_empty());
        let conflict = BTreeSet::from(["动态试验台".to_owned(), "电子图书馆".to_owned()]);
        assert!(alternatives("dsth", &conflict, reply, &body).is_empty());
        let valid = "```json\n{\"aliases\":[{\"id\":2,\"term\":\"测试平台\"}]}\n```";
        assert_eq!(
            alternatives("dsth", &BTreeSet::new(), valid, &body),
            ["测试平台"]
        );
    }
}
