// SPDX-License-Identifier: AGPL-3.0-only
//! ITSF 目录只取 HTML，按 PMGL 叶子链顺序读取，不执行帮助文件里的命令。
use super::{Failure, Paragraphs, Result};
use encoding_rs::{BIG5, EUC_KR, Encoding, GBK, SHIFT_JIS, WINDOWS_1251, WINDOWS_1252};
use lzxd::{Lzxd, WindowSize};

const FRAME: usize = 32768;
const LIMIT: usize = 128 << 20;

fn slice(bytes: &[u8], pos: usize, len: usize) -> Result<&[u8]> {
    bytes
        .get(pos..)
        .and_then(|s| s.get(..len))
        .ok_or(Failure::Corrupt)
}

fn word(data: &[u8], pos: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(slice(data, pos, 4)?.try_into().unwrap()) as usize)
}

fn wide(data: &[u8], pos: usize) -> Result<usize> {
    usize::try_from(u64::from_le_bytes(slice(data, pos, 8)?.try_into().unwrap()))
        .map_err(|_| Failure::Limit)
}

fn number(input: &mut &[u8]) -> Result<usize> {
    let mut n = 0usize;
    loop {
        let (&byte, rest) = input.split_first().ok_or(Failure::Corrupt)?;
        *input = rest;
        n = n.checked_mul(128).ok_or(Failure::Corrupt)? + usize::from(byte & 127);
        if byte < 128 {
            return Ok(n);
        }
    }
}

#[derive(Default)]
struct Directory<'a> {
    pages: Vec<(usize, usize, usize)>,
    content: &'a [u8],
    control: &'a [u8],
    reset: &'a [u8],
    bytes: usize,
}

impl<'a> Directory<'a> {
    fn leaf(&mut self, page: &[u8], body: &'a [u8]) -> Result<()> {
        if !page.starts_with(b"PMGL") {
            return Err(Failure::Corrupt);
        }
        let end = page
            .len()
            .checked_sub(word(page, 4)?)
            .ok_or(Failure::Corrupt)?;
        let mut entries = page.get(20..end).ok_or(Failure::Corrupt)?;
        while !entries.is_empty() {
            let len = number(&mut entries)?;
            let (name, rest) = entries.split_at_checked(len).ok_or(Failure::Corrupt)?;
            entries = rest;
            let section = number(&mut entries)?;
            let offset = number(&mut entries)?;
            let size = number(&mut entries)?;
            if section == 0 && name.starts_with(b"::DataSpace/Storage/MSCompressed/") {
                let part = slice(body, offset, size)?;
                if name.ends_with(b"/ResetTable") {
                    self.reset = part;
                } else if name.ends_with(b"/ControlData") {
                    self.control = part;
                } else if name.ends_with(b"/Content") {
                    self.content = part;
                }
            } else if name.starts_with(b"/")
                && size > 0
                && name.rsplit(|b| *b == b'.').next().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case(b"htm")
                        || ext.eq_ignore_ascii_case(b"html")
                        || ext.eq_ignore_ascii_case(b"xhtml")
                })
            {
                if size > LIMIT - self.bytes || self.pages.len() >= 100_000 {
                    return Err(Failure::Limit);
                }
                self.bytes += size;
                self.pages.push((section, offset, size));
            }
        }
        Ok(())
    }

    fn decompress(&self) -> Result<Vec<u8>> {
        let table = self.reset;
        let control = self.control;
        if slice(control, 4, 4)? != b"LZXC" || wide(table, 32)? != FRAME || word(table, 8)? != 8 {
            return Err(Failure::Unsupported);
        }
        let unit = match word(control, 8)? {
            1 => 1,
            2 => FRAME,
            _ => return Err(Failure::Unsupported),
        };
        let interval = word(control, 12)? * unit / FRAME;
        let window = match word(control, 16)? * unit {
            32768 => WindowSize::KB32,
            65536 => WindowSize::KB64,
            131072 => WindowSize::KB128,
            262144 => WindowSize::KB256,
            524288 => WindowSize::KB512,
            1048576 => WindowSize::MB1,
            2097152 => WindowSize::MB2,
            _ => return Err(Failure::Unsupported),
        };
        let len = wide(table, 16)?;
        let compressed = wide(table, 24)?;
        let count = word(table, 4)?;
        let first = word(table, 12)?;
        if len > LIMIT {
            return Err(Failure::Limit);
        }
        if interval == 0
            || count != len.div_ceil(FRAME)
            || compressed > self.content.len()
            || wide(table, first)? != 0
        {
            return Err(Failure::Corrupt);
        }
        let mut out = Vec::with_capacity(count * FRAME);
        let mut decoder = Lzxd::new(window);
        let mut pos = 0;
        for i in 0..count {
            if i > 0 && i % interval == 0 {
                decoder.reset();
            }
            let end = if i + 1 == count {
                compressed
            } else {
                wide(table, first + 8 * (i + 1))?
            };
            let chunk = self.content.get(pos..end).ok_or(Failure::Corrupt)?;
            let bytes = decoder
                .decompress_next(chunk, FRAME)
                .map_err(|_| Failure::Corrupt)?;
            out.extend_from_slice(bytes);
            pos = end;
        }
        out.truncate(len);
        Ok(out)
    }
}

fn encoding(lang: usize) -> &'static Encoding {
    match lang & 0xffff {
        0x404 | 0xc04 | 0x1404 => BIG5,
        0x804 | 0x1004 => GBK,
        0x411 => SHIFT_JIS,
        0x412 => EUC_KR,
        0x419 => WINDOWS_1251,
        _ => WINDOWS_1252,
    }
}

pub(super) fn read(data: &[u8], output: &mut Paragraphs) -> Result<()> {
    if !data.starts_with(b"ITSF") {
        return Err(Failure::Corrupt);
    }
    let offset = wide(data, 72)?;
    let len = wide(data, 80)?;
    let dir = slice(data, offset, len)?;
    let base = match word(data, 4)? {
        2 => offset + len,
        3 => wide(data, 88)?,
        _ => return Err(Failure::Unsupported),
    };
    let body = data.get(base..).ok_or(Failure::Corrupt)?;
    if !dir.starts_with(b"ITSP") {
        return Err(Failure::Corrupt);
    }
    let size = word(dir, 16)?;
    let mut index = word(dir, 32)?;
    let pages = dir.get(word(dir, 8)?..).ok_or(Failure::Corrupt)?;
    if !(20..=65536).contains(&size) {
        return Err(Failure::Corrupt);
    }
    let mut seen = std::collections::HashSet::new();
    let mut directory = Directory::default();
    while index != u32::MAX as usize {
        if !seen.insert(index) {
            return Err(Failure::Corrupt);
        }
        let page = slice(pages, index * size, size)?;
        directory.leaf(page, body)?;
        index = word(page, 16)?;
    }
    let content = if directory.pages.iter().any(|p| p.0 == 1) {
        directory.decompress()?
    } else {
        Vec::new()
    };
    let code = encoding(word(data, 20)?);
    for (section, offset, size) in directory.pages {
        let source = match section {
            0 => body,
            1 => content.as_slice(),
            _ => return Err(Failure::Unsupported),
        };
        let page = slice(source, offset, size)?;
        if let Ok(utf8) = std::str::from_utf8(page) {
            output.html(utf8.trim_start_matches('\u{feff}'));
        } else {
            output.html(&code.decode(page).0);
        }
        if output.out.is_partial() {
            break;
        }
    }
    Ok(())
}
