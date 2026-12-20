// SPDX-License-Identifier: AGPL-3.0-only
//! ZIP 和 7z 目录与成员读取仅在解析进程内运行，成员名从不传给文件系统。
mod seven;
use crate::{Failure, Source, source::Input};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    io::{self, Read, Seek},
};
use unicode_normalization::UnicodeNormalization;
use zip::{ExtraField, ZipArchive};

pub const MAX_MEMBERS: usize = 10_000;
const MAX_MEMBER: u64 = 256 << 20;
const MAX_TOTAL: u64 = 4 << 30;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Entry {
    pub index: usize,
    pub name: String,
    pub size: u64,
    pub compressed: u64,
    pub crc: u32,
    pub mtime: i64,
    pub encrypted: bool,
    pub failure: Option<Failure>,
    pub total_exceeded: bool,
}

#[derive(Serialize, Deserialize)]
pub struct Listing {
    pub entries: Vec<Entry>,
    pub partial: bool,
}

fn safe_name(name: &str) -> Option<String> {
    let normalized = name.replace('\\', "/");
    let path = normalized.trim_start_matches('/');
    if path.contains(['\0', ':']) || path.split('/').any(|s| matches!(s, "" | "." | "..")) {
        return None;
    }
    Some(path.nfc().collect())
}

fn limit(size: u64, compressed: u64, total: u64) -> bool {
    size > MAX_MEMBER
        || total > MAX_TOTAL
        || (size > 64 << 20 && size > compressed.saturating_mul(100))
}

impl Entry {
    pub fn limit_code(&self) -> Option<&'static str> {
        if self.failure != Some(Failure::Limit) {
            return None;
        }
        Some(if self.total_exceeded {
            "limit_total"
        } else if self.size > MAX_MEMBER {
            "limit_member"
        } else if limit(self.size, self.compressed, 0) {
            "limit_ratio"
        } else {
            "limit_solid"
        })
    }
}

pub struct Archive(Format);
enum Format {
    Zip(ZipArchive<Box<dyn Input>>),
    Seven(Box<seven::Seven>),
}

impl Archive {
    pub fn open(source: Source<'_>) -> Result<Self, Failure> {
        let mut input = source.reader()?;
        let mut signature = [0; 6];
        input
            .read_exact(&mut signature)
            .map_err(|_| Failure::Corrupt)?;
        input.rewind().map_err(|_| Failure::Io)?;
        let format = if signature == *b"7z\xbc\xaf\x27\x1c" {
            Format::Seven(Box::new(seven::Seven::open(input)?))
        } else {
            Format::Zip(ZipArchive::new(input).map_err(|_| Failure::Corrupt)?)
        };
        Ok(Self(format))
    }

    fn entry(zip: &mut ZipArchive<Box<dyn Input>>, index: usize) -> Result<Option<Entry>, Failure> {
        let item = zip.by_index_raw(index).map_err(|_| Failure::Corrupt)?;
        if item.is_dir() || item.is_symlink() {
            return Ok(None);
        }
        let raw = item.name_raw();
        let unicode = item.extra_data_fields().find_map(|field| match field {
            ExtraField::UnicodePath(path) => path
                .clone()
                .unwrap_valid(raw)
                .ok()
                .and_then(|s| String::from_utf8(s.into_vec()).ok()),
            _ => None,
        });
        let name = if let Some(name) = unicode {
            name
        } else if let Ok(value) = std::str::from_utf8(raw) {
            value.to_owned()
        } else if item.flags().as_u16() & (1 << 11) != 0 {
            return Ok(None);
        } else if let Some(value) =
            encoding_rs::GBK.decode_without_bom_handling_and_without_replacement(raw)
        {
            value.into_owned()
        } else {
            item.name().map_err(|_| Failure::Corrupt)?.into_owned()
        };
        let Some(name) = safe_name(&name) else {
            return Ok(None);
        };
        let mtime = item
            .last_modified()
            .and_then(|d| time::PrimitiveDateTime::try_from(d).ok())
            .map_or(0, |t| t.assume_utc().unix_timestamp() * 1000);
        let size = item.size();
        let compressed = item.compressed_size();
        let encrypted = item.encrypted();
        let failure = if encrypted {
            Some(Failure::Password)
        } else if limit(size, compressed, 0) {
            Some(Failure::Limit)
        } else {
            None
        };
        Ok(Some(Entry {
            index,
            name,
            size,
            compressed,
            crc: item.crc32(),
            mtime,
            encrypted,
            failure,
            total_exceeded: false,
        }))
    }

    pub fn list(&mut self) -> Result<Listing, Failure> {
        let mut entries = Vec::new();
        let mut names = HashSet::new();
        let mut total = 0u64;
        let (raw, mut partial) = match &mut self.0 {
            Format::Zip(zip) => {
                let raw = (0..zip.len().min(MAX_MEMBERS))
                    .filter_map(|i| Self::entry(zip, i).transpose())
                    .collect::<Result<Vec<_>, _>>()?;
                (raw, zip.len() > MAX_MEMBERS)
            }
            Format::Seven(seven) => seven.entries(),
        };
        for mut e in raw {
            if !names.insert(e.name.clone()) {
                partial = true;
                continue;
            }
            total = total.saturating_add(e.size);
            if total > MAX_TOTAL {
                e.failure = Some(Failure::Limit);
                e.total_exceeded = true;
            }
            entries.push(e);
        }
        // 同一包内的文件名若又是目录名，保留文件，防止与内层成员路径冲突。
        entries.retain(|entry| {
            let conflict = entry
                .name
                .match_indices('/')
                .any(|(i, _)| names.contains(&entry.name[..i]));
            partial |= conflict;
            !conflict
        });
        Ok(Listing { entries, partial })
    }

    /// 按目录顺序逐项交付，调用者处理完一个成员才解压下一个。
    pub fn selected(
        &mut self,
        wanted: &[Entry],
        mut emit: impl FnMut(Result<Vec<u8>, Failure>) -> io::Result<()>,
    ) -> io::Result<()> {
        if wanted.is_empty() {
            return Ok(());
        }
        let listing = self.list().map_err(|_| io::ErrorKind::InvalidData)?;
        let mut checked = listing.entries.iter();
        for entry in wanted {
            if entry.failure.is_some() || checked.find(|e| e.index == entry.index) != Some(entry) {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        match &mut self.0 {
            Format::Seven(seven) => seven.selected(wanted, emit),
            Format::Zip(zip) => {
                for entry in wanted {
                    let data = zip
                        .by_index(entry.index)
                        .map_err(|err| match err {
                            zip::result::ZipError::UnsupportedArchive(_) => Failure::Unsupported,
                            _ => Failure::Corrupt,
                        })
                        .and_then(|item| read_member(item, entry.size));
                    emit(data)?;
                }
                Ok(())
            }
        }
    }

    pub fn bytes(&mut self, expected: &Entry) -> Result<Vec<u8>, Failure> {
        if let Some(code) = expected.failure {
            return Err(code);
        }
        let mut data = Err(Failure::Corrupt);
        self.selected(std::slice::from_ref(expected), |result| {
            data = result;
            Ok(())
        })
        .map_err(|_| Failure::Corrupt)?;
        data
    }
}

fn read_member(item: impl Read, size: u64) -> Result<Vec<u8>, Failure> {
    let mut data = Vec::new();
    item.take(size.min(MAX_MEMBER) + 1)
        .read_to_end(&mut data)
        .map_err(|_| Failure::Corrupt)?;
    if data.len() as u64 > size {
        return Err(Failure::Limit);
    }
    if (data.len() as u64) < size {
        return Err(Failure::Corrupt);
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_boundaries() {
        for path in ["../a", "a/../b", "a//b", "a/./b", "D:\\test", "a\0b"] {
            assert!(safe_name(path).is_none());
        }
        assert_eq!(safe_name("/a\\e\u{301}.txt").as_deref(), Some("a/é.txt"));
        assert!(!limit(64 << 20, 1, MAX_TOTAL));
        assert!(limit((64 << 20) + 1, 1, 0));
        assert!(limit(1, 1, MAX_TOTAL + 1));
        assert!(limit(MAX_MEMBER + 1, MAX_MEMBER, 0));
        assert!(!limit(MAX_MEMBER, MAX_MEMBER, 0));
    }
}
