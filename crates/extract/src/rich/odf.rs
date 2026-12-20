// SPDX-License-Identifier: AGPL-3.0-only
//! 只遍历正文。按命名空间解析标签，前缀由写入软件自行选择。
use super::{Failure, Result, package::Book};
use quick_xml::{
    NsReader, XmlVersion,
    events::{BytesStart, Event},
    name::{NamespaceResolver, ResolveResult},
};
use text::{CanonicalText, Loc, MAX_TEXT_BYTES, TextBuilder};

const OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
const TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
const TABLE: &str = "urn:oasis:names:tc:opendocument:xmlns:table:1.0";
const DRAW: &str = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
const PRESENTATION: &str = "urn:oasis:names:tc:opendocument:xmlns:presentation:1.0";

fn attr(
    ns: &NamespaceResolver,
    tag: &BytesStart<'_>,
    schema: &str,
    key: &str,
) -> Result<Option<String>> {
    for item in tag.attributes() {
        let item = item.map_err(|_| Failure::Corrupt)?;
        let (namespace, local) = ns.resolve_attribute(item.key);
        if local.as_ref() == key && matches!(namespace, ResolveResult::Bound(n) if n.0 == schema) {
            return item
                .normalized_value(XmlVersion::Implicit1_0)
                .map(|v| Some(v.into_owned()))
                .map_err(|_| Failure::Corrupt);
        }
    }
    Ok(None)
}

fn count(ns: &NamespaceResolver, tag: &BytesStart<'_>, schema: &str, key: &str) -> Result<u32> {
    let Some(raw) = attr(ns, tag, schema, key)? else {
        return Ok(1);
    };
    raw.parse().ok().filter(|&n| n > 0).ok_or(Failure::Corrupt)
}

#[derive(Default)]
struct Cell {
    col: u32,
    copies: u32,
    lines: Vec<String>,
}

#[derive(Default)]
struct Sheet {
    row: u32,
    rows: u32,
    col: u32,
    cell: Option<Cell>,
    cells: Vec<Cell>,
}

#[derive(Default)]
struct Output {
    text: TextBuilder,
    names: Vec<String>,
    bytes: usize,
    blocks: usize,
    partial: bool,
}

impl Output {
    fn append(&mut self, loc: Loc, value: &str) {
        // 限制非空重复单元格的展开量，连被规范化移除的字符也计入预算。
        self.bytes += value.len();
        self.blocks += 1;
        if self.bytes > MAX_TEXT_BYTES || self.blocks > 1_048_576 {
            self.partial = true;
            return;
        }
        self.text.boundary();
        self.text.push(loc, value);
        self.partial = self.text.is_partial();
    }
}

impl Sheet {
    fn finish_row(&mut self, out: &mut Output) -> Result<()> {
        let end = self.row.checked_add(self.rows).ok_or(Failure::Corrupt)?;
        if !self.cells.is_empty() {
            let sheet = (out.names.len() - 1) as u16;
            for row in self.row..end {
                for cell in &self.cells {
                    for col in cell.col..cell.col + cell.copies {
                        for line in &cell.lines {
                            out.append(Loc::Cell { sheet, row, col }, line);
                            if out.partial {
                                return Ok(());
                            }
                        }
                    }
                }
            }
        }
        self.row = end;
        self.rows = 0;
        self.cells.clear();
        Ok(())
    }
}

#[derive(Default)]
struct Content {
    output: Output,
    paragraph: Option<String>,
    parents: Vec<(String, u8)>,
    index: u32,
    heading: u8,
    sheet: Option<Sheet>,
    spreadsheet: bool,
    slides: u32,
    shape: u32,
    on_page: bool,
    notes: bool,
    spaces: usize,
}

impl Content {
    fn finish_paragraph(&mut self) -> Result<()> {
        let value = self.paragraph.take().ok_or(Failure::Corrupt)?;
        if value.trim().is_empty() {
            return Ok(());
        }
        if self.spreadsheet {
            if let Some(cell) = self.sheet.as_mut().and_then(|s| s.cell.as_mut()) {
                cell.lines.push(value);
            }
            return Ok(());
        }
        let loc = if self.on_page {
            Loc::Slide {
                slide: self.slides - 1,
                shape: self.shape.saturating_sub(1),
                notes: self.notes,
            }
        } else {
            let index = self.index;
            self.index += 1;
            Loc::Para {
                index,
                heading: self.heading,
            }
        };
        self.output.append(loc, &value);
        Ok(())
    }

    fn start(&mut self, ns: &NamespaceResolver, tag: &BytesStart<'_>, schema: &str) -> Result<()> {
        match (schema, tag.local_name().as_ref()) {
            (OFFICE, "spreadsheet") => self.spreadsheet = true,
            (TABLE, "table") if self.spreadsheet => {
                if self.sheet.is_some() || self.output.names.len() > u16::MAX as usize {
                    return Err(Failure::Unsupported);
                }
                self.output
                    .names
                    .push(attr(ns, tag, TABLE, "name")?.unwrap_or_default());
                self.sheet = Some(Sheet::default());
            }
            (TABLE, "table-row") if let Some(sheet) = &mut self.sheet => {
                sheet.col = 0;
                sheet.rows = count(ns, tag, TABLE, "number-rows-repeated")?;
            }
            (TABLE, "table-cell" | "covered-table-cell") if let Some(sheet) = &mut self.sheet => {
                let copies = count(ns, tag, TABLE, "number-columns-repeated")?;
                sheet.cell = Some(Cell {
                    col: sheet.col,
                    copies,
                    lines: Vec::new(),
                });
                sheet.col = sheet.col.checked_add(copies).ok_or(Failure::Corrupt)?;
            }
            (DRAW, "page") => {
                self.slides += 1;
                self.shape = 0;
                self.on_page = true;
            }
            (DRAW, "frame") if self.on_page => self.shape += 1,
            (PRESENTATION, "notes") => self.notes = true,
            (TEXT, "p" | "h") => {
                // Writer 的段落中可以锚定含独立段落的绘图对象。
                if let Some(outer) = self.paragraph.take() {
                    self.parents.push((outer, self.heading));
                }
                self.heading = if tag.local_name().as_ref() == "h" {
                    count(ns, tag, TEXT, "outline-level")?.min(255) as u8
                } else {
                    0
                };
                self.paragraph = Some(String::new());
            }
            (TEXT, "s") if let Some(value) = &mut self.paragraph => {
                let n = count(ns, tag, TEXT, "c")? as usize;
                self.spaces += n;
                if self.spaces > MAX_TEXT_BYTES {
                    return Err(Failure::Unsupported);
                }
                value.extend(std::iter::repeat_n(' ', n));
            }
            (TEXT, "tab") if let Some(value) = &mut self.paragraph => value.push('\t'),
            (TEXT, "line-break") if self.paragraph.is_some() => {
                self.finish_paragraph()?;
                self.paragraph = Some(String::new());
            }
            _ => {}
        }
        Ok(())
    }

    fn end(&mut self, schema: &str, local: &str) -> Result<()> {
        match (schema, local) {
            (TEXT, "p" | "h") => {
                self.finish_paragraph()?;
                if let Some((outer, heading)) = self.parents.pop() {
                    self.paragraph = Some(outer);
                    self.heading = heading;
                }
            }
            (DRAW, "page") => self.on_page = false,
            (PRESENTATION, "notes") => self.notes = false,
            (TABLE, "table-cell" | "covered-table-cell") if let Some(sheet) = &mut self.sheet => {
                let cell = sheet.cell.take().ok_or(Failure::Corrupt)?;
                if !cell.lines.is_empty() {
                    sheet.cells.push(cell);
                }
            }
            (TABLE, "table-row") if let Some(sheet) = &mut self.sheet => {
                sheet.finish_row(&mut self.output)?
            }
            (TABLE, "table") => self.sheet = None,
            _ => {}
        }
        Ok(())
    }
}

pub(super) fn read(mut book: Book) -> Result<CanonicalText> {
    if book.contains("META-INF/manifest.xml") {
        super::package::xml(&book.part("META-INF/manifest.xml")?, |event| {
            if let Event::Start(tag) | Event::Empty(tag) = event
                && tag.local_name().as_ref() == "encryption-data"
            {
                return Err(Failure::Password);
            }
            Ok(())
        })?;
    }
    let xml = book.part("content.xml")?;
    let mut reader = NsReader::from_str(&xml);
    reader.config_mut().expand_empty_elements = true;
    let mut doc = Content::default();
    let mut depth = 0usize;
    let mut body = None;
    let mut skip = None;
    loop {
        let event = reader.read_event().map_err(|_| Failure::Corrupt)?;
        let (ns, event) = reader.resolver().resolve_event(event);
        let schema = match ns {
            ResolveResult::Bound(n) => n.0,
            ResolveResult::Unbound => "",
            ResolveResult::Unknown(_) => return Err(Failure::Corrupt),
        };
        match event {
            Event::Start(tag) => {
                depth += 1;
                if depth > 256 {
                    return Err(Failure::Unsupported);
                }
                if skip.is_some() {
                    continue;
                }
                match (schema, tag.local_name().as_ref()) {
                    (OFFICE, "body") => body = Some(depth),
                    (OFFICE, "annotation") | (TEXT, "tracked-changes") => skip = Some(depth),
                    _ if body.is_some() => doc.start(reader.resolver(), &tag, schema)?,
                    _ => {}
                }
            }
            Event::End(tag) => {
                if skip == Some(depth) {
                    skip = None;
                } else if body == Some(depth) {
                    body = None;
                } else if body.is_some() && skip.is_none() {
                    doc.end(schema, tag.local_name().as_ref())?;
                }
                depth = depth.checked_sub(1).ok_or(Failure::Corrupt)?;
            }
            Event::DocType(_) => return Err(Failure::Corrupt),
            Event::Eof if depth == 0 => break,
            Event::Eof => return Err(Failure::Corrupt),
            _ if skip.is_some() => {}
            Event::Text(value) if let Some(p) = &mut doc.paragraph => p.push_str(&value),
            Event::CData(value) if let Some(p) = &mut doc.paragraph => p.push_str(&value),
            Event::GeneralRef(r) if let Some(p) = &mut doc.paragraph => {
                if let Some(ch) = r.resolve_char_ref().map_err(|_| Failure::Corrupt)? {
                    p.push(ch);
                } else {
                    p.push_str(
                        quick_xml::escape::resolve_predefined_entity(&r).ok_or(Failure::Corrupt)?,
                    );
                }
            }
            _ => {}
        }
        if doc.output.partial {
            break;
        }
    }
    let mut result = doc.output.text.finish();
    result.sheet_names = doc.output.names;
    result.partial |= doc.output.partial;
    Ok(result)
}
