// SPDX-License-Identifier: AGPL-3.0-only
mod render;
use crate::{
    Extracted, Failure, PageStats, Source,
    layout::{self, Glyph, Page},
};
use pdfium_render::prelude::*;
pub use render::{GlyphBox, RenderedPage};
use std::{collections::HashSet, path::Path, sync::LazyLock};

pub struct PdfParser(Pdfium);

impl PdfParser {
    pub fn load(library: &Path) -> Result<Self, Failure> {
        let bindings = Pdfium::bind_to_library(library).map_err(|_| Failure::Unsupported)?;
        Ok(Self(Pdfium::new(bindings)))
    }

    pub fn extract(&self, path: &Path) -> Result<Extracted, Failure> {
        self.extract_source(Source::Path(path))
    }

    fn open(&self, source: Source<'_>) -> Result<PdfDocument<'_>, Failure> {
        match source {
            Source::Path(path) => self.0.load_pdf_from_file(path, None),
            Source::Bytes { data, .. } => self.0.load_pdf_from_byte_vec(data, None),
        }
        .map_err(reason)
    }

    pub(crate) fn extract_source(&self, source: Source<'_>) -> Result<Extracted, Failure> {
        let doc = self.open(source)?;
        let mut pages = Vec::new();
        let mut stats = Vec::new();
        for i in 0..doc.pages().len() {
            let page = doc.pages().get(i).map_err(reason)?;
            let mut segments = Page::default();
            let text = page.text().map_err(reason)?;
            let mut quality = Quality::default();
            for ch in text.chars().iter() {
                let c = match ch.unicode_char().unwrap_or('�') {
                    '\r' | '\n' => {
                        segments.end_line();
                        continue;
                    }
                    '\u{fffe}' | '\u{2}' => '-',
                    '\0' | '\u{ad}' | '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}' => continue,
                    c => c,
                };
                let index = ch.index() as u32;
                if c.is_whitespace() {
                    segments.space(index);
                    continue;
                }
                quality.record(c);
                let bounds = ch.tight_bounds().unwrap_or(PdfRect::ZERO);
                let mut em = ch.scaled_font_size().value.abs();
                if !em.is_finite() || em == 0.0 {
                    em = ch.unscaled_font_size().value.abs().max(1.0);
                }
                segments.push(Glyph {
                    c,
                    index,
                    left: bounds.left().value,
                    right: bounds.right().value,
                    y: ch.origin_y().unwrap_or(bounds.bottom()).value,
                    em,
                });
            }
            segments.end_line();
            for annotation in page.annotations().iter() {
                let value = annotation.as_form_field().and_then(|field| {
                    field
                        .as_text_field()
                        .and_then(|x| x.value())
                        .or_else(|| field.as_combo_box_field().and_then(|x| x.value()))
                        .or_else(|| field.as_list_box_field().and_then(|x| x.value()))
                });
                for content in [annotation.contents(), value].into_iter().flatten() {
                    if !content.trim().is_empty() {
                        segments.notes.push(content);
                    }
                }
            }
            let large_image = quality.count < 20
                && page
                    .objects()
                    .iter()
                    .filter(|o| o.as_image_object().is_some())
                    .filter_map(|o| o.bounds().ok())
                    .any(|r| {
                        r.width().value * r.height().value
                            > 0.5 * page.width().value * page.height().value
                    });
            stats.push(quality.stats(large_image));
            pages.push(segments);
        }
        if pages.is_empty() {
            return Err(Failure::Empty);
        }
        let (document, joins) = layout::reflow(pages);
        Ok(Extracted {
            pictures: Vec::new(),
            skipped_pictures: 0,
            document,
            pages: stats,
            joins,
        })
    }
}

fn reason(error: PdfiumError) -> Failure {
    match error {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
            Failure::Password
        }
        PdfiumError::IoError(_)
        | PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FileError) => Failure::Io,
        _ => Failure::Corrupt,
    }
}

// Unicode 18.0 Unihan 的 kTGH 属性，许可见 crates/text/UNICODE-LICENSE.txt。
static COMMON: LazyLock<HashSet<char>> =
    LazyLock::new(|| include_str!("tgh.txt").trim().chars().collect());

#[derive(Default)]
struct Quality {
    count: usize,
    suspect: usize,
    han: usize,
    standard: usize,
}

impl Quality {
    fn record(&mut self, c: char) {
        self.count += 1;
        if c.is_control()
            || matches!(c as u32,0xfffd|0xe000..=0xf8ff|0xf0000..=0xffffd|0x100000..=0x10fffd)
        {
            self.suspect += 1;
        }
        if matches!(c as u32,0x3400..=0x4dbf|0x4e00..=0x9fff|0x20000..=0x3347f) {
            self.han += 1;
            self.standard += usize::from(COMMON.contains(&c));
        }
    }

    fn stats(&self, large_image: bool) -> PageStats {
        let garbled = (self.count > 0 && self.suspect * 10 >= self.count)
            || self.standard * 10 < self.han * 7;
        PageStats {
            no_text: self.count == 0,
            garbled,
            needs_ocr: garbled || (self.count < 20 && large_image),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(text: &str, image: bool) -> PageStats {
        let mut quality = Quality::default();
        for c in text.chars() {
            quality.record(c);
        }
        quality.stats(image)
    }

    #[test]
    fn ocr_thresholds_and_standard_characters() {
        assert_eq!(COMMON.len(), 8105);
        assert!(stats("", true).no_text);
        assert!(!stats("", false).needs_ocr);
        assert!(stats(&"文".repeat(19), true).needs_ocr);
        assert!(!stats(&"文".repeat(20), true).needs_ocr);
        assert!(stats("123456789\u{e000}", false).garbled);
        assert!(!stats("1234567890�", false).garbled);
        assert!(!stats("文文文文文文文龘龘龘", false).garbled);
        assert!(stats("文文文文文文龘龘龘龘", false).needs_ocr);
    }
}
