// SPDX-License-Identifier: AGPL-3.0-only
//! 在同一索引快照内核对整篇正文，裁剪后一次性换算界面的 UTF-16 坐标。
use crate::{Engine, Query};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use text::{CanonicalText, Loc};

const CONTEXT: usize = 200 * 1024;
const MAX_SPANS: usize = 2000;

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    #[default]
    Center,
    Before,
    After,
}

#[derive(Default)]
pub struct PreviewRequest {
    pub around: Option<usize>,
    pub hit_index: Option<usize>,
    pub direction: Direction,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub text: String,
    pub offset: usize,
    pub more: bool,
    pub partial: bool,
    pub low_confidence: Vec<u32>,
    pub marks: Vec<(usize, usize)>,
    /// 与 marks 一一对应的全文命中序号，跨窗口的同一命中仍使用同一编号。
    pub ordinals: Vec<usize>,
    pub locs: Vec<LocRange>,
}

#[derive(Serialize, Debug)]
pub struct LocRange {
    pub start: usize,
    pub end: usize,
    pub label: String,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heading: Option<u8>,
}

impl Engine {
    /// 在核对命中的同一事务内读取原文和出处。
    pub fn read_preview<T>(
        &self,
        id: i64,
        read: impl FnOnce(&store::Reader, i64) -> Result<T>,
    ) -> Result<T> {
        ensure!(self.lengths.contains_key(&id), "原文已更新");
        if let Some(db) = &self.snapshot {
            let db = db.lock().map_err(|_| anyhow::anyhow!("原文读取中断"))?;
            read(&db, id)
        } else {
            read(&store::Reader::open(&self.path)?, id)
        }
    }

    pub(super) fn preview_document(&self, id: i64) -> Result<CanonicalText> {
        if let Some(cache) = &self.memory {
            return cache
                .get(id)
                .ok_or_else(|| anyhow::anyhow!("正文尚未就绪"))?
                .unpack();
        }
        self.read_preview(id, store::Reader::encoded_document)?
            .decode()
    }

    pub fn content_hash(&self, id: i64) -> Result<[u8; 32]> {
        self.read_preview(id, store::Reader::content_hash)
    }

    pub fn preview(
        &self,
        query: &Query,
        text_id: i64,
        has_hits: bool,
        request: PreviewRequest,
        stop: &AtomicBool,
    ) -> Result<Preview> {
        let doc = self.preview_document(text_id)?;
        let mut preview = window(&doc, query, has_hits && !query.name_only(), request, stop)?;
        if doc
            .spans
            .iter()
            .any(|s| matches!(s.loc, Loc::Ocr { .. } | Loc::Embedded { .. }))
        {
            preview.low_confidence =
                self.read_preview(text_id, store::Reader::low_confidence_pages)?;
        }
        Ok(preview)
    }
}

fn cell(mut col: u32, row: u32) -> String {
    let mut letters = Vec::new();
    loop {
        letters.push((b'A' + (col % 26) as u8) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    format!(
        "{}{}",
        letters.into_iter().rev().collect::<String>(),
        row + 1
    )
}

fn describe(loc: Loc, sheets: &[String], start: usize, end: usize) -> LocRange {
    let mut page = None;
    let mut level = None;
    let (kind, label) = match loc {
        Loc::Line { line } => ("line", (line + 1).to_string()),
        Loc::Para { index, heading } => {
            if heading > 0 {
                level = Some(heading);
            }
            ("paragraph", format!("第 {} 段", index + 1))
        }
        Loc::Cell { sheet, row, col } => {
            let name = sheets.get(sheet as usize).map_or("工作表", String::as_str);
            ("cell", format!("{name}!{}", cell(col, row)))
        }
        Loc::Slide { slide, notes, .. } => {
            page = Some(slide);
            if notes {
                ("notes", format!("第 {} 张 · 备注", slide + 1))
            } else {
                ("slide", format!("第 {} 张幻灯片", slide + 1))
            }
        }
        Loc::Pdf { page: p, .. } | Loc::Ocr { page: p, .. } => {
            page = Some(p);
            ("page", format!("第 {} 页", p + 1))
        }
        Loc::Embedded { ordinal, .. } => {
            page = Some(ordinal);
            ("embedded", format!("图片中的文字 {}", ordinal + 1))
        }
        Loc::Whole => ("text", String::new()),
    };
    LocRange {
        start,
        end,
        kind,
        label,
        page,
        heading: level,
    }
}

fn byte_at(text: &str, units: usize) -> usize {
    let mut count = 0;
    for (i, ch) in text.char_indices() {
        count += ch.len_utf16();
        if count > units {
            return i;
        }
    }
    text.len()
}

// 桌面预览使用窗口内的 UTF-16 位置，按段引用使用全文字节位置。
fn locations(
    doc: &CanonicalText,
    start: usize,
    end: usize,
    offset: impl Fn(usize) -> usize,
) -> Vec<LocRange> {
    let source = &doc.text;
    let mut locs: Vec<LocRange> = Vec::new();
    let first = doc
        .spans
        .partition_point(|s| s.start as usize <= start)
        .saturating_sub(1);
    for (i, span) in doc.spans.iter().enumerate().skip(first) {
        let a = (span.start as usize).max(start);
        if a >= end {
            break;
        }
        let b = doc
            .spans
            .get(i + 1)
            .map_or(end, |s| (s.start as usize).min(end));
        if let Some(last) = locs.last_mut() {
            // 换行由规范文本单列；PDF 同一页的连续位置可能被拆成许多小片段。
            if span.loc == Loc::Whole && &source[a..b] == "\n"
                || matches!(span.loc, Loc::Pdf {page,..} | Loc::Ocr {page,..} if last.kind == "page" && last.page == Some(page))
            {
                last.end = offset(b);
                continue;
            }
        }
        locs.push(describe(span.loc, &doc.sheet_names, offset(a), offset(b)));
    }
    if locs.is_empty() && start < end {
        locs.push(describe(Loc::Whole, &[], offset(start), offset(end)));
    }
    locs
}

#[derive(Serialize)]
pub struct Part<'a> {
    location: String,
    text: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Passage<'a> {
    offset: usize,
    next_offset: Option<usize>,
    parts: Vec<Part<'a>>,
}

/// 有查询时从首处正文命中前取一小段。续读使用全文 UTF-16 码元偏移。
pub fn passage<'a>(
    doc: &'a CanonicalText,
    query: Option<&Query>,
    offset: usize,
    limit: usize,
) -> Result<Passage<'a>> {
    ensure!(limit > 0, "长度必须大于零");
    let text = &doc.text;
    let from = byte_at(text, offset);
    ensure!(text[..from].encode_utf16().count() == offset, "偏移无效");
    let start = if let Some(q) = query {
        let hit = q
            .preview_ranges(text, &AtomicBool::new(false))
            .find(|range| range.start >= from)
            .ok_or_else(|| anyhow::anyhow!("找不到该命中"))?;
        let mut start = hit.start;
        for (pos, _) in text[from..hit.start]
            .char_indices()
            .rev()
            .take((limit / 4).min(60))
        {
            start = from + pos;
        }
        start
    } else {
        from
    };
    let actual = offset + text[from..start].encode_utf16().count();
    let end = start
        + text[start..]
            .char_indices()
            .nth(limit)
            .map_or(text.len() - start, |(i, _)| i);
    let parts = locations(doc, start, end, |byte| byte)
        .into_iter()
        .map(|loc| Part {
            location: match loc.kind {
                "line" => format!("第 {} 行", loc.label),
                "text" => "全文".to_owned(),
                _ => loc.label,
            },
            text: &text[loc.start..loc.end],
        })
        .collect();
    Ok(Passage {
        offset: actual,
        next_offset: (end < text.len()).then(|| actual + text[start..end].encode_utf16().count()),
        parts,
    })
}

fn window(
    doc: &CanonicalText,
    query: &Query,
    has_hits: bool,
    req: PreviewRequest,
    stop: &AtomicBool,
) -> Result<Preview> {
    let source = &doc.text;
    let matches = || query.preview_ranges(source, stop).enumerate();
    let center = if let Some(at) = req.around {
        byte_at(source, at)
    } else if has_hits {
        matches()
            .nth(req.hit_index.unwrap_or_default())
            .ok_or_else(|| anyhow::anyhow!("找不到该命中"))?
            .1
            .start
    } else {
        0
    };
    ensure!(!stop.load(Ordering::Relaxed), "查询已取消");
    let pivot = doc.spans.partition_point(|s| s.start as usize <= center);
    let mut start = source.ceil_char_boundary(center.saturating_sub(CONTEXT));
    let mut end = source.floor_char_boundary((center + CONTEXT).min(source.len()));
    // 很多极短行也会产生大量位置记录，限制单次传给界面的段数，后续可继续读。
    if pivot > MAX_SPANS {
        start = start.max(doc.spans[pivot - MAX_SPANS].start as usize);
    }
    if let Some(span) = doc.spans.get(pivot + MAX_SPANS) {
        end = end.min(span.start as usize);
    }
    match req.direction {
        Direction::Before => end = center,
        Direction::After => start = center,
        Direction::Center => {}
    }
    if start > 0
        && let Some(newline) = source[start..center].find('\n')
        && newline < 4096
    {
        start += newline + 1;
    }
    if end < source.len()
        && let Some(newline) = source[center..end].rfind('\n')
        && end - center - newline < 4096
    {
        end = center + newline + 1;
    }
    let mut ranges = Vec::new();
    if has_hits {
        // 词频极高时缩短窗口，避免一次向界面发送数十万个匹配。
        for (ordinal, range) in matches() {
            if range.start >= end {
                break;
            }
            if range.end <= start {
                continue;
            }
            if ranges.len() >= 4096 {
                if range.start < center {
                    start = start.max(range.start);
                    ranges.retain(|(_, b, _)| *b > start);
                } else if range.start > center {
                    end = range.start;
                    break;
                }
            }
            ranges.push((range.start, range.end, ordinal));
        }
    }
    ensure!(!stop.load(Ordering::Relaxed), "查询已取消");
    let part = &source[start..end];
    let mut units = vec![0u32; part.len() + 1];
    let mut n = 0;
    for (i, ch) in part.char_indices() {
        units[i] = n;
        n += ch.len_utf16() as u32;
    }
    units[part.len()] = n;
    let offset = |byte: usize| units[byte.clamp(start, end) - start] as usize;
    let mut marks = Vec::new();
    let mut ordinals = Vec::new();
    for (a, b, i) in ranges {
        if a < end && b > start {
            marks.push((offset(a), offset(b)));
            ordinals.push(i);
        }
    }

    let locs = locations(doc, start, end, offset);
    Ok(Preview {
        text: part.to_owned(),
        offset: source[..start].encode_utf16().count(),
        more: end < source.len(),
        partial: doc.partial,
        low_confidence: vec![],
        marks,
        ordinals,
        locs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Flags, parse};
    use text::TextBuilder;

    fn show(doc: &CanonicalText, pattern: &str, req: PreviewRequest) -> Preview {
        let q = parse(
            pattern,
            Flags {
                regex: true,
                ..Default::default()
            },
        )
        .unwrap();
        window(doc, &q, true, req, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn utf16_matches_and_lines_include_surrogates_and_skipped_blank_lines() {
        let doc = CanonicalText::from_lines("😀中文🚀甲\n\n𠮷乙😀乙");
        let p = show(&doc, "中文🚀|乙", Default::default());
        assert_eq!(p.marks, [(2, 6), (10, 11), (13, 14)]);
        assert_eq!(p.ordinals, [0, 1, 2]);
        assert_eq!((p.locs[0].end, p.locs[1].start, p.locs[1].end), (8, 8, 14));
        assert_eq!(p.locs[1].label, "3");
        assert_eq!(
            show(&doc, "(?s)甲.*乙", Default::default()).marks,
            [(6, 14)]
        );
        assert_eq!(byte_at("😀乙", 1), 0);
        assert_eq!(byte_at("😀乙", 2), 4);
    }

    #[test]
    fn overlap_word_boundaries_and_filename_only() {
        let doc = CanonicalText::from_lines("asset 中文set测试 set");
        let query = parse(
            "set OR 中文set",
            Flags {
                word: true,
                ..Default::default()
            },
        )
        .unwrap();
        let stop = AtomicBool::new(false);
        let p = window(&doc, &query, true, Default::default(), &stop).unwrap();
        assert_eq!(p.marks, [(6, 11), (8, 11), (14, 17)]);
        assert!(
            window(&doc, &query, false, Default::default(), &stop)
                .unwrap()
                .marks
                .is_empty()
        );
        stop.store(true, Ordering::Relaxed);
        assert!(window(&doc, &query, true, Default::default(), &stop).is_err());
    }

    #[test]
    fn sheet_address_heading_slide_notes_and_pdf_pages() {
        let mut b = TextBuilder::with_sheets(vec!["表😀".into()]);
        for loc in [
            Loc::Cell {
                sheet: 0,
                row: 6,
                col: 27,
            },
            Loc::Para {
                index: 4,
                heading: 2,
            },
            Loc::Slide {
                slide: 1,
                shape: 0,
                notes: true,
            },
            Loc::Pdf {
                page: 0,
                char_start: 2,
            },
        ] {
            b.boundary();
            b.push(loc, "中文😀");
        }
        b.push(
            Loc::Pdf {
                page: 0,
                char_start: 88,
            },
            "下",
        );
        b.push(
            Loc::Pdf {
                page: 1,
                char_start: 0,
            },
            "页",
        );
        let p = show(&b.finish(), "下页", Default::default());
        assert_eq!(p.locs.len(), 5);
        assert_eq!(p.locs[0].label, "表😀!AB7");
        assert_eq!(p.locs[1].heading, Some(2));
        assert_eq!(p.locs[2].kind, "notes");
        assert_eq!(p.locs[2].page, Some(1));
        assert_eq!(p.locs[3].end, 20);
        assert_eq!(p.locs[4].label, "第 2 页");
        assert_eq!(p.marks, [(19, 21)]);
    }

    #[test]
    fn windows_join_without_lost_bytes_or_false_anchors() {
        let chunk = "😀中".repeat(35000);
        let doc = CanonicalText::from_lines(&format!("甲{chunk}乙{chunk}丙"));
        let p = show(
            &doc,
            "^甲|乙|丙$",
            PreviewRequest {
                hit_index: Some(1),
                ..Default::default()
            },
        );
        assert!(p.text.len() <= 2 * CONTEXT && p.offset > 0 && p.more);
        assert_eq!(p.ordinals, [1]);
        assert_eq!(p.offset + p.marks[0].0, 105001);
        let left = show(
            &doc,
            "^甲|乙|丙$",
            PreviewRequest {
                around: Some(p.offset),
                direction: Direction::Before,
                ..Default::default()
            },
        );
        let right = show(
            &doc,
            "^甲|乙|丙$",
            PreviewRequest {
                around: Some(p.offset + p.text.encode_utf16().count()),
                direction: Direction::After,
                ..Default::default()
            },
        );
        assert_eq!(left.marks, [(0, 1)]);
        assert_eq!(right.ordinals, [2]);
        assert!(!right.more);
        assert!(left.text + &p.text + &right.text == doc.text);
        let cross = show(&doc, "(?s)甲.*丙", Default::default());
        assert_eq!(cross.marks, [(0, cross.text.encode_utf16().count())]);
        let rest = show(
            &doc,
            "(?s)甲.*丙",
            PreviewRequest {
                around: Some(cross.text.encode_utf16().count()),
                direction: Direction::After,
                ..Default::default()
            },
        );
        assert_eq!(rest.marks, [(0, rest.text.encode_utf16().count())]);
        assert_eq!(rest.ordinals, [0]);
    }

    #[test]
    fn dense_matches_remain_navigable() {
        let doc = CanonicalText::from_lines(&"甲".repeat(15000));
        let p = show(
            &doc,
            "甲",
            PreviewRequest {
                hit_index: Some(8000),
                ..Default::default()
            },
        );
        assert!(p.ordinals.contains(&8000) && p.more && p.offset > 0);
        assert_eq!(p.offset, p.ordinals[0]);
        assert_eq!(p.marks.len(), p.text.chars().count());
    }
}
