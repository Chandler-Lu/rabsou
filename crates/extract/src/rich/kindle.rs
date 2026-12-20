// SPDX-License-Identifier: AGPL-3.0-only
//! 用 mobi 读记录目录和编码。PalmDOC 记录尾部含可变长索引、跨记录字符副本，须逐条剥离。
use super::{Failure, MAX_TEXT_BYTES, Paragraphs, Result};
use mobi::{Mobi, headers::TextEncoding};

fn short(data: &[u8], offset: usize) -> Result<usize> {
    let bytes = data.get(offset..offset + 2).ok_or(Failure::Corrupt)?;
    Ok(u16::from_be_bytes(bytes.try_into().unwrap()) as usize)
}
fn word(data: &[u8], offset: usize) -> Result<usize> {
    let bytes = data.get(offset..offset + 4).ok_or(Failure::Corrupt)?;
    Ok(u32::from_be_bytes(bytes.try_into().unwrap()) as usize)
}

fn strip(mut data: &[u8], flags: usize) -> Result<&[u8]> {
    for _ in 0..(flags >> 1).count_ones() {
        let mut len = 0;
        let mut done = false;
        for (i, &b) in data.iter().rev().take(4).enumerate() {
            len |= ((b & 127) as usize) << (7 * i);
            if b & 128 != 0 {
                done = len > i;
                break;
            }
        }
        if !done || len > data.len() {
            return Err(Failure::Corrupt);
        }
        data = &data[..data.len() - len];
    }
    if flags & 1 != 0 {
        let len = 1 + usize::from(data.last().ok_or(Failure::Corrupt)? & 3);
        data = &data[..data.len().checked_sub(len).ok_or(Failure::Corrupt)?];
    }
    Ok(data)
}

fn expand(mut data: &[u8], out: &mut Vec<u8>) -> Result<()> {
    let start = out.len();
    while let Some((&token, rest)) = data.split_first() {
        data = rest;
        match token {
            1..=8 => {
                let (raw, rest) = data
                    .split_at_checked(token as usize)
                    .ok_or(Failure::Corrupt)?;
                out.extend_from_slice(raw);
                data = rest;
            }
            0x80..=0xbf => {
                let (&b, rest) = data.split_first().ok_or(Failure::Corrupt)?;
                data = rest;
                let pair = u16::from_be_bytes([token & 63, b]) as usize;
                let distance = pair >> 3;
                if distance == 0 || distance > out.len() - start {
                    return Err(Failure::Corrupt);
                }
                // 引用区允许与输出区重叠。
                for _ in 0..3 + (pair & 7) {
                    out.push(out[out.len() - distance]);
                }
            }
            0xc0.. => out.extend_from_slice(&[b' ', token ^ 0x80]),
            _ => out.push(token),
        }
        if out.len() > MAX_TEXT_BYTES {
            return Err(Failure::Limit);
        }
    }
    Ok(())
}

pub(super) fn read(data: &[u8], output: &mut Paragraphs) -> Result<()> {
    let count = short(data, 76)?;
    let start = 78 + count * 8;
    if count < 2 || word(data, 78)? != start + 2 || short(data, start)? != 0 {
        return Err(Failure::Unsupported);
    }
    let mut last = start + 2;
    for i in 1..count {
        let next = word(data, 78 + i * 8)?;
        if next < last || next > data.len() {
            return Err(Failure::Corrupt);
        }
        last = next;
    }
    let header = data
        .get(start + 2..word(data, 86)?)
        .ok_or(Failure::Corrupt)?;
    if header.get(16..20) != Some(b"MOBI") {
        return Err(Failure::Corrupt);
    }
    if short(header, 12)? != 0 {
        return Err(Failure::Password);
    }
    let compression = short(header, 0)?;
    if !matches!(compression, 1 | 2) {
        return Err(Failure::Unsupported);
    }
    let size = word(header, 4)?;
    if size > MAX_TEXT_BYTES {
        return Err(Failure::Limit);
    }
    let n = short(header, 8)?;
    if n == 0 || n >= count {
        return Err(Failure::Corrupt);
    }
    let flags = if word(header, 20)? >= 228 {
        short(header, 242)?
    } else {
        0
    };
    let book = Mobi::from_read(data).map_err(|_| Failure::Corrupt)?;
    let records = book.raw_records();
    let mut html = Vec::new();
    for record in &records.records()[1..=n] {
        let bytes = strip(record.content, flags)?;
        if compression == 2 {
            expand(bytes, &mut html)?;
        } else {
            html.extend_from_slice(bytes);
        }
    }
    if html.len() < size {
        return Err(Failure::Corrupt);
    }
    html.truncate(size);
    // KF8 的第一条流为正文，后续流通常是样式表或矢量资源。
    if word(header, 36)? >= 8 {
        let flow = word(header, 192)?;
        if flow != u32::MAX as usize && flow != 0 {
            let fdst = records.records().get(flow).ok_or(Failure::Corrupt)?.content;
            if !fdst.starts_with(b"FDST") || word(fdst, 16)? > html.len() {
                return Err(Failure::Corrupt);
            }
            html.truncate(word(fdst, 16)?);
        }
    }
    match book.text_encoding() {
        TextEncoding::UTF8 => {
            output.html(std::str::from_utf8(&html).map_err(|_| Failure::Corrupt)?)
        }
        TextEncoding::CP1252 => output.html(&encoding_rs::WINDOWS_1252.decode(&html).0),
        _ => return Err(Failure::Unsupported),
    }
    Ok(())
}
