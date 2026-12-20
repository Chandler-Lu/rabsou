// SPDX-License-Identifier: AGPL-3.0-only
use crate::radicals;
use unicode_normalization::char::{
    canonical_combining_class, compose, decompose_canonical, decompose_compatible,
};

pub const MAX_TEXT_BYTES: usize = 64 * 1024 * 1024;

/// 各序号从零开始。Pdf 的 char_start 为 PDFium 字符序号。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Loc {
    Line { line: u32 },
    Para { index: u32, heading: u8 },
    Cell { sheet: u16, row: u32, col: u32 },
    Slide { slide: u32, shape: u32, notes: bool },
    Pdf { page: u32, char_start: u32 },
    Ocr { page: u32, box_index: u32 },
    Whole,
    Embedded { ordinal: u32, box_index: u32 },
}

impl Loc {
    fn advance(self, count: usize) -> Option<Self> {
        match self {
            Self::Pdf { page, char_start } => Some(Self::Pdf {
                page,
                char_start: char_start.checked_add(u32::try_from(count).ok()?)?,
            }),
            _ => Some(self),
        }
    }
}

/// start 为规范文本的 UTF-8 字节偏移，终点为下一段的起点或文本末尾。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Span {
    pub start: u32,
    pub loc: Loc,
}

#[derive(Default, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CanonicalText {
    pub text: String,
    pub spans: Vec<Span>,
    pub sheet_names: Vec<String>,
    pub partial: bool,
}

impl CanonicalText {
    /// 已解码的纯文本。CRLF 算一次换行，空行不占搜索文本，保留原始行号。
    pub fn from_lines(mut input: &str) -> Self {
        let mut builder = TextBuilder::default();
        for line in 0..=u32::MAX {
            let Some(end) = input.find(['\r', '\n', '\x0c']) else {
                builder.push(Loc::Line { line }, input);
                break;
            };
            builder.push(Loc::Line { line }, &input[..end]);
            builder.boundary();
            if builder.is_partial() {
                break;
            }
            let rest = &input[end..];
            input = rest.strip_prefix("\r\n").unwrap_or(&rest[1..]);
        }
        builder.finish()
    }

    /// 输入必须指向一个字符的起始字节。PDF 位置按字符数而非字节数推进。
    pub fn loc_at(&self, byte: usize) -> Option<Loc> {
        if byte >= self.text.len() || !self.text.is_char_boundary(byte) {
            return None;
        }
        let end = self.spans.partition_point(|s| s.start as usize <= byte);
        let span = self.spans[..end].last()?;
        if matches!(span.loc, Loc::Pdf { .. }) {
            span.loc
                .advance(self.text[span.start as usize..byte].chars().count())
        } else {
            Some(span.loc)
        }
    }
}

/// 规范分解、组合时都保留原字符位置。组合后的字符定位到基字符。
#[derive(Clone, Copy)]
struct Located {
    c: char,
    loc: Loc,
}

#[derive(Default)]
pub struct TextBuilder {
    result: CanonicalText,
    starter: Option<Located>,
    marks: Vec<(u8, Located)>,
    boundary_pending: bool,
    expected_loc: Option<Loc>,
}

impl TextBuilder {
    pub fn with_sheets(sheet_names: Vec<String>) -> Self {
        Self {
            result: CanonicalText {
                sheet_names,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// 追加同一段内的片段。传入 Pdf 时原始字符串的每个字符占用一个序号。
    /// 排版产生的换行会被去掉。是否补空格由了解版面的解析器决定。
    pub fn push(&mut self, loc: Loc, fragment: &str) {
        for (offset, c) in fragment.chars().enumerate() {
            if self.is_partial() {
                break;
            }
            let Some(loc) = loc.advance(offset) else {
                self.result.partial = true;
                break;
            };
            match c {
                '\r'
                | '\n'
                | '\x0c'
                | '\0'
                | '\u{ad}'
                | '\u{200b}'..='\u{200d}'
                | '\u{2060}'
                | '\u{feff}' => continue,
                // 只在指定区间做兼容分解，保留全角 ASCII、带圈数字等。
                '\u{2f00}'..='\u{2fd5}' | '\u{fb00}'..='\u{fb06}' => {
                    decompose_compatible(c, |c| self.accept(Located { c, loc }));
                }
                _ => decompose_canonical(radicals::unified(c), |c| self.accept(Located { c, loc })),
            }
        }
    }

    /// 段落、单元格等之间的硬边界。只在下一个非空片段出现后写入。
    pub fn boundary(&mut self) {
        self.flush(None);
        self.boundary_pending = !self.result.text.is_empty();
    }

    pub fn is_partial(&self) -> bool {
        self.result.partial
    }

    pub fn finish(mut self) -> CanonicalText {
        self.flush(None);
        self.result
    }

    fn accept(&mut self, ch: Located) {
        let class = canonical_combining_class(ch.c);
        if class == 0 {
            self.flush(Some(ch));
        } else {
            self.marks.push((class, ch));
        }
    }

    // 组合符按规范组合类稳定排序。不能先分别对每个片段做 NFC，
    // 基字符和组合符可能来自不同的 PDF 页或不同的格式片段。
    fn flush(&mut self, next: Option<Located>) {
        let mut starter = self.starter.take();
        let mut marks = std::mem::take(&mut self.marks);
        marks.sort_by_key(|&(class, _)| class);
        if let Some(base) = &mut starter {
            let mut blocked = 0;
            marks.retain(|&(class, mark)| {
                if blocked < class
                    && let Some(c) = compose(base.c, mark.c)
                {
                    base.c = c;
                    return false;
                }
                blocked = class;
                true
            });
            // 谚文等可以由两个组合类均为零的字符合成。
            if marks.is_empty()
                && let Some(n) = next
                && let Some(c) = compose(base.c, n.c)
            {
                base.c = c;
                self.starter = starter;
                self.marks = marks;
                return;
            }
            self.emit(*base);
        }
        for (_, mark) in marks.drain(..) {
            self.emit(mark);
        }
        self.marks = marks;
        self.starter = next;
    }

    fn emit(&mut self, ch: Located) {
        let bytes = ch.c.len_utf8() + usize::from(self.boundary_pending);
        if self.result.partial || self.result.text.len() + bytes > MAX_TEXT_BYTES {
            self.result.partial = true;
            return;
        }
        if self.boundary_pending {
            self.append('\n', Loc::Whole);
            self.boundary_pending = false;
        }
        self.append(ch.c, ch.loc);
    }

    fn append(&mut self, c: char, loc: Loc) {
        // 删除字符会跳号，展开连字会重复序号。这两种情况都必须另开 Span。
        if Some(loc) != self.expected_loc {
            self.result.spans.push(Span {
                start: self.result.text.len() as u32,
                loc,
            });
        }
        self.result.text.push(c);
        self.expected_loc = loc.advance(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 直接填到上限附近，让调试构建也能快速检验多字节字符和边界。
    fn near_limit(remaining: usize) -> TextBuilder {
        let mut builder = TextBuilder::default();
        builder.push(Loc::Whole, "x");
        builder.flush(None);
        builder.result.text = "x".repeat(MAX_TEXT_BYTES - remaining);
        builder
    }

    #[test]
    fn exact_limit_is_complete_after_normalization() {
        let mut b = near_limit(4);
        b.push(Loc::Whole, "e\u{301}ﬀ\0");
        let doc = b.finish();
        assert_eq!(doc.text.len(), 64 * 1024 * 1024);
        assert!(doc.text.ends_with("éff"));
        assert!(!doc.partial);
    }

    #[test]
    fn truncation_keeps_a_valid_prefix_without_orphaned_spans() {
        let mut b = near_limit(3);
        b.push(Loc::Line { line: 1 }, "😀x");
        b.push(Loc::Whole, "ab");
        let doc = b.finish();
        assert!(doc.partial);
        assert_eq!(doc.text.len(), MAX_TEXT_BYTES - 3);
        assert_eq!(doc.spans.len(), 1);
    }

    #[test]
    fn truncation_never_leaves_a_terminal_separator() {
        let mut b = near_limit(3);
        b.boundary();
        b.push(Loc::Line { line: 1 }, "兔");
        let doc = b.finish();
        assert!(doc.partial);
        assert!(doc.text.ends_with('x'));
        assert_eq!(doc.spans.len(), 1);
    }
}
