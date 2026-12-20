// SPDX-License-Identifier: AGPL-3.0-only
//! IWA 的每个分块独立使用原始 Snappy。消息可能跨块，先在预算内拼接再读字段。
use crate::Failure::{self, Corrupt, Limit};
use snap::raw::{Decoder, decompress_len};
use text::{Loc, TextBuilder};

type Result<T> = std::result::Result<T, Failure>;

fn take<'a>(input: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (data, rest) = input.split_at_checked(n).ok_or(Corrupt)?;
    *input = rest;
    Ok(data)
}

fn varint(input: &mut &[u8]) -> Result<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let b = take(input, 1)?[0];
        if shift == 63 && b > 1 {
            return Err(Corrupt);
        }
        value |= u64::from(b & 127) << shift;
        if b < 128 {
            return Ok(value);
        }
    }
    Err(Corrupt)
}

fn bytes<'a>(input: &mut &'a [u8]) -> Result<&'a [u8]> {
    let n = varint(input)?;
    take(input, n.try_into().map_err(|_| Limit)?)
}

enum Value<'a> {
    Number(u64),
    Data(&'a [u8]),
    Fixed,
}

fn fields<'a>(
    mut input: &'a [u8],
    mut visit: impl FnMut(u64, Value<'a>) -> Result<()>,
) -> Result<()> {
    while !input.is_empty() {
        let tag = varint(&mut input)?;
        if tag >> 3 == 0 || tag > u32::MAX as u64 {
            return Err(Corrupt);
        }
        let field = match tag & 7 {
            0 => Value::Number(varint(&mut input)?),
            2 => Value::Data(bytes(&mut input)?),
            n @ (1 | 5) => {
                take(&mut input, if n == 1 { 8 } else { 4 })?;
                Value::Fixed
            }
            _ => return Err(Corrupt),
        };
        visit(tag >> 3, field)?;
    }
    Ok(())
}

fn unpack(mut input: &[u8], budget: &mut usize) -> Result<Vec<u8>> {
    let mut result = Vec::new();
    let mut decoder = Decoder::new();
    while !input.is_empty() {
        let header = take(&mut input, 4)?;
        if header[0] != 0 {
            return Err(Corrupt);
        }
        let n = u32::from_le_bytes([header[1], header[2], header[3], 0]) as usize;
        let data = take(&mut input, n)?;
        let len = decompress_len(data).map_err(|_| Corrupt)?;
        if len > 16 << 20 || len > *budget {
            return Err(Limit);
        }
        *budget -= len;
        let start = result.len();
        result.resize(start + len, 0);
        decoder
            .decompress(data, &mut result[start..])
            .map_err(|_| Corrupt)?;
    }
    Ok(result)
}

#[derive(Default)]
pub(super) struct Text {
    pub out: TextBuilder,
    pub paragraphs: bool,
    next: u32,
}

impl Text {
    fn add(&mut self, data: &[u8], slide: Option<u32>, table: bool) -> Result<()> {
        let value = std::str::from_utf8(data)
            .map_err(|_| Corrupt)?
            .replace('\u{fffc}', "");
        if value.trim().is_empty() {
            return Ok(());
        }
        let loc = if let Some(slide) = slide {
            Loc::Slide {
                slide,
                shape: self.next,
                notes: false,
            }
        } else if self.paragraphs && !table {
            Loc::Para {
                index: self.next,
                heading: 0,
            }
        } else {
            Loc::Whole
        };
        self.next += 1;
        for line in value.split(['\n', '\r']) {
            self.out.boundary();
            self.out.push(loc, line)
        }
        Ok(())
    }

    pub fn part(
        &mut self,
        compressed: &[u8],
        budget: &mut usize,
        slide: Option<u32>,
    ) -> Result<()> {
        let raw = unpack(compressed, budget)?;
        let mut stream = raw.as_slice();
        while !stream.is_empty() && !self.out.is_partial() {
            let header = bytes(&mut stream)?;
            fields(header, |key, value| {
                let (2, Value::Data(info)) = (key, value) else {
                    return Ok(());
                };
                let (mut kind, mut size) = (None, None);
                fields(info, |key, value| {
                    match (key, value) {
                        (1, Value::Number(n)) => kind = Some(n),
                        (3, Value::Number(n)) => size = Some(n),
                        _ => {}
                    }
                    Ok(())
                })?;
                let msg = take(
                    &mut stream,
                    usize::try_from(size.ok_or(Corrupt)?).map_err(|_| Limit)?,
                )?;
                let kind = kind.ok_or(Corrupt)?;
                if !matches!(kind, 2001 | 6005) {
                    return Ok(());
                }
                fields(msg, |key, value| {
                    let (3, Value::Data(v)) = (key, value) else {
                        return Ok(());
                    };
                    if kind == 2001 {
                        return self.add(v, slide, false);
                    }
                    fields(v, |key, value| {
                        if let (3, Value::Data(cell)) = (key, value) {
                            self.add(cell, slide, true)?
                        }
                        Ok(())
                    })
                })
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_bad_lengths_and_oversized_blocks() {
        assert!(varint(&mut &[255; 10][..]).is_err());
        assert!(bytes(&mut &[4, 1][..]).is_err());
        assert_eq!(unpack(&[0, 1, 0, 0, 127], &mut 12), Err(Limit));
        assert_eq!(unpack(&[1, 1, 0, 0, 1], &mut 12), Err(Corrupt));
    }
}
