// SPDX-License-Identifier: AGPL-3.0-only
//! 所有排版阈值均以当前行的字号为单位。只对连续的正文行尝试接回换行。
use regex::Regex;
use std::{collections::HashMap, sync::LazyLock};
use text::{CanonicalText, Loc, TextBuilder};

#[derive(Clone, Copy)]
pub(super) struct Glyph {
    pub c: char,
    pub index: u32,
    pub left: f32,
    pub right: f32,
    pub y: f32,
    pub em: f32,
}

fn cjk(c: char) -> bool {
    text::is_cjk(c) || ('！'..='｠').contains(&c)
}

#[derive(Default)]
pub(super) struct Page {
    recognized: bool,
    current: Vec<Glyph>,
    lines: Vec<Line>,
    pub notes: Vec<String>,
}

impl Page {
    pub fn space(&mut self, index: u32) {
        if let Some(&last) = self.current.last() {
            self.current.push(Glyph {
                c: ' ',
                left: last.right,
                index,
                ..last
            });
        }
    }

    pub fn push(&mut self, g: Glyph) {
        if let Some(last) = self.current.last() {
            let gap = g.left - last.right;
            let em = g.em.max(last.em);
            if gap > em {
                self.end_line();
            } else if last.c == ' '
                && gap < 0.5 * em
                && cjk(g.c)
                && self.current.iter().rev().nth(1).is_some_and(|x| cjk(x.c))
            {
                self.current.pop();
            }
        }
        self.current.push(g);
    }

    pub fn end_line(&mut self) {
        while self.current.last().is_some_and(|x| x.c == ' ') {
            self.current.pop();
        }
        if !self.current.is_empty() {
            self.lines
                .push(Line::new(std::mem::take(&mut self.current)));
        }
    }
}

struct Line {
    glyphs: Vec<Glyph>,
    left: f32,
    right: f32,
    y: f32,
    em: f32,
    head: f32,
}

impl Line {
    fn new(glyphs: Vec<Glyph>) -> Self {
        let first = glyphs[0];
        let has_cjk = glyphs.iter().any(|g| cjk(g.c));
        let mut counts = HashMap::new();
        let mut right = first.right;
        for g in &glyphs {
            right = right.max(g.right);
            if g.c != ' ' && (!has_cjk || cjk(g.c)) {
                *counts.entry(tenth(g.em)).or_insert(0usize) += 1;
            }
        }
        let max = counts.values().max();
        let em = glyphs
            .iter()
            .find(|g| counts.get(&tenth(g.em)) == max)
            .map_or(first.em, |g| tenth(g.em) as f32 / 10.0)
            .max(1.0);
        // 标点不可单独移到下一行，英文单词也视作一个整体。
        let mut head = first.right - first.left;
        for pair in glyphs.windows(2) {
            let (a, b) = (pair[0].c, pair[1].c);
            if b == ' '
                || (!"（(「『《〈【［[“‘{<".contains(a)
                    && !"，。、；：！？）)」』》〉】］]”’…,.;:!?}>/%·—-".contains(b)
                    && (cjk(a) || cjk(b)))
            {
                break;
            }
            head = pair[1].right - first.left;
        }
        Self {
            glyphs,
            left: first.left,
            right,
            y: first.y,
            em,
            head,
        }
    }

    fn string(&self) -> String {
        self.glyphs.iter().map(|g| g.c).collect()
    }
}

fn tenth(n: f32) -> i32 {
    (n * 10.0).round_ties_even() as i32
}

fn strip_running(pages: &mut [Page]) {
    if pages.len() < 3 {
        return;
    }
    static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").unwrap());
    for top in [true, false] {
        for _ in 0..3 {
            let mut counts = HashMap::new();
            let rows: Vec<_> = pages
                .iter()
                .map(|page| {
                    let (i, line) = page.lines.iter().enumerate().min_by(|(_, a), (_, b)| {
                        if top {
                            b.y.total_cmp(&a.y)
                        } else {
                            a.y.total_cmp(&b.y)
                        }
                    })?;
                    let key = DIGITS.replace_all(&line.string(), "#").into_owned();
                    *counts.entry(key.clone()).or_insert(0usize) += 1;
                    Some((i, key))
                })
                .collect();
            let threshold = pages.len().div_ceil(2).max(3);
            for (page, row) in pages.iter_mut().zip(rows) {
                if let Some((i, key)) = row
                    && counts[&key] >= threshold
                {
                    page.lines.remove(i);
                }
            }
        }
    }
}

fn pitches(pages: &[Page]) -> HashMap<i32, f32> {
    let mut all = HashMap::<i32, HashMap<i32, usize>>::new();
    for page in pages {
        for pair in page.lines.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            let d = a.y - b.y;
            if (a.em - b.em).abs() < 0.1 && d > 0.9 * a.em && d < 3.0 * a.em {
                *all.entry(a.em.round_ties_even() as i32)
                    .or_default()
                    .entry(tenth(d))
                    .or_default() += 1;
            }
        }
    }
    all.into_iter()
        .filter_map(|(size, counts)| {
            let total: usize = counts.values().sum();
            // macOS 宋体的 1.5 倍行距可达到 2.66 em，不能在 2.4 em 处再次截断。
            let common = counts
                .into_iter()
                .filter(|(_, n)| n * 10 >= total)
                .map(|(d, _)| d)
                .max()?;
            Some((size, common as f32 / 10.0))
        })
        .collect()
}

/// 取前后行距连续、字号相同且左侧对齐的文字块。
fn right_edge(lines: &[Line], i: usize, pitch: f32, next_page: Option<f32>) -> f32 {
    let a = &lines[i];
    let mut right = a.right;
    let mut count = 1;
    for forward in [true, false] {
        let mut j = i;
        while count < 60 {
            let Some(k) = (if forward {
                j.checked_add(1)
            } else {
                j.checked_sub(1)
            }) else {
                break;
            };
            let Some(line) = lines.get(k) else { break };
            let d = lines[k.min(j)].y - lines[k.max(j)].y;
            if d <= 0.0
                || d > pitch * 1.25
                || (a.em - line.em).abs() >= 0.1
                || (a.left - line.left).abs() >= 4.0 * a.em
            {
                break;
            }
            right = right.max(line.right);
            count += 1;
            j = k;
        }
    }
    if count == 1 {
        for line in lines {
            if (a.em - line.em).abs() < 0.1 && (a.left - line.left).abs() < 3.0 * a.em {
                right = right.max(line.right);
            }
        }
        if let Some(x) = next_page {
            right = right.max(x);
        }
    }
    right
}

fn at_edge(a: &Line, lines: &[Line], pitch: f32, bottom: bool) -> bool {
    let mut outliers = 0;
    for line in lines {
        if a.right.min(line.right) <= a.left.max(line.left) {
            continue;
        }
        let delta = if bottom { a.y - line.y } else { line.y - a.y };
        if delta > 0.5 * a.em {
            outliers += 1;
            if delta < 2.2 * pitch || outliers > 2 {
                return false;
            }
        }
    }
    true
}

fn joins(pages: &[Page], (p, i): (usize, usize), (q, j): (usize, usize), pitch: f32) -> bool {
    static BULLET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*([•●○▪■◦·\-–—*]|[（(]?[0-9a-zA-Z一二三四五六七八九十]{1,3}[.、)）])")
            .unwrap()
    });
    let (a, b) = (&pages[p].lines[i], &pages[q].lines[j]);
    let em = a.em.max(b.em);
    let dy = a.y - b.y;
    if p == q && dy.abs() <= 0.5 * em {
        let gap = b.left - a.right;
        return gap > -0.5 * em && gap < 0.35 * em;
    }
    if (a.em - b.em).abs() > 0.08 * em {
        return false;
    }
    let right = right_edge(&pages[p].lines, i, pitch, (q != p).then_some(b.right));
    if a.right + b.head <= right - 0.6 * em {
        return false;
    }
    if p == q && dy > 0.5 * em {
        if dy > (1.25 * pitch).max(2.2 * em) {
            return false;
        }
        let indent = b.left - a.left;
        return indent < 1.2 * em
            || ((a.left + a.right) - (b.left + b.right)).abs() < em
            || (indent < 4.0 * em && BULLET.is_match(&a.string()));
    }
    at_edge(a, &pages[p].lines, pitch, true) && at_edge(b, &pages[q].lines, pitch, false)
}

pub(super) fn reflow(mut pages: Vec<Page>) -> (CanonicalText, usize) {
    strip_running(&mut pages);
    let pitch = pitches(&pages);
    let mut out = TextBuilder::default();
    let mut previous: Option<(usize, usize)> = None;
    let mut count = 0;
    for (p, page) in pages.iter().enumerate() {
        for (i, line) in page.lines.iter().enumerate() {
            if let Some((q, j)) = previous {
                let a: &Line = &pages[q].lines[j];
                let step = pitch
                    .get(&(a.em.round_ties_even() as i32))
                    .copied()
                    .unwrap_or(1.6 * a.em);
                if joins(&pages, (q, j), (p, i), step) {
                    count += 1;
                    let last = a.glyphs.last().unwrap().c;
                    if last != '-' && !(cjk(last) && cjk(line.glyphs[0].c)) {
                        out.push(Loc::Whole, " ");
                    }
                } else {
                    out.boundary();
                }
            }
            for g in &line.glyphs {
                out.push(
                    if page.recognized {
                        Loc::Ocr {
                            page: p as u32,
                            box_index: g.index,
                        }
                    } else {
                        Loc::Pdf {
                            page: p as u32,
                            char_start: g.index,
                        }
                    },
                    g.c.encode_utf8(&mut [0; 4]),
                );
            }
            previous = Some((p, i));
        }
        // 批注和表单值没有正文字符号，不能为它们伪造 PDFium 坐标。
        for note in &page.notes {
            out.boundary();
            out.push(Loc::Whole, note);
            out.boundary();
            previous = None;
        }
        if page.lines.is_empty() {
            out.boundary();
            previous = None;
        }
        if out.is_partial() {
            break;
        }
    }
    (out.finish(), count)
}

/// 按相对坐标恢复行间距和缩进，每个字保留所属的行框编号。
pub fn recognized(lines: &[Vec<text::OcrLine>]) -> CanonicalText {
    let pages = lines
        .iter()
        .map(|rows| {
            let mut page = Page {
                recognized: true,
                ..Default::default()
            };
            for (i, line) in rows.iter().enumerate() {
                let [left, top, right, bottom] = line.rect.map(|v| v * 1000.);
                let step = (right - left) / line.text.chars().count().max(1) as f32;
                let em = (bottom - top).max(1.);
                for (n, c) in line.text.chars().enumerate() {
                    if c.is_whitespace() {
                        page.space(i as u32);
                        continue;
                    }
                    page.push(Glyph {
                        c,
                        index: i as u32,
                        left: left + step * n as f32,
                        right: left + step * (n + 1) as f32,
                        y: -bottom,
                        em,
                    });
                }
                page.end_line();
            }
            page
        })
        .collect();
    reflow(pages).0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(page: &mut Page, s: &str, y: f32, index: u32) {
        for (i, c) in s.chars().enumerate() {
            let left = i as f32 * 12.0;
            page.push(Glyph {
                c,
                index: index + i as u32,
                left,
                right: left + 12.0,
                y,
                em: 12.0,
            });
        }
        page.end_line();
    }

    #[test]
    fn common_pitch_includes_spaced_official_documents() {
        let mut page = Page::default();
        line(&mut page, "智慧水", 100.0, 0);
        line(&mut page, "务平台", 68.0, 5);
        line(&mut page, "办公室", 36.0, 10);
        let (doc, joins) = reflow(vec![page]);
        assert_eq!(doc.text, "智慧水务平台办公室");
        assert_eq!(joins, 2);
        assert_eq!(
            doc.loc_at(9),
            Some(Loc::Pdf {
                page: 0,
                char_start: 5
            })
        );
    }

    #[test]
    fn strips_repeated_margins_and_keeps_page_positions() {
        let pages = (0..3)
            .map(|i| {
                let mut p = Page::default();
                line(&mut p, &format!("第{i}页"), 800.0, 0);
                line(&mut p, ["上", "中", "下"][i], 500.0, 7);
                line(&mut p, "页脚", 100.0, 11);
                p
            })
            .collect();
        let (doc, joins) = reflow(pages);
        assert_eq!(doc.text, "上中下");
        assert_eq!(joins, 2);
        assert_eq!(
            doc.loc_at(6),
            Some(Loc::Pdf {
                page: 2,
                char_start: 7
            })
        );
    }

    #[test]
    fn keeps_hyphens_and_separates_notes() {
        let mut p = Page::default();
        line(&mut p, "foo-", 120.0, 0);
        line(&mut p, "Bar", 102.0, 6);
        p.notes.push("批注".into());
        let (doc, _) = reflow(vec![p]);
        assert_eq!(doc.text, "foo-Bar\n批注");
        assert_eq!(
            doc.loc_at(4),
            Some(Loc::Pdf {
                page: 0,
                char_start: 6
            })
        );
        assert_eq!(doc.loc_at(8), Some(Loc::Whole));
    }

    #[test]
    fn removes_justification_gap_and_splits_cells() {
        let mut p = Page::default();
        let g = Glyph {
            c: '兔',
            index: 0,
            left: 0.0,
            right: 12.0,
            y: 10.0,
            em: 12.0,
        };
        p.push(g);
        p.space(1);
        p.push(Glyph {
            c: '搜',
            index: 2,
            left: 13.0,
            right: 25.0,
            ..g
        });
        p.push(Glyph {
            c: '乙',
            index: 3,
            left: 50.0,
            right: 62.0,
            ..g
        });
        p.end_line();
        let (doc, _) = reflow(vec![p]);
        assert_eq!(doc.text, "兔搜\n乙");
        assert_eq!(
            doc.loc_at(3),
            Some(Loc::Pdf {
                page: 0,
                char_start: 2
            })
        );
    }
}

#[test]
fn ocr_lines_share_layout_rules_and_keep_distinct_box_ids() {
    let rows = ["高温电", "解液"]
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let y = i as f32 * 0.06;
            text::OcrLine {
                text: s.to_string(),
                conf: 0.99,
                rect: [0.1, y, 0.22, y + 0.04],
            }
        })
        .collect();
    let doc = recognized(&[rows]);
    assert_eq!(doc.text, "高温电解液");
    assert_eq!(
        doc.loc_at(0),
        Some(Loc::Ocr {
            page: 0,
            box_index: 0
        })
    );
    assert_eq!(
        doc.loc_at("高温电".len()),
        Some(Loc::Ocr {
            page: 0,
            box_index: 1
        })
    );
}
