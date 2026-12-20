// SPDX-License-Identifier: AGPL-3.0-only
//! 只读取压缩包里的文本条目，既不访问网络也不在磁盘上解包。
use super::*;
use quick_xml::{
    Reader, XmlVersion,
    events::{BytesStart, Event},
};
use std::collections::HashMap;
use zip::ZipArchive;

pub(super) struct Book {
    zip: ZipArchive<Box<dyn crate::source::Input>>,
    remaining: u64,
}

impl Book {
    pub(super) fn contains(&self, name: &str) -> bool {
        self.zip.index_for_name(name).is_some()
    }

    pub(super) fn part(&mut self, name: &str) -> Result<String> {
        let item = self.zip.by_name(name).map_err(|_| Failure::Corrupt)?;
        let limit = self.remaining.min(32 << 20);
        if item.size() > limit {
            return Err(Failure::Unsupported);
        }
        let mut bytes = Vec::new();
        item.take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Failure::Corrupt)?;
        if bytes.len() as u64 > limit {
            return Err(Failure::Unsupported);
        }
        self.remaining -= bytes.len() as u64;
        String::from_utf8(bytes).map_err(|_| Failure::Corrupt)
    }
}

pub(super) fn xml(input: &str, mut visit: impl FnMut(Event<'_>) -> Result<()>) -> Result<()> {
    let mut reader = Reader::from_str(input);
    let mut depth = 0usize;
    loop {
        let event = reader.read_event().map_err(|_| Failure::Corrupt)?;
        match &event {
            Event::Eof if depth == 0 => return Ok(()),
            Event::DocType(_) | Event::Eof => return Err(Failure::Corrupt),
            Event::Start(_) => {
                depth += 1;
                if depth > 256 {
                    return Err(Failure::Corrupt);
                }
            }
            Event::End(_) => depth = depth.checked_sub(1).ok_or(Failure::Corrupt)?,
            _ => {}
        }
        visit(event)?;
    }
}

fn attr(node: &BytesStart<'_>, key: &str) -> Result<String> {
    for item in node.attributes() {
        let item = item.map_err(|_| Failure::Corrupt)?;
        if item.key.0 == key {
            return item
                .normalized_value(XmlVersion::Implicit1_0)
                .map(|s| s.into_owned())
                .map_err(|_| Failure::Corrupt);
        }
    }
    Err(Failure::Corrupt)
}

fn resolve(base: &str, href: &str) -> Result<String> {
    let decoded = percent_encoding::percent_decode_str(href.split('#').next().unwrap_or_default())
        .decode_utf8()
        .map_err(|_| Failure::Corrupt)?;
    if decoded.starts_with('/') || decoded.contains([':', '\\', '\0']) {
        return Err(Failure::Unsupported);
    }
    let mut parts = Vec::new();
    for part in base.split('/').chain(decoded.split('/')) {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop().ok_or(Failure::Corrupt)?;
            }
            value => parts.push(value),
        }
    }
    Ok(parts.join("/"))
}

fn epub(mut book: Book) -> Result<CanonicalText> {
    let mut file = None;
    xml(&book.part("META-INF/container.xml")?, |event| {
        if let Event::Start(node) | Event::Empty(node) = event
            && node.local_name().into_inner() == "rootfile"
            && file.is_none()
        {
            file = Some(resolve("", &attr(&node, "full-path")?)?);
        }
        Ok(())
    })?;
    let file = file.ok_or(Failure::Corrupt)?;
    let base = file.rsplit_once('/').map_or("", |p| p.0);
    let mut items = HashMap::new();
    let mut order = Vec::new();
    xml(&book.part(&file)?, |event| {
        if let Event::Start(node) | Event::Empty(node) = event {
            match node.local_name().into_inner() {
                "item" => {
                    items.insert(
                        attr(&node, "id")?,
                        (attr(&node, "href")?, attr(&node, "media-type")?),
                    );
                }
                "itemref" => order.push(attr(&node, "idref")?),
                _ => {}
            }
        }
        Ok(())
    })?;
    let mut out = Paragraphs::default();
    let mut partial = false;
    for id in order {
        if out.out.is_partial() {
            break;
        }
        let Some((href, mime)) = items.get(&id) else {
            partial = true;
            continue;
        };
        if !matches!(mime.as_str(), "application/xhtml+xml" | "text/html") {
            continue;
        }
        let Ok(name) = resolve(base, href) else {
            partial = true;
            continue;
        };
        match book.part(&name) {
            Ok(html) => out.html(&html),
            Err(_) => partial = true,
        }
    }
    let mut text = out.out.finish();
    text.partial |= partial;
    Ok(text)
}

fn ofd(mut book: Book) -> Result<CanonicalText> {
    let mut names = book
        .zip
        .file_names()
        .flatten()
        .filter(|s| s.contains("/Pages/") && s.ends_with("/Content.xml"))
        .map(|s| s.into_owned())
        .collect::<Vec<_>>();
    names.sort_by_key(|name| {
        name.split('/')
            .rev()
            .nth(1)
            .and_then(|s| s.strip_prefix("Page_"))
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(usize::MAX)
    });
    let mut out = TextBuilder::default();
    for name in names {
        let mut text = false;
        xml(&book.part(&name)?, |e| {
            match e {
                Event::Start(n) if n.local_name().into_inner() == "TextCode" => text = true,
                Event::End(n) if n.local_name().into_inner() == "TextCode" => text = false,
                Event::End(n) if n.local_name().into_inner() == "TextObject" => out.boundary(),
                Event::Text(value) if text => out.push(Loc::Whole, &value),
                Event::CData(value) if text => out.push(Loc::Whole, &value),
                Event::GeneralRef(r) if text => {
                    if let Some(ch) = r.resolve_char_ref().map_err(|_| Failure::Corrupt)? {
                        out.push(Loc::Whole, ch.encode_utf8(&mut [0; 4]))
                    } else {
                        out.push(
                            Loc::Whole,
                            quick_xml::escape::resolve_predefined_entity(&r)
                                .ok_or(Failure::Corrupt)?,
                        )
                    }
                }
                _ => {}
            }
            Ok(())
        })?;
        out.boundary();
        if out.is_partial() {
            break;
        }
    }
    Ok(out.finish())
}

pub(super) fn read(mut file: Box<dyn crate::source::Input>, kind: Kind) -> Result<CanonicalText> {
    if file
        .seek(std::io::SeekFrom::End(0))
        .map_err(|_| Failure::Io)?
        > 512 << 20
    {
        return Err(Failure::Unsupported);
    }
    file.rewind().map_err(|_| Failure::Io)?;
    let zip = ZipArchive::new(file).map_err(|_| Failure::Corrupt)?;
    if zip.len() > 20000 {
        return Err(Failure::Unsupported);
    }
    let book = Book {
        zip,
        remaining: 128 << 20,
    };
    match kind {
        Kind::Xmind => super::notes::xmind(book),
        Kind::Ofd => ofd(book),
        Kind::Epub => epub(book),
        Kind::Odf => super::odf::read(book),
        _ => Err(Failure::Unsupported),
    }
}
