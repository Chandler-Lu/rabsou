// SPDX-License-Identifier: AGPL-3.0-only
use crate::{Engine, Query};
use anyhow::{Result, ensure};
use std::{
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};
use text::{CanonicalText, Loc};

#[derive(Debug, PartialEq)]
pub struct PdfRun {
    pub ordinal: usize,
    pub chars: Range<usize>,
}

impl Engine {
    /// 同一文字框命中多个关键词时保留各自的跳转编号。
    pub fn ocr_boxes(
        &self,
        query: &Query,
        id: i64,
        page: u32,
        stop: &AtomicBool,
    ) -> Result<Vec<(usize, [f32; 4])>> {
        let doc = self.preview_document(id)?;
        let segments = doc
            .spans
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let (Loc::Ocr { page: p, box_index }
                | Loc::Embedded {
                    ordinal: p,
                    box_index,
                }) = s.loc
                else {
                    return None;
                };
                (page == p).then(|| {
                    (
                        s.start as usize,
                        doc.spans
                            .get(i + 1)
                            .map_or(doc.text.len(), |s| s.start as usize),
                        box_index as usize,
                    )
                })
            })
            .collect::<Vec<_>>();
        if segments.is_empty() {
            return Ok(Vec::new());
        }
        let lines = self
            .read_preview(id, |db, id| db.recognized_page(id, page))?
            .ok_or_else(|| anyhow::anyhow!("找不到文字框"))?;
        let mut marks = Vec::new();
        for (ordinal, hit) in query.preview_ranges(&doc.text, stop).enumerate() {
            let start = segments.partition_point(|&(_, end, _)| end <= hit.start);
            for &(a, _, index) in &segments[start..] {
                if a >= hit.end {
                    break;
                }
                if let Some(line) = lines.get(index) {
                    marks.push((ordinal, line.rect));
                }
            }
        }
        ensure!(!stop.load(Ordering::Relaxed), "查询已取消");
        Ok(marks)
    }

    pub fn pdf_runs(
        &self,
        query: &Query,
        id: i64,
        page: u32,
        stop: &AtomicBool,
    ) -> Result<Vec<PdfRun>> {
        let doc = self.preview_document(id)?;
        let runs = intersect(&doc, page, query.preview_ranges(&doc.text, stop));
        ensure!(!stop.load(Ordering::Relaxed), "查询已取消");
        Ok(runs)
    }
}

struct Segment {
    cursor: usize,
    end: usize,
    glyph: usize,
}

// 命中以 UTF-8 字节为单位，页面按 PDFium 字符编号。插入的空格、段落和批注没有字形。
fn intersect(
    doc: &CanonicalText,
    page: u32,
    hits: impl Iterator<Item = Range<usize>>,
) -> Vec<PdfRun> {
    let mut segments = Vec::new();
    for (i, span) in doc.spans.iter().enumerate() {
        if let Loc::Pdf {
            page: p,
            char_start,
        } = span.loc
            && page == p
        {
            segments.push(Segment {
                cursor: span.start as usize,
                end: doc
                    .spans
                    .get(i + 1)
                    .map_or(doc.text.len(), |s| s.start as usize),
                glyph: char_start as usize,
            });
        }
    }
    let mut runs = Vec::new();
    let Some(limit) = segments.last().map(|s| s.end) else {
        return runs;
    };
    let mut first = 0;
    for (ordinal, hit) in hits.enumerate() {
        if hit.start >= limit {
            break;
        }
        while segments[first].end <= hit.start {
            first += 1;
        }
        for span in &mut segments[first..] {
            if span.cursor >= hit.end {
                break;
            }
            // 多个关键词可以重叠。只推进到本次起点，避免高频词重复扫描整段前缀。
            let start = hit.start.max(span.cursor);
            span.glyph += doc.text[span.cursor..start].chars().count();
            span.cursor = start;
            let count = doc.text[start..hit.end.min(span.end)].chars().count();
            runs.push(PdfRun {
                ordinal,
                chars: span.glyph..span.glyph + count,
            });
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;
    use text::TextBuilder;

    #[test]
    fn multibyte_overlap_and_cross_page_keep_global_ordinals() {
        let mut t = TextBuilder::default();
        t.push(
            Loc::Pdf {
                page: 0,
                char_start: 4,
            },
            "前𠀀高",
        );
        t.push(
            Loc::Pdf {
                page: 0,
                char_start: 12,
            },
            "温",
        );
        t.boundary();
        t.push(
            Loc::Pdf {
                page: 1,
                char_start: 2,
            },
            "电解液",
        );
        t.push(Loc::Whole, "批注");
        let doc = t.finish();
        let hits = [0..3, 3..20, 7..13, 17..doc.text.len()];
        let run = |ordinal, chars| PdfRun { ordinal, chars };
        assert_eq!(
            intersect(&doc, 0, hits.clone().into_iter()),
            [
                run(0, 4..5),
                run(1, 5..7),
                run(1, 12..13),
                run(2, 6..7),
                run(2, 12..13),
            ]
        );
        assert_eq!(
            intersect(&doc, 1, hits.into_iter()),
            [run(1, 2..4), run(3, 3..5)]
        );
    }

    #[test]
    fn expanded_ligature_keeps_repeated_glyph_number() {
        let mut t = TextBuilder::default();
        t.push(
            Loc::Pdf {
                page: 2,
                char_start: 1,
            },
            "aﬀb",
        );
        let doc = t.finish();
        assert_eq!(doc.text, "affb");
        let hits = [1..2, 2..3];
        let runs = intersect(&doc, 2, hits.into_iter());
        assert_eq!(runs[0].chars, 2..3);
        assert_eq!(runs[1].chars, 2..3);
    }
}
