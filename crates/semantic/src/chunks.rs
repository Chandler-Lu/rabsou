// SPDX-License-Identifier: AGPL-3.0-only
use store::vectors::Chunk;
use text::{CanonicalText, Loc};

#[derive(PartialEq, Eq)]
enum Unit {
    Page(u32),
    Slide(u32),
    Sheet(u16),
    Body,
}
fn unit(loc: Loc) -> Unit {
    match loc {
        Loc::Ocr { page, .. } | Loc::Pdf { page, .. } => Unit::Page(page),
        Loc::Slide { slide, .. } => Unit::Slide(slide),
        Loc::Cell { sheet, .. } => Unit::Sheet(sheet),
        _ => Unit::Body,
    }
}

pub fn split(doc: &CanonicalText) -> Vec<Chunk> {
    let mut chunks = Vec::new();
    let mut sections = vec![0];
    // 规范文本用 Whole 标注分隔换行，它不代表一次换页或切换工作表。
    let mut previous = None;
    for (i, span) in doc.spans.iter().enumerate() {
        if span.loc == Loc::Whole && doc.text[span.start as usize..].starts_with('\n') {
            continue;
        }
        let current = unit(span.loc);
        if previous.is_some_and(|prev| {
            prev != current || matches!(span.loc, Loc::Para { heading: 1.., .. })
        }) {
            sections.push(i);
        }
        previous = Some(current);
    }
    sections.push(doc.spans.len());
    for indices in sections.windows(2) {
        let Some(first) = doc.spans.get(indices[0]) else {
            continue;
        };
        let start = first.start as usize;
        let stop = doc
            .spans
            .get(indices[1])
            .map_or(doc.text.len(), |s| s.start as usize);
        let title_end = match first.loc {
            Loc::Cell { row, .. } => doc.spans[indices[0]..indices[1]]
                .iter()
                .find(|s| s.loc != Loc::Whole && !matches!(s.loc,Loc::Cell{row:r,..} if r==row))
                .map_or(stop, |s| s.start as usize),
            Loc::Para { heading: 1.., .. } => doc
                .spans
                .get(indices[0] + 1)
                .map_or(stop, |s| s.start as usize),
            _ => start,
        };
        let title = doc.text[start..title_end]
            .trim()
            .chars()
            .take(128)
            .collect::<String>();
        let mut at = start;
        while at < stop {
            let remain = &doc.text[at..stop];
            let mut end = at
                + remain
                    .char_indices()
                    .nth(500)
                    .map_or(remain.len(), |(i, _)| i);
            if end < stop
                && let Some((pos, _)) = doc.text[at..end]
                    .char_indices()
                    .rev()
                    .take(150)
                    .find(|&(_, c)| c == '\n')
            {
                end = at + pos + 1;
            }
            let part = &doc.text[at..end];
            let trimmed = part.trim();
            if !trimmed.is_empty() {
                let offset = at + part.len() - part.trim_start().len();
                chunks.push(Chunk {
                    start: offset as u32,
                    end: (offset + trimmed.len()) as u32,
                    heading: title.clone(),
                });
            }
            if end == stop {
                break;
            }
            at += part.char_indices().rev().nth(49).unwrap().0;
        }
    }
    chunks
}

pub fn quantize(v: &[f32]) -> Option<Vec<i8>> {
    let norm = v.iter().map(|&n| f64::from(n).powi(2)).sum::<f64>().sqrt();
    if !norm.is_finite() || norm == 0. {
        return None;
    }
    let out: Vec<i8> = v
        .iter()
        .map(|&x| (f64::from(x) * 127. / norm).round() as i8)
        .collect();
    out.iter().any(|&x| x != 0).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use text::TextBuilder;

    #[test]
    fn unicode_overlap_and_page_slide_heading_boundaries() {
        let mut b = TextBuilder::default();
        b.push(
            Loc::Pdf {
                page: 0,
                char_start: 0,
            },
            &"😀甲".repeat(520),
        );
        b.push(
            Loc::Ocr {
                page: 1,
                box_index: 0,
            },
            "第二页",
        );
        b.push(
            Loc::Slide {
                slide: 0,
                shape: 0,
                notes: false,
            },
            "第一张",
        );
        b.push(
            Loc::Slide {
                slide: 1,
                shape: 0,
                notes: false,
            },
            "第二张",
        );
        b.push(
            Loc::Para {
                index: 0,
                heading: 1,
            },
            "第一章",
        );
        b.push(
            Loc::Para {
                index: 1,
                heading: 0,
            },
            "正文",
        );
        b.push(
            Loc::Para {
                index: 2,
                heading: 1,
            },
            "第二章",
        );
        let doc = b.finish();
        let chunks = split(&doc);
        assert_eq!(chunks.len(), 8);
        assert_eq!(
            doc.text[chunks[1].start as usize..chunks[0].end as usize]
                .chars()
                .count(),
            50
        );
        assert_eq!(chunks[3].content(&doc.text).unwrap(), "第二页");
        assert_eq!(chunks[6].heading, "第一章");
        assert_eq!(chunks[7].heading, "第二章");
        assert_eq!(quantize(&[3., -4.]).unwrap(), [76, -102]);
        assert!(quantize(&[0., 0.]).is_none());
    }

    #[test]
    fn sheet_keeps_its_first_row_on_later_chunks() {
        let mut b = TextBuilder::default();
        b.boundary();
        b.push(
            Loc::Cell {
                sheet: 0,
                row: 3,
                col: 0,
            },
            "项目",
        );
        b.boundary();
        b.push(
            Loc::Cell {
                sheet: 0,
                row: 3,
                col: 2,
            },
            "预算",
        );
        b.boundary();
        b.push(
            Loc::Cell {
                sheet: 0,
                row: 4,
                col: 0,
            },
            &"甲".repeat(700),
        );
        b.boundary();
        b.push(
            Loc::Cell {
                sheet: 1,
                row: 0,
                col: 1,
            },
            "乙",
        );
        let doc = b.finish();
        let chunks = split(&doc);
        assert_eq!(chunks.len(), 3);
        assert!(
            chunks[1]
                .content(&doc.text)
                .unwrap()
                .starts_with("项目\n预算\n")
        );
        assert_eq!(chunks[2].heading, "乙");
    }
}
