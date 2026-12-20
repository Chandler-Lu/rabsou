// SPDX-License-Identifier: AGPL-3.0-only
//! 两侧的正则命中各自有序且互不重叠。分别从两侧寻找最近邻，保留所有参与配对的命中。
use std::{
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};

struct Span {
    bytes: Range<usize>,
    line: usize,
    started: usize,
    finished: usize,
}

// 在两个边界之间只向前走。截断连续的字母数字时，间隔内的片段也算一个单位。
#[derive(Default)]
struct Cursor {
    at: usize,
    line: usize,
    units: usize,
    in_word: bool,
}

fn han(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x323af)
}

fn word(c: char) -> bool {
    c.is_alphanumeric() && !han(c)
}

impl Cursor {
    fn advance(&mut self, text: &str, end: usize) {
        for c in text[self.at..end].chars() {
            self.line += usize::from(c == '\n');
            let next = word(c);
            self.units += usize::from(han(c) || (next && !self.in_word));
            self.in_word = next;
        }
        self.at = end;
    }

    fn spans(text: &str, ranges: impl Iterator<Item = Range<usize>>) -> Vec<Span> {
        let mut cursor = Self::default();
        ranges
            .map(|bytes| {
                cursor.advance(text, bytes.start);
                let started = cursor.units;
                cursor.advance(text, bytes.end);
                let continued =
                    cursor.in_word && text[bytes.end..].chars().next().is_some_and(word);
                Span {
                    bytes,
                    line: cursor.line,
                    started,
                    finished: cursor.units - usize::from(continued),
                }
            })
            .collect()
    }
}

fn close(a: &Span, b: &Span, max: usize) -> bool {
    a.line == b.line
        && (a.bytes.end >= b.bytes.start || b.started.saturating_sub(a.finished) <= max)
}

fn paired<'a>(
    a: &'a [Span],
    b: &'a [Span],
    max: usize,
    stop: Option<&'a AtomicBool>,
) -> impl Iterator<Item = Range<usize>> + 'a {
    let mut j = 0;
    a.iter()
        .take_while(move |_| !stop.is_some_and(|s| s.load(Ordering::Relaxed)))
        .filter_map(move |item| {
            while j < b.len() && b[j].bytes.start < item.bytes.start {
                j += 1;
            }
            ((j > 0 && close(&b[j - 1], item, max)) || (j < b.len() && close(item, &b[j], max)))
                .then(|| item.bytes.clone())
        })
}

pub(super) fn find(
    text: &str,
    left: impl Iterator<Item = Range<usize>>,
    right: impl Iterator<Item = Range<usize>>,
    max: usize,
    highlight: bool,
    stop: Option<&AtomicBool>,
) -> Vec<Range<usize>> {
    let mut left = left.peekable();
    let mut right = right.peekable();
    if left.peek().is_none() || right.peek().is_none() {
        return Vec::new();
    }
    let a = Cursor::spans(text, left);
    let b = Cursor::spans(text, right);
    let mut first = paired(&a, &b, max, stop).peekable();
    if !highlight {
        return first.collect();
    }
    let mut second = paired(&b, &a, max, stop).peekable();
    let mut ranges = Vec::new();
    while let (Some(x), Some(y)) = (first.peek(), second.peek()) {
        match (x.start, x.end).cmp(&(y.start, y.end)) {
            std::cmp::Ordering::Less => ranges.push(first.next().unwrap()),
            std::cmp::Ordering::Greater => ranges.push(second.next().unwrap()),
            std::cmp::Ordering::Equal => {
                ranges.push(first.next().unwrap());
                second.next();
            }
        }
    }
    ranges.extend(first);
    ranges.extend(second);
    ranges
}

#[cfg(test)]
mod tests {
    use crate::{Engine, Flags, Input, parse, parse_with_distance};
    use std::sync::atomic::AtomicBool;

    #[test]
    fn grammar_limits_and_highlights() {
        let plain = Flags::default();
        let count = |q: &str, s: &str| parse(q, plain).unwrap().passage_matches(s).1;
        for bad in [
            "NEAR x",
            "x NEAR",
            "x NEAR y NEAR z",
            "x NEAR/ y",
            "x NEAR/0 y",
            "x NEAR/101 y",
            "x NEAR/+2 y",
            "-x NEAR y",
            "x NEAR -y",
            "x NEAR OR y",
            "x OR NEAR y",
        ] {
            assert!(parse(bad, plain).is_err(), "{bad}");
        }
        for gap in ["（60 ℃）下的", "ＡＢＣ ２０２６，后", " a1b 甲-乙 "] {
            let text = format!("高温{gap}电解液");
            assert_eq!(count("高温 NEAR/3 电解液", &text), 1);
            assert_eq!(count("电解液 NEAR/2 高温", &text), 0);
        }
        assert_eq!(count("甲 NEAR/1 乙", "甲💡（！）－※、·乙"), 1);
        assert_eq!(count("ab NEAR/1 bc", "abc"), 1);
        assert_eq!(count("甲 NEAR 乙", "甲\n乙"), 0);
        assert_eq!(
            count("“annual report” NEAR/1 2026 OR 摘要", "2026 annual report"),
            1
        );
        assert_eq!(count("甲 NEAR 乙 OR 丙 丁", "丙 丁"), 2);
        assert_eq!(count("near", "near"), 1);
        assert_eq!(count("\"NEAR\"", "near"), 1);
        assert_eq!(
            parse_with_distance("a NEAR b", plain, 1)
                .unwrap()
                .passage_matches("a 甲乙 b"),
            (0, 0)
        );
        let q = parse(
            "a NEAR b",
            Flags {
                case: true,
                word: true,
                ..plain
            },
        )
        .unwrap();
        assert_eq!(q.passage_matches("ax b\nA b\na B\nx a b"), (1, 1));
        let text = "😀乙 甲 乙\n乙";
        let q = parse("甲 NEAR/1 乙", plain).unwrap();
        assert_eq!(
            q.counts(text, Some(&AtomicBool::new(false)))
                .unwrap()
                .as_slice(),
            [1]
        );
        assert_eq!(q.snippet(text, false).marks, [(2, 3), (4, 5), (6, 7)]);
        let name = parse(
            "甲 NEAR/1 乙",
            Flags {
                name_only: true,
                ..plain
            },
        )
        .unwrap();
        assert!(name.scan("甲乙.pdf", None).is_some());
        assert!(name.scan("甲.pdf", Some("甲乙")).is_none());
        assert_eq!(name.name_snippet("甲.乙").marks, [(0, 1), (2, 3)]);
    }

    #[test]
    fn compare_one_thousand_near_queries() -> anyhow::Result<()> {
        let mut seed = 20270105u64;
        let mut pick = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as usize % n
        };
        let words = [
            "甲",
            "乙",
            "丙",
            "高温",
            "电解液",
            "pH",
            "Na",
            "12",
            "345",
            "５",
            "a",
            "b",
        ];
        let gaps = [" ", "", "（", " ℃）下的", "😀", "--", "\n", "＊"];
        let docs: Vec<String> = (0..24)
            .map(|_| {
                (0..32)
                    .map(|_| format!("{}{}", words[pick(words.len())], gaps[pick(gaps.len())]))
                    .collect()
            })
            .collect();
        let dir = tempfile::tempdir()?;
        let engine = Engine::build(dir.path(), docs.iter().map(|s| Input::plain(s)))?;
        let units = regex::Regex::new(r"\p{Han}|[A-Za-z0-9０-９]+")?;
        let stop = AtomicBool::new(false);
        let mut comparisons = 0;
        for _ in 0..1000 {
            let line = docs[pick(docs.len())]
                .lines()
                .filter(|s| !s.is_empty())
                .max_by_key(|s| s.len())
                .unwrap();
            let samples: Vec<_> = words.iter().filter(|w| line.contains(*w)).collect();
            let left = *samples[pick(samples.len())];
            let right = *samples[pick(samples.len())];
            let max = [1, 3, 10, 30][pick(4)];
            let flags = Flags {
                case: pick(2) == 0,
                word: pick(2) == 0,
                ..Default::default()
            };
            let q = parse(&format!("{left} NEAR/{max} {right}"), flags).unwrap();
            assert_eq!(engine.search(&q)?, engine.full_scan(&q)?);
            let a = parse(left, flags).unwrap();
            let b = parse(right, flags).unwrap();
            for doc in &docs {
                let mut marks = Vec::new();
                let mut count = 0;
                let positions: Vec<_> = b.preview_ranges(doc, &stop).collect();
                for x in a.preview_ranges(doc, &stop) {
                    let mut found = false;
                    for y in &positions {
                        let between = if x.end <= y.start {
                            &doc[x.end..y.start]
                        } else if y.end <= x.start {
                            &doc[y.end..x.start]
                        } else {
                            ""
                        };
                        if !between.contains('\n') && units.find_iter(between).count() <= max {
                            found = true;
                            marks.extend([(x.start, x.end), (y.start, y.end)]);
                        }
                    }
                    count += usize::from(found);
                }
                marks.sort_unstable();
                marks.dedup();
                assert_eq!(q.passage_matches(doc).1, count);
                assert_eq!(
                    q.preview_ranges(doc, &stop)
                        .map(|r| (r.start, r.end))
                        .collect::<Vec<_>>(),
                    marks
                );
                comparisons += 1;
            }
        }
        println!("近邻查询=1000 两两核对={comparisons} 不一致=0");
        Ok(())
    }
}
