// SPDX-License-Identifier: AGPL-3.0-only
use super::{Failure, PdfParser, reason};
use image_webp::{ColorType, WebPEncoder};
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize, Serializer};
use std::fs::File;

#[derive(Serialize, Deserialize)]
pub struct RenderedPage {
    pub count: u32,
    #[serde(serialize_with = "binary")]
    pub webp: Vec<u8>,
    // 数组下标就是 PDFium 字符号。空白、换行和无可见边界的字符也保留位置。
    pub glyphs: Vec<Option<GlyphBox>>,
}

fn binary<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_bytes(bytes)
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct GlyphBox {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub baseline: f32,
    pub em: f32,
}

fn dimensions(w: f32, h: f32, scale: f32) -> Result<(i32, i32), Failure> {
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 || !(0.25..=4.0).contains(&scale) {
        return Err(Failure::Corrupt);
    }
    // 限制异常大纸张的位图和编码工作区。
    let limit = if scale == 200.0 / 72.0 {
        4000.0
    } else {
        3200.0
    };
    let scale = scale.min(limit / w.max(h));
    Ok((
        (w * scale).round().max(1.0) as i32,
        (h * scale).round().max(1.0) as i32,
    ))
}

impl PdfParser {
    pub fn render(&self, file: File, index: u32, scale: f32) -> Result<RenderedPage, Failure> {
        let doc = self.0.load_pdf_from_reader(file, None).map_err(reason)?;
        Self::render_doc(&doc, index, scale)
    }

    pub(crate) fn render_source(
        &self,
        source: crate::Source<'_>,
        index: u32,
        scale: f32,
    ) -> Result<RenderedPage, Failure> {
        Self::render_doc(&self.open(source)?, index, scale)
    }

    fn render_doc(doc: &PdfDocument<'_>, index: u32, scale: f32) -> Result<RenderedPage, Failure> {
        let count = doc.pages().len() as u32;
        if index >= count {
            return Err(Failure::Empty);
        }
        let page = doc.pages().get(index as i32).map_err(reason)?;
        let (w, h) = dimensions(page.width().value, page.height().value, scale)?;
        let config = PdfRenderConfig::new().set_target_size(w, h);
        let bitmap = page.render_with_config(&config).map_err(reason)?;
        let width = bitmap.width() as u32;
        let height = bitmap.height() as u32;
        let mut webp = Vec::new();
        WebPEncoder::new(&mut webp)
            .encode(&bitmap.as_rgba_bytes(), width, height, ColorType::Rgba8)
            .map_err(|_| Failure::Corrupt)?;
        drop(bitmap);

        // 与渲染使用同一套页面变换，包含裁切框、页面旋转和坐标原点的转换。
        let point = |x, y| {
            let (a, b) = page.points_to_pixels(x, y, &config).ok()?;
            Some((
                (a as f32 / width as f32).clamp(0.0, 1.0),
                (b as f32 / height as f32).clamp(0.0, 1.0),
            ))
        };
        let text = page.text().map_err(reason)?;
        let chars = text.chars();
        let mut glyphs = vec![None; chars.len()];
        for ch in chars.iter() {
            if ch.unicode_char().is_some_and(char::is_whitespace) {
                continue;
            }
            let Ok(b) = ch.tight_bounds() else { continue };
            let Some((x1, y1)) = point(b.left(), b.bottom()) else {
                continue;
            };
            let Some((x2, y2)) = point(b.right(), b.top()) else {
                continue;
            };
            if x1 == x2 || y1 == y2 {
                continue;
            }
            glyphs[ch.index()] = Some(GlyphBox {
                left: x1.min(x2),
                right: x1.max(x2),
                top: y1.min(y2),
                bottom: y1.max(y2),
                baseline: ch.origin_y().unwrap_or(b.bottom()).value,
                em: ch.scaled_font_size().value.abs().max(1.0),
            });
        }
        Ok(RenderedPage {
            count,
            webp,
            glyphs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paper_size_is_bounded_and_keeps_aspect_ratio() {
        assert_eq!(dimensions(612., 792., 2.).unwrap(), (1224, 1584));
        assert_eq!(dimensions(10000., 20000., 4.).unwrap(), (1600, 3200));
        assert!(dimensions(0., 20., 2.).is_err());
        assert!(dimensions(50., 80., f32::NAN).is_err());
    }
}
