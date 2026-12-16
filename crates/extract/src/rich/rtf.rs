// SPDX-License-Identifier: AGPL-3.0-only
//! 只读 RTF 正文。分组状态有深度限制，忽略二进制对象和域指令，保留域的显示内容。
use super::*;
use encoding_rs::{BIG5, Encoding, GBK, SHIFT_JIS, UTF_8, WINDOWS_1252};

#[derive(Clone, Copy)]
struct State {
    skip: bool,
    hidden: bool,
    encoding: &'static Encoding,
    fallback: usize,
}

fn encoding(page: i32) -> Result<&'static Encoding> {
    Ok(match page {
        936 => GBK,
        950 => BIG5,
        932 => SHIFT_JIS,
        65001 => UTF_8,
        _ => {
            Encoding::for_label(format!("windows-{page}").as_bytes()).ok_or(Failure::Unsupported)?
        }
    })
}

#[derive(Default)]
struct Line {
    raw: Vec<u8>,
    units: Vec<u16>,
}

impl Line {
    fn flush(&mut self, state: State) -> Result<()> {
        if !self.raw.is_empty() {
            let text = state
                .encoding
                .decode_without_bom_handling_and_without_replacement(&self.raw)
                .ok_or(Failure::Corrupt)?;
            self.units.extend(text.encode_utf16());
            self.raw.clear();
        }
        Ok(())
    }
    fn end(&mut self, out: &mut Paragraphs) {
        out.add(&String::from_utf16_lossy(&self.units), 0);
        self.units.clear()
    }
}

pub(super) fn read(data: &[u8], out: &mut Paragraphs) -> Result<()> {
    if !data.starts_with(b"{\\rtf") {
        return Err(Failure::Corrupt);
    }
    let mut state = State {
        skip: false,
        hidden: false,
        encoding: WINDOWS_1252,
        fallback: 1,
    };
    let mut stack = Vec::new();
    let mut line = Line::default();
    let mut fallback = 0usize;
    let mut i = 0;
    while i < data.len() {
        let ch = data[i];
        i += 1;
        if ch == b'\r' || ch == b'\n' {
            continue;
        }
        if ch == b'{' || ch == b'}' {
            line.flush(state)?;
            fallback = 0;
            if ch == b'{' {
                if stack.len() >= 256 {
                    return Err(Failure::Corrupt);
                }
                stack.push(state)
            } else {
                state = stack.pop().ok_or(Failure::Corrupt)?;
            }
            continue;
        }
        let byte = if ch != b'\\' {
            Some(ch)
        } else {
            let code = *data.get(i).ok_or(Failure::Corrupt)?;
            i += 1;
            match code {
                b'\'' => {
                    let digits = std::str::from_utf8(data.get(i..i + 2).ok_or(Failure::Corrupt)?)
                        .map_err(|_| Failure::Corrupt)?;
                    i += 2;
                    Some(u8::from_str_radix(digits, 16).map_err(|_| Failure::Corrupt)?)
                }
                b'{' | b'}' | b'\\' => Some(code),
                b'~' => Some(b' '),
                b'*' => {
                    state.skip = true;
                    None
                }
                _ if !code.is_ascii_alphabetic() => None,
                _ => {
                    line.flush(state)?;
                    let start = i - 1;
                    while data.get(i).is_some_and(u8::is_ascii_alphabetic) {
                        i += 1
                    }
                    let word = &data[start..i];
                    let begin = i;
                    if data.get(i) == Some(&b'-') {
                        i += 1
                    }
                    while data.get(i).is_some_and(u8::is_ascii_digit) {
                        i += 1
                    }
                    let n = if begin == i {
                        None
                    } else {
                        Some(
                            std::str::from_utf8(&data[begin..i])
                                .ok()
                                .and_then(|s| s.parse::<i32>().ok())
                                .ok_or(Failure::Corrupt)?,
                        )
                    };
                    if data.get(i) == Some(&b' ') {
                        i += 1
                    }
                    match word {
                        b"fonttbl" | b"colortbl" | b"stylesheet" | b"info" | b"pict"
                        | b"object" | b"fldinst" | b"listtable" | b"listoverridetable"
                        | b"generator" | b"datastore" | b"xmlnstbl" | b"themedata" => {
                            state.skip = true
                        }
                        b"bin" => {
                            let len = usize::try_from(n.ok_or(Failure::Corrupt)?)
                                .map_err(|_| Failure::Corrupt)?;
                            if len > data.len() - i {
                                return Err(Failure::Corrupt);
                            }
                            i += len;
                        }
                        b"v" => state.hidden = n != Some(0),
                        b"uc" => {
                            state.fallback = usize::try_from(n.unwrap_or(1))
                                .ok()
                                .filter(|v| *v <= 255)
                                .ok_or(Failure::Corrupt)?
                        }
                        b"ansicpg" if !state.skip => {
                            state.encoding = encoding(n.ok_or(Failure::Corrupt)?)?
                        }
                        _ if state.skip || state.hidden => {}
                        b"u" => {
                            line.units.push(n.ok_or(Failure::Corrupt)? as u16);
                            fallback = state.fallback;
                        }
                        b"par" | b"line" | b"row" | b"page" | b"sect" => line.end(out),
                        b"tab" | b"cell" => line.units.push(9),
                        b"emdash" => line.units.push(0x2014),
                        b"endash" => line.units.push(0x2013),
                        b"bullet" => line.units.push(0x2022),
                        b"lquote" => line.units.push(0x2018),
                        b"rquote" => line.units.push(0x2019),
                        b"ldblquote" => line.units.push(0x201c),
                        b"rdblquote" => line.units.push(0x201d),
                        _ => {}
                    }
                    None
                }
            }
        };
        if let Some(byte) = byte
            && !state.skip
            && !state.hidden
        {
            if fallback > 0 {
                fallback -= 1
            } else {
                line.raw.push(byte)
            }
        }
    }
    if !stack.is_empty() {
        return Err(Failure::Corrupt);
    }
    line.flush(state)?;
    line.end(out);
    Ok(())
}
