// SPDX-License-Identifier: AGPL-3.0-only
//! 主进程只读取已经提交的文件关联。解析和原文写入都在索引进程中进行。
use super::Failure;
use anyhow::Result;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use store::Reader;

pub struct FileRecord {
    pub path: PathBuf,
    pub size: u64,
    pub mtime: u64,
    pub text_id: Option<i64>,
    pub failure: Option<Failure>,
    pub partial: bool,
}

pub fn files(db: &Reader) -> Result<Vec<FileRecord>> {
    let roots: BTreeMap<_, _> = db.roots()?.into_iter().map(|r| (r.id, r.path())).collect();
    db.files()?
        .into_iter()
        .map(|file| {
            let base = roots.get(&file.meta.root).and_then(Option::as_ref);
            let path = base.map_or_else(PathBuf::new, |root| root.join(&file.meta.relative));
            let failure = if file.text_id.is_none() {
                Some(
                    file.reason
                        .as_ref()
                        .and_then(|s| {
                            serde_json::from_value(serde_json::Value::String(s.clone())).ok()
                        })
                        .unwrap_or(Failure::Io),
                )
            } else {
                None
            };
            Ok(FileRecord {
                path,
                size: file.meta.size as u64,
                mtime: file.meta.mtime as u64,
                text_id: file.text_id,
                failure,
                partial: file.status == "partial",
            })
        })
        .collect()
}

pub fn build_folder(root: &Path, data: &Path) -> Result<Vec<FileRecord>> {
    super::add_root(data, root)?;
    super::index(data)?;
    files(&Reader::open(data)?)
}
