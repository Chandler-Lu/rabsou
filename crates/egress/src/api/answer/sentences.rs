// SPDX-License-Identifier: AGPL-3.0-only
//! 内部保留 UTF-8 区间供复核；界面按 UTF-16 码元切片。
use super::{Reference, numbers};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, ops::Range, sync::LazyLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Supported,
    Partial,
    Unsupported,
}

#[derive(Clone, Serialize)]
pub struct Sentence {
    pub start: usize,
    pub end: usize,
    pub ids: Vec<String>,
    pub verdict: Verdict,
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<&'static str>,
    #[serde(skip)]
    pub bytes: Range<usize>,
}

pub(super) static CITATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[([ABP]?[0-9]+)\]").unwrap());

// 将模型常用的成组编号还原为独立标记。保留每个编号，后续仍逐个检查。
pub(super) fn normalize_citations(text: &str) -> String {
    static LIST: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^[ \t]*[1-9][0-9]?(?:[.．)）][ \t]+|、[ \t]*)").unwrap());
    static GROUP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"[\[【［][ \t]*([ABP]?[0-9]+(?:[ \t]*[,，、][ \t]*[ABP]?[0-9]+)*)[ \t]*[\]】］]",
        )
        .unwrap()
    });
    // 多行有序列表的序号只控制排版，不参与原文数值校验。
    let body = if LIST.find_iter(text).nth(1).is_some() {
        LIST.replace_all(text, "• ")
    } else {
        std::borrow::Cow::Borrowed(text)
    };
    GROUP
        .replace_all(&body, |caps: &regex::Captures<'_>| {
            caps[1]
                .split([',', '，', '、'])
                .map(|n| format!("[{}]", n.trim()))
                .collect::<String>()
        })
        .into_owned()
}

static AFTER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[ \t]*\[[AB]?[0-9]+\])+").unwrap());

fn boundaries(text: &str) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut from = 0;
    let mut at = 0;
    let mut segment = 0;
    while at < text.len() {
        let c = text[at..].chars().next().unwrap();
        at += c.len_utf8();
        let stop = match c {
            '。' | '！' | '？' | '!' | '?' => {
                at = text.len()
                    - text[at..]
                        .trim_start_matches(['。', '！', '？', '!', '?'])
                        .len();
                true
            }
            '\n' => {
                at = text.len() - text[at..].trim_start_matches('\n').len();
                true
            }
            '.' => text[at..].chars().next().is_none_or(char::is_whitespace),
            _ => false,
        };
        if !stop && at < text.len() {
            continue;
        }
        if stop && let Some(ids) = AFTER.find(&text[at..]) {
            at += ids.end();
        }
        if text[segment..at].trim().is_empty() {
            if let Some(last) = ranges.last_mut() {
                last.end = at;
                from = at;
            }
        } else {
            ranges.push(from..at);
            from = at;
        }
        segment = at;
    }
    ranges
}

pub fn sentences(text: &str, question: &str, sources: &[Reference]) -> Vec<Sentence> {
    check_ranges(text, question, sources, boundaries(text))
}

pub(super) fn check_ranges(
    text: &str,
    question: &str,
    sources: &[Reference],
    ranges: Vec<Range<usize>>,
) -> Vec<Sentence> {
    let question = numbers::keys(question);
    let facts = sources
        .iter()
        .map(|r| (r.id.as_str(), numbers::keys(&r.body)))
        .collect::<HashMap<_, _>>();
    let mut offset = 0;
    ranges
        .into_iter()
        .map(|bytes| {
            let line = &text[bytes.clone()];
            let start = offset;
            offset += line.encode_utf16().count();
            let mut ids = Vec::new();
            let mut invalid = false;
            for caps in CITATION.captures_iter(line) {
                let id = &caps[1];
                if facts.contains_key(id) {
                    if !ids.iter().any(|v| v == id) {
                        ids.push(id.to_string())
                    }
                } else {
                    invalid = true
                }
            }
            let abstain = matches!(
                line.trim(),
                "没有找到依据" | "没有找到依据。" | "没有找到依据."
            );
            let mut reason = None;
            let mut verdict = Verdict::Supported;
            if invalid || (ids.is_empty() && !abstain) {
                verdict = Verdict::Unsupported;
            } else if let Some((raw, _)) = numbers::values(line).into_iter().find(|(_, v)| {
                !question.contains(v) && !ids.iter().any(|id| facts[id.as_str()].contains(v))
            }) {
                verdict = Verdict::Unsupported;
                reason = Some(format!("数值 {raw} 未在出处中找到"));
            }
            Sentence {
                start,
                end: offset,
                bytes,
                ids,
                verdict,
                reason,
                group: None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn reference(id: &str, body: &str) -> Reference {
        Reference {
            id: id.into(),
            body: body.into(),
            ..Default::default()
        }
    }
    #[test]
    fn list_labels_do_not_split_claims_or_hide_numbers() {
        let text = normalize_citations("1. 预算 3.5 万元【32】。\n2. 用时 90 天［33］。");
        let refs = [
            reference("32", "预算35000元"),
            reference("33", "用时 60 天"),
        ];
        let rows = sentences(&text, "", &refs);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].verdict, Verdict::Supported);
        assert_eq!(rows[1].reason.as_deref(), Some("数值 90 未在出处中找到"));
    }

    #[test]
    fn punctuation_utf16_abstention_and_mixed_citations() {
        let text = "😀甲。[1][2]\n乙[3]。丙[0][1]。丁？！ 没有找到依据。\n";
        let rows = sentences(text, "", &[reference("1", ""), reference("2", "")]);
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].end, 11);
        assert_eq!(rows[0].ids, ["1", "2"]);
        assert_eq!(rows[1].start, 11);
        assert_eq!(rows[4].end, text.encode_utf16().count());
        use Verdict::*;
        assert_eq!(
            rows.iter().map(|r| r.verdict).collect::<Vec<_>>(),
            [Supported, Unsupported, Unsupported, Unsupported, Supported]
        );
        for line in [
            "3.5[1]. Next [1].",
            "甲。[1]下一句[2]。",
            "甲！ [1][2]乙。",
            "甲！\n\n乙[1]",
        ] {
            let ranges = boundaries(line);
            assert_eq!(ranges.len(), 2);
            assert_eq!(
                ranges.into_iter().map(|r| &line[r]).collect::<String>(),
                line
            );
        }
    }
    #[test]
    fn only_question_and_cited_passages_support_numbers() {
        let refs = [
            reference("1", "共 1,250,000 元，增长 12%，范围 -3 到 -1。"),
            reference("2", "95.2%"),
        ];
        let rows = sentences(
            "2025 年第 3 页共 125 万元[1]。增长 12[1]。增长 95.2%[1]。范围 -3 到 -1[1]。增长 95.2%[1][2]。",
            "2025 年？",
            &refs,
        );
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[2].reason.as_deref(), Some("数值 95.2% 未在出处中找到"));
        use Verdict::*;
        assert_eq!(
            rows.iter().map(|s| s.verdict).collect::<Vec<_>>(),
            [Supported, Unsupported, Unsupported, Supported, Supported]
        );
    }
}
