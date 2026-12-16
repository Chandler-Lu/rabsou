// SPDX-License-Identifier: AGPL-3.0-only
//! 仅处理已选定的文本格式。先识别 BOM，再尝试无损解码，禁止用替换字符掩盖解码失败。
use crate::Failure;
use encoding_rs::{Encoding, GB18030, UTF_8, UTF_16BE, UTF_16LE};
use std::{borrow::Cow, fs::File, io::Read, path::Path};
use text::{CanonicalText, MAX_TEXT_BYTES};

fn detect(bytes: &[u8], cut: bool) -> (&'static Encoding, usize) {
    if let Some(pair) = Encoding::for_bom(bytes) {
        return pair;
    }
    // 无 BOM 的 UTF-16：以 ASCII 和换行在高字节留下的零字节为线索。
    let sample = &bytes[..bytes.len().min(8192)];
    let mut scores = [0usize; 2];
    for pair in sample.chunks_exact(2) {
        for i in 0..2 {
            if pair[i] == 0 {
                scores[i] += match pair[1 - i] {
                    b'\n' | b'\r' => 4,
                    b' '..=b'~' | b'\t' => 1,
                    _ => 0,
                };
            }
        }
    }
    if bytes.len().is_multiple_of(2)
        && scores[0].max(scores[1]) >= 2
        && scores[0].max(scores[1]) > scores[0].min(scores[1]) * 2
    {
        return (
            if scores[1] > scores[0] {
                UTF_16LE
            } else {
                UTF_16BE
            },
            0,
        );
    }
    if std::str::from_utf8(bytes)
        .err()
        .is_none_or(|e| cut && e.error_len().is_none())
    {
        (UTF_8, 0)
    } else {
        (GB18030, 0)
    }
}

pub(super) fn decode(bytes: &[u8], cut: bool) -> Result<Cow<'_, str>, Failure> {
    let (enc, skip) = detect(bytes, cut);
    let data = &bytes[skip..];
    let tail = if cut { 3 } else { 0 };
    for trim in 0..=tail.min(data.len()) {
        if let Some(s) =
            enc.decode_without_bom_handling_and_without_replacement(&data[..data.len() - trim])
        {
            return Ok(s);
        }
    }
    Err(Failure::Corrupt)
}

pub(super) fn read(path: &Path) -> Result<CanonicalText, Failure> {
    let file = File::open(path).map_err(|_| Failure::Io)?;
    let limit = MAX_TEXT_BYTES * 2;
    let mut bytes = Vec::new();
    file.take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| Failure::Io)?;
    let cut = bytes.len() > limit;
    bytes.truncate(limit);
    let raw = decode(&bytes, cut)?;
    let mut result = CanonicalText::from_lines(&raw);
    result.partial |= cut;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use text::Loc;

    #[test]
    fn decode_encodings_and_preserve_line_numbers() {
        let raw = "第一行\r\n\r\n编程😀测试";
        let mut variants = vec![
            raw.as_bytes().to_vec(),
            [b"\xef\xbb\xbf", raw.as_bytes()].concat(),
            GB18030.encode(raw).0.into_owned(),
        ];
        for little in [true, false] {
            let data = raw
                .encode_utf16()
                .flat_map(|x| {
                    if little {
                        x.to_le_bytes()
                    } else {
                        x.to_be_bytes()
                    }
                })
                .collect::<Vec<_>>();
            let mark = if little { b"\xff\xfe" } else { b"\xfe\xff" };
            variants.push([&mark[..], &data[..]].concat());
            variants.push(data);
        }
        for bytes in variants {
            let doc = CanonicalText::from_lines(&decode(&bytes, false).unwrap());
            assert_eq!(doc.text, "第一行\n编程😀测试");
            assert_eq!(
                doc.loc_at(doc.text.find('编').unwrap()),
                Some(Loc::Line { line: 2 })
            );
        }
        assert_eq!(decode(b"\xff\xfe\x01", false), Err(Failure::Corrupt));
        assert_eq!(decode(b"\xef\xbb\xbf\xff", false), Err(Failure::Corrupt));
    }
}
