// SPDX-License-Identifier: AGPL-3.0-only
use crate::{Failure, Source};
use office_oxide::{
    Document, DocumentFormat, OfficeError,
    ir::{Element, List, inline_to_text},
    options::ParseOptions,
    pptx::shape::{GraphicContent, Shape, TextBody, TextContent},
    xlsx::{CellRef, CellValue, XlsxDocument},
};
use std::collections::{HashMap, VecDeque};
use text::{CanonicalText, Loc, TextBuilder};

pub(super) fn open(
    input: impl std::io::Read + std::io::Seek + Send + 'static,
    ext: &str,
) -> Result<Document, Failure> {
    let mut options = ParseOptions::default();
    options.limits.package_bytes = 512 << 20;
    options.limits.part_bytes = 128 << 20;
    options.limits.memory_bytes = 512 << 20;
    options.limits.embedded_depth = 0;
    options.lazy_pictures = true;
    let format = match ext {
        "wps" | "wpt" => DocumentFormat::Doc,
        "et" | "ett" => DocumentFormat::Xls,
        "dps" | "dpt" => DocumentFormat::Ppt,
        _ => DocumentFormat::from_extension(ext).ok_or(Failure::Unsupported)?,
    };
    Document::from_reader_with(input, format, &options).map_err(|err| match err {
        OfficeError::UnsupportedFormat(reason) if reason.contains("encrypted") => Failure::Password,
        OfficeError::Panic(_) => Failure::Crashed,
        _ => Failure::Corrupt,
    })
}

pub(super) fn read(
    source: Source<'_>,
    target: Option<&str>,
    collect_pictures: bool,
    pictures: &mut Vec<crate::Picture>,
    skipped: &mut usize,
) -> Result<CanonicalText, Failure> {
    let ext = target
        .or_else(|| source.name().extension()?.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut input = source.reader()?;
    let anchors =
        if collect_pictures && DocumentFormat::from_extension(&ext) == Some(DocumentFormat::Xlsx) {
            let anchors = crate::embedded::anchors(&mut input);
            std::io::Seek::rewind(&mut input).map_err(|_| Failure::Io)?;
            anchors
        } else {
            Vec::new()
        };
    let file = open(input, &ext)?;
    let mut doc = match file.format() {
        DocumentFormat::Xlsx => workbook(file.as_xlsx().ok_or(Failure::Corrupt)?)?,
        DocumentFormat::Docx | DocumentFormat::Pptx => blocks(&file),
        DocumentFormat::Doc | DocumentFormat::Xls | DocumentFormat::Ppt => {
            let mut out = TextBuilder::default();
            for line in file.plain_text().lines() {
                append(&mut out, Loc::Whole, line);
            }
            // 旧版 PPT 的 plain_text 主动忽略备注，按幻灯片补回单独的备注文字。
            if let Some(deck) = file.as_ppt() {
                for run in deck.slides.iter().flat_map(|slide| &slide.text_runs) {
                    if run.text_type == office_oxide::ppt::TextType::Notes {
                        for line in run.text.split(['\r', '\n', '\u{b}']) {
                            append(&mut out, Loc::Whole, line);
                        }
                    }
                }
            }
            out.finish()
        }
    };
    doc.partial |= file.damage().iter().any(|item| item.is_loss());
    if collect_pictures {
        crate::embedded::collect(&file, &anchors, pictures, skipped);
    }
    if pictures.len() > 200 {
        pictures.truncate(200);
        doc.partial = true;
    }
    Ok(doc)
}

fn append(out: &mut TextBuilder, loc: Loc, value: &str) {
    out.boundary();
    out.push(loc, value);
}

fn position(sheet: u16, cell: &CellRef) -> Loc {
    Loc::Cell {
        sheet,
        row: cell.row,
        col: cell.col,
    }
}

fn workbook(book: &XlsxDocument) -> Result<CanonicalText, Failure> {
    let mut out =
        TextBuilder::with_sheets(book.worksheets.iter().map(|w| w.name.clone()).collect());
    for (idx, sheet) in book.worksheets.iter().enumerate() {
        let idx = u16::try_from(idx).map_err(|_| Failure::Corrupt)?;
        for cell in sheet.rows.iter().flat_map(|row| &row.cells) {
            if out.is_partial() {
                return Ok(out.finish());
            }
            let loc = position(idx, &cell.reference);
            match &cell.value {
                // format_cell_value 会对空缓存输出公式字符串，此处必须跳过。
                CellValue::Empty => continue,
                CellValue::SharedString(key) => {
                    let value = book.shared_strings.get(*key).ok_or(Failure::Corrupt)?;
                    append(&mut out, loc, value);
                }
                CellValue::String(s) => append(&mut out, loc, s),
                _ => append(&mut out, loc, &book.format_cell_value(cell)),
            }
        }
        for comment in sheet.comments.iter() {
            let loc =
                CellRef::parse(&comment.cell_ref).map_or(Loc::Whole, |cell| position(idx, &cell));
            append(&mut out, loc, &comment.text);
        }
        // 浮动对象没有可靠的单元格地址，不伪造 A1。
        for shape in sheet.text_shapes.iter() {
            append(&mut out, Loc::Whole, &shape.text);
        }
        for item in &sheet.chart_text {
            append(&mut out, Loc::Whole, item);
        }
    }
    Ok(out.finish())
}

// IR 会展开多段占位符，标题排在最前，其余形状按从上到下、从左到右排列。
// 为相同的文字保留所有来源，定位时按 IR 顺序逐个取回原始形状编号。
type ShapeMap = HashMap<String, VecDeque<u32>>;

fn lines(body: &TextBody) -> impl Iterator<Item = String> + '_ {
    body.paragraphs.iter().map(|para| {
        let mut line = String::new();
        for run in &para.content {
            match run {
                TextContent::Run(run) => line.push_str(&run.text),
                TextContent::Field(field) => line.push_str(&field.text),
                TextContent::LineBreak => line.push('\n'),
            }
        }
        line
    })
}

fn shape_map(shapes: &[Shape]) -> ShapeMap {
    let mut map = ShapeMap::new();
    let mut stack: Vec<_> = shapes.iter().enumerate().rev().collect();
    let mut entries = Vec::new();
    while let Some((index, shape)) = stack.pop() {
        let (title, position) = match shape {
            Shape::Group(group) => {
                stack.extend(group.children.iter().rev().map(|child| (index, child)));
                continue;
            }
            Shape::AutoShape(auto) => (
                auto.placeholder
                    .as_ref()
                    .is_some_and(|p| matches!(p.ph_type.as_deref(), Some("title" | "ctrTitle"))),
                &auto.position,
            ),
            Shape::GraphicFrame(frame) => (false, &frame.position),
            _ => continue,
        };
        let order = position
            .as_ref()
            .map_or((i64::MAX, i64::MAX), |p| (p.y, p.x));
        entries.push(((!title, order), index as u32, shape));
    }
    entries.sort_by_key(|e| e.0);
    for ((ordinary, _), index, shape) in entries {
        let mut record = |line: String| {
            if !line.is_empty() {
                map.entry(line).or_default().push_back(index);
            }
        };
        match shape {
            Shape::AutoShape(auto) => {
                if let Some(body) = &auto.text_body {
                    if ordinary {
                        lines(body).for_each(record);
                    } else {
                        record(lines(body).collect::<Vec<_>>().join("\n"));
                    }
                }
            }
            Shape::GraphicFrame(frame) => match &frame.content {
                GraphicContent::Table(t) => {
                    for body in t
                        .rows
                        .iter()
                        .flat_map(|r| &r.cells)
                        .filter_map(|c| c.text_body.as_ref())
                    {
                        lines(body).for_each(&mut record);
                    }
                }
                GraphicContent::Text(items) => items.iter().cloned().for_each(record),
                _ => {}
            },
            _ => {}
        }
    }
    map
}

fn list_items(list: &List, emit: &mut impl FnMut(&str, u8)) {
    for item in &list.items {
        walk(&item.content, emit);
        if let Some(nested) = &item.nested {
            list_items(nested, emit);
        }
    }
}

fn walk(elements: &[Element], emit: &mut impl FnMut(&str, u8)) {
    for el in elements {
        match el {
            Element::Paragraph(p) => emit(&inline_to_text(&p.content), 0),
            Element::Heading(h) => emit(&inline_to_text(&h.content), h.level),
            Element::List(list) => list_items(list, emit),
            Element::Table(t) => {
                for cell in t.rows.iter().flat_map(|row| &row.cells) {
                    walk(&cell.content, emit);
                }
            }
            Element::TextBox(b) => walk(&b.content, emit),
            Element::Footnote(n) | Element::Endnote(n) => walk(&n.content, emit),
            Element::CodeBlock(code) => emit(&code.content, 0),
            _ => {}
        }
    }
}

fn blocks(file: &Document) -> CanonicalText {
    let ir = file.to_ir();
    let mut out = TextBuilder::default();
    let mut index = 0;
    for (number, section) in ir.sections.iter().enumerate() {
        if out.is_partial() {
            break;
        }
        if let Some(ppt) = file.as_pptx() {
            let mut shapes = ppt
                .slides
                .get(number)
                .map_or_else(ShapeMap::new, |s| shape_map(&s.shapes));
            let slide = number as u32;
            for (ordinal, el) in section.elements.iter().enumerate() {
                walk(std::slice::from_ref(el), &mut |value, _| {
                    let shape = shapes
                        .get_mut(value)
                        .and_then(VecDeque::pop_front)
                        .unwrap_or(ordinal as u32);
                    append(
                        &mut out,
                        Loc::Slide {
                            slide,
                            shape,
                            notes: false,
                        },
                        value,
                    );
                });
            }
            if let Some(notes) = &section.speaker_notes {
                walk(notes, &mut |value, _| {
                    append(
                        &mut out,
                        Loc::Slide {
                            slide,
                            shape: 0,
                            notes: true,
                        },
                        value,
                    )
                });
            }
        } else {
            let mut para = |value: &str, heading| {
                append(&mut out, Loc::Para { index, heading }, value);
                index += 1;
            };
            walk(&section.elements, &mut para);
            for part in [
                &section.header,
                &section.footer,
                &section.first_page_header,
                &section.first_page_footer,
                &section.even_page_header,
                &section.even_page_footer,
            ]
            .into_iter()
            .flatten()
            {
                walk(&part.content, &mut para);
            }
        }
    }
    let mut doc = out.finish();
    doc.partial |= ir.metadata.text_truncated;
    doc
}
