// SPDX-License-Identifier: AGPL-3.0-only
//! ZIP 目录与成员读取仅在解析进程内运行，成员名从不传给文件系统。
use crate::{Failure, Source, source::Input};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, io::Read};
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

pub struct Archive(ZipArchive<Box<dyn Input>>);

impl Archive {
    pub fn open(source: Source<'_>) -> Result<Self, Failure> {
        ZipArchive::new(source.reader()?)
            .map(Self)
            .map_err(|_| Failure::Corrupt)
    }

    fn entry(&mut self, index: usize) -> Result<Option<Entry>, Failure> {
        let item = self.0.by_index_raw(index).map_err(|_| Failure::Corrupt)?;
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
        }))
    }

    pub fn list(&mut self) -> Result<Listing, Failure> {
        let mut entries = Vec::new();
        let mut names = HashSet::new();
        let mut total = 0u64;
        let mut partial = self.0.len() > MAX_MEMBERS;
        for index in 0..self.0.len().min(MAX_MEMBERS) {
            let Some(mut e) = self.entry(index)? else {
                continue;
            };
            if !names.insert(e.name.clone()) {
                partial = true;
                continue;
            }
            total = total.saturating_add(e.size);
            if total > MAX_TOTAL {
                e.failure = Some(Failure::Limit);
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

    pub fn bytes(&mut self, expected: &Entry) -> Result<Vec<u8>, Failure> {
        if let Some(failure) = expected.failure {
            return Err(failure);
        }
        if expected.index >= MAX_MEMBERS || self.entry(expected.index)?.as_ref() != Some(expected) {
            return Err(Failure::Corrupt);
        }
        let item = self.0.by_index(expected.index).map_err(|err| match err {
            zip::result::ZipError::UnsupportedArchive(_) => Failure::Unsupported,
            _ => Failure::Corrupt,
        })?;
        let mut data = Vec::new();
        item.take(expected.size.min(MAX_MEMBER) + 1)
            .read_to_end(&mut data)
            .map_err(|_| Failure::Corrupt)?;
        if data.len() as u64 > expected.size {
            return Err(Failure::Limit);
        }
        if (data.len() as u64) < expected.size {
            return Err(Failure::Corrupt);
        }
        Ok(data)
    }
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
