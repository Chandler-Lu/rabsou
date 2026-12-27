// SPDX-License-Identifier: AGPL-3.0-only
//! 文档解析时只列出图片。识别和预览时按同一顺序取指定的图片。
use crate::{Failure, office};
use office_oxide::{
    Document,
    core::picture::PictureBytes,
    docx::{BlockElement, ParagraphContent, RunContent},
    pptx::shape::Shape,
};
use quick_xml::{Reader, events::Event};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Seek},
    sync::Arc,
};
use text::Loc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Picture {
    pub ordinal: u32,
    pub anchor: Loc,
    pub width: u32,
    pub height: u32,
}

enum Data<'a> {
    Lazy(PictureBytes),
    Legacy(&'a [u8]),
}

struct Images<'a> {
    list: Vec<Picture>,
    skipped: usize,
    sources: Option<Vec<PictureBytes>>,
    wanted: Option<u32>,
    found: Option<Arc<[u8]>>,
    anchors: &'a [Option<(u32, u32)>],
}

impl Images<'_> {
    fn add(&mut self, anchor: Loc, dimensions: (i64, i64), ext: Option<&str>, source: Data<'_>) {
        if self.list.len() > 200 || self.found.is_some() {
            return;
        }
        if ext.is_some_and(|s| {
            !matches!(
                s.to_ascii_lowercase().as_str(),
                "png" | "jpeg" | "jpg" | "gif" | "bmp" | "tiff" | "tif"
            )
        }) {
            self.skipped += 1;
            return;
        }
        let ordinal = self.list.len() as u32;
        let pixels = |emu: i64| {
            if emu <= 0 {
                0
            } else {
                (emu / 9525).clamp(1, u32::MAX as i64) as u32
            }
        };
        self.list.push(Picture {
            ordinal,
            anchor,
            width: pixels(dimensions.0),
            height: pixels(dimensions.1),
        });
        if let Some(sources) = &mut self.sources {
            sources.push(match source {
                Data::Lazy(blob) => blob,
                Data::Legacy(bytes) => bytes.into(),
            });
        } else if self.wanted == Some(ordinal) {
            self.found = match source {
                Data::Lazy(blob) => blob.bytes(),
                Data::Legacy(data) => Some(data.into()),
            };
        }
    }

    fn word(
        &mut self,
        doc: &office_oxide::docx::DocxDocument,
        blocks: &[BlockElement],
        index: &mut u32,
    ) {
        for block in blocks {
            if self.list.len() > 200 || self.found.is_some() {
                break;
            }
            match block {
                BlockElement::Paragraph(para) => {
                    let anchor = Loc::Para {
                        index: *index,
                        heading: 0,
                    };
                    *index += 1;
                    for part in &para.content {
                        let runs = match part {
                            ParagraphContent::Run(r) => std::slice::from_ref(r),
                            ParagraphContent::Hyperlink(h) => &h.runs,
                        };
                        for c in runs.iter().flat_map(|r| &r.content) {
                            match c {
                                RunContent::Drawing(p) if p.decorative => self.skipped += 1,
                                RunContent::Drawing(p) => {
                                    if let Some((blob, ext)) = doc.picture(&p.relationship_id) {
                                        self.add(
                                            anchor,
                                            (p.width.0, p.height.0),
                                            ext,
                                            Data::Lazy(blob.clone()),
                                        );
                                    }
                                }
                                RunContent::TextBox(nested) => self.word(doc, nested, index),
                                _ => {}
                            }
                        }
                    }
                }
                BlockElement::Table(t) => {
                    for cell in t.rows.iter().flat_map(|row| &row.cells) {
                        self.word(doc, &cell.content, index)
                    }
                }
            }
        }
    }

    fn visit(&mut self, file: &Document) {
        if let Some(doc) = file.as_docx() {
            self.word(doc, &doc.body.elements, &mut 0);
        }
        if let Some(deck) = file.as_pptx() {
            for (slide, page) in deck.slides.iter().enumerate() {
                let mut stack: Vec<_> = page.shapes.iter().enumerate().rev().collect();
                while let Some((index, shape)) = stack.pop() {
                    match shape {
                        Shape::Group(group) => {
                            stack.extend(group.children.iter().rev().map(|s| (index, s)))
                        }
                        Shape::Picture(pic) => {
                            let Some(blob) = pic
                                .embed_rid
                                .as_ref()
                                .and_then(|rid| deck.slide_picture(slide, rid))
                            else {
                                continue;
                            };
                            let size = pic.position.as_ref().map_or((0, 0), |pos| (pos.cx, pos.cy));
                            self.add(
                                Loc::Slide {
                                    slide: slide as u32,
                                    shape: index as u32,
                                    notes: false,
                                },
                                size,
                                pic.format.as_deref(),
                                Data::Lazy(blob),
                            );
                        }
                        _ => {}
                    }
                }
            }
        }
        if let Some(book) = file.as_xlsx() {
            let mut anchors = self.anchors.iter();
            for (sheet, tab) in book.worksheets.iter().enumerate() {
                for pic in tab.images.iter() {
                    let anchor = match anchors.next().copied().flatten() {
                        Some((row, col)) => Loc::Cell {
                            sheet: sheet as u16,
                            row,
                            col,
                        },
                        None => Loc::Whole,
                    };
                    self.add(
                        anchor,
                        (pic.cx_emu, pic.cy_emu),
                        Some(&pic.format),
                        Data::Lazy(book.picture(pic)),
                    );
                }
            }
        }
        let legacy = file
            .as_doc()
            .map(|d| d.images())
            .or_else(|| file.as_xls().map(|d| d.images()))
            .or_else(|| file.as_ppt().map(|d| d.images()));
        for image in legacy.unwrap_or_default() {
            if image::guess_format(&image.data).is_err() {
                self.skipped += 1;
                continue;
            }
            self.add(Loc::Whole, (0, 0), None, Data::Legacy(&image.data));
        }
    }
}

pub(super) fn collect(
    file: &Document,
    anchors: &[Option<(u32, u32)>],
    list: &mut Vec<Picture>,
    skipped: &mut usize,
) {
    let mut images = Images {
        list: Vec::new(),
        skipped: 0,
        sources: None,
        wanted: None,
        found: None,
        anchors,
    };
    images.visit(file);
    *list = images.list;
    *skipped = images.skipped;
}

/// 只保留顺序访问所需的共享句柄，每次至多展开一张图片。
pub struct Pictures {
    sources: Vec<PictureBytes>,
    list: Vec<Picture>,
}

impl Pictures {
    pub fn open(file: std::fs::File, ext: &str) -> Result<Self, Failure> {
        let document = office::open(file, ext)?;
        let mut images = Images {
            list: Vec::new(),
            skipped: 0,
            sources: Some(Vec::new()),
            wanted: None,
            found: None,
            anchors: &[],
        };
        images.visit(&document);
        Ok(Self {
            sources: images.sources.unwrap(),
            list: images.list,
        })
    }

    pub fn dimensions(&self, ordinal: u32) -> (u32, u32) {
        self.list
            .get(ordinal as usize)
            .map_or((0, 0), |p| (p.width, p.height))
    }

    pub fn get(&self, ordinal: u32) -> Result<Arc<[u8]>, Failure> {
        if ordinal >= 200 {
            return Err(Failure::Limit);
        }
        self.sources
            .get(ordinal as usize)
            .and_then(PictureBytes::bytes)
            .ok_or(Failure::Empty)
    }
}

pub fn picture_bytes(file: std::fs::File, ext: &str, ordinal: u32) -> Result<Arc<[u8]>, Failure> {
    if ordinal >= 200 {
        return Err(Failure::Limit);
    }
    let document = office::open(file, ext)?;
    let mut images = Images {
        list: Vec::new(),
        skipped: 0,
        sources: None,
        wanted: Some(ordinal),
        found: None,
        anchors: &[],
    };
    images.visit(&document);
    images.found.ok_or(Failure::Empty)
}

// office_oxide 的浮动图片只暴露 EMU 坐标，单元格地址要从 DrawingML 的 from 节点获取。
pub(super) fn anchors(reader: &mut (impl Read + Seek)) -> Vec<Option<(u32, u32)>> {
    let Ok(mut zip) = zip::ZipArchive::new(reader) else {
        return vec![];
    };
    let mut parts = zip
        .file_names()
        .flatten()
        .filter_map(|name| {
            let n = name
                .strip_prefix("xl/drawings/drawing")?
                .strip_suffix(".xml")?
                .parse::<usize>()
                .ok()?;
            Some((n, name.into_owned()))
        })
        .collect::<Vec<_>>();
    parts.sort_unstable();
    let mut positions = Vec::new();
    let mut remaining = 32u64 << 20;
    for (_, name) in parts {
        let Ok(part) = zip.by_name(&name) else { break };
        if part.size() > remaining {
            break;
        }
        let mut xml = String::new();
        if part.take(remaining + 1).read_to_string(&mut xml).is_err()
            || xml.len() as u64 > remaining
        {
            break;
        }
        remaining -= xml.len() as u64;
        let mut r = Reader::from_str(&xml);
        let (mut row, mut col, mut inside, mut picture) = (None, None, false, false);
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => match e.local_name().as_ref() {
                    "from" => inside = true,
                    "pic" => picture = true,
                    "row" | "col" if inside => {
                        let n = r
                            .read_text(e.name())
                            .ok()
                            .and_then(|v| v.trim().parse::<u32>().ok());
                        if e.local_name().as_ref() == "row" {
                            row = n;
                        } else {
                            col = n;
                        }
                    }
                    _ => {}
                },
                Ok(Event::End(e)) => match e.local_name().as_ref() {
                    "from" => inside = false,
                    "oneCellAnchor" | "twoCellAnchor" | "absoluteAnchor" => {
                        if picture {
                            positions.push(row.zip(col));
                        }
                        if positions.len() > 200 {
                            return positions;
                        }
                        row = None;
                        col = None;
                        picture = false;
                    }
                    _ => {}
                },
                Err(_) | Ok(Event::Eof | Event::DocType(_)) => break,
                _ => {}
            }
        }
    }
    positions
}

/// 按源像素检查，文档中的显示尺寸可能已缩放。
pub fn useful_picture(data: &[u8]) -> Result<bool, Failure> {
    let input = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .map_err(|_| Failure::Corrupt)?;
    use image::ImageFormat::*;
    if !matches!(input.format(), Some(Png | Jpeg | Gif | Bmp | Tiff)) {
        return Ok(false);
    }
    let (w, h) = input.into_dimensions().map_err(|_| Failure::Corrupt)?;
    Ok((w >= 64 || h >= 64) && u64::from(w) * u64::from(h) >= 20_000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageFormat};
    use std::io::Cursor;

    #[test]
    fn filter_uses_source_pixels_and_accepts_first_gif_frame() {
        for (w, h, format, eligible) in [
            (63, 63, ImageFormat::Png, false),
            (199, 100, ImageFormat::Png, false),
            (200, 100, ImageFormat::Png, true),
            (256, 100, ImageFormat::Gif, true),
            (256, 100, ImageFormat::WebP, false),
        ] {
            let mut data = Cursor::new(Vec::new());
            DynamicImage::new_rgb8(w, h)
                .write_to(&mut data, format)
                .unwrap();
            assert_eq!(useful_picture(data.get_ref()).unwrap(), eligible);
            if eligible {
                data.set_position(0);
                assert_eq!(crate::render_image(data, 0).unwrap().count, 1);
            }
        }
    }
}
