// SPDX-License-Identifier: AGPL-3.0-only
//! 主进程只读取已经提交的文件关联。解析和原文写入都在索引进程中进行。
use super::Failure;
use anyhow::Result;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use store::Reader;

#[derive(Clone)]
pub struct FileRecord {
    pub member: Option<Box<crate::Member>>,
    pub id: i64,
    pub root: i64,
    pub relative: String,
    pub name: String,
    pub ext: String,
    pub path: PathBuf,
    pub external: Option<std::sync::Arc<store::catalog::Root>>,
    pub size: u64,
    pub mtime: u64,
    pub text_id: Option<i64>,
    pub failure: Option<Failure>,
    pub partial: bool,
}

impl FileRecord {
    pub fn rank(&self, hit: search::Hit) -> search::Rank<'_> {
        search::Rank {
            id: self.id,
            name_hit: hit.name_hit,
            score: hit.score,
            size: self.size,
            mtime: self.mtime,
            ext: &self.ext,
        }
    }

    pub fn disk_path(&self) -> &Path {
        self.member
            .as_ref()
            .map_or(self.path.as_path(), |m| &m.outer_path)
    }

    /// 显示大量命中时使用卷快照，打开原文件和渲染页面时另行核对当前卷。
    pub fn offline(&self) -> bool {
        self.external.as_ref().map_or_else(
            || {
                let path = self.disk_path();
                !(path.is_file()
                    || (cfg!(target_os = "macos")
                        && crate::Kind::for_path(path) == Some(crate::Kind::Iwork)
                        && path.is_dir()))
            },
            |root| root.mount.is_none(),
        )
    }
    pub fn available(&self) -> bool {
        self.external
            .as_ref()
            .is_none_or(|root| super::roots::online(root))
    }
}

pub fn files(db: &Reader) -> Result<Vec<FileRecord>> {
    let mut files = Vec::new();
    visit(db, |file| {
        files.push(file);
        Ok(())
    })?;
    Ok(files)
}

pub(crate) fn visit(db: &Reader, mut push: impl FnMut(FileRecord) -> Result<()>) -> Result<()> {
    let roots: BTreeMap<_, _> = db
        .roots()?
        .into_iter()
        .map(|r| (r.id, std::sync::Arc::new(r)))
        .collect();
    let stored = db.archive_files()?;
    let mut members = crate::member::resolve(db, &stored, &roots)?;
    drop(stored);
    db.visit_listing(|file| {
        let root = roots
            .get(&file.meta.root)
            .ok_or_else(|| anyhow::anyhow!("文件夹已移除"))?;
        let path = root.display_path().join(&file.meta.relative);
        let external = (root.kind != store::catalog::VolumeKind::Internal || root.mount.is_none())
            .then(|| root.clone());
        let failure = if matches!(file.status.as_str(), "failed" | "skipped") {
            Some(
                file.reason
                    .as_ref()
                    .and_then(|s| serde_json::from_value(serde_json::Value::String(s.clone())).ok())
                    .unwrap_or(Failure::Io),
            )
        } else {
            None
        };
        push(FileRecord {
            member: members.remove(&file.id),
            id: file.id,
            root: file.meta.root,
            relative: file.meta.relative,
            name: file.name,
            ext: file.ext,
            path,
            external,
            size: file.meta.size as u64,
            mtime: file.meta.mtime as u64,
            text_id: file.text_id,
            failure,
            partial: file.status == "partial",
        })
    })
}

pub fn build_folder(root: &Path, data: &Path) -> Result<Vec<FileRecord>> {
    super::add_root(data, root)?;
    super::index(data)?;
    files(&Reader::open(data)?)
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderScope {
    pub root_id: i64,
    pub prefix: String,
}

/// 命令行和桌面端在同一份文件清单上应用过滤条件。空集合表示不限。
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FileFilter {
    pub root_ids: Vec<i64>,
    pub folders: Vec<FolderScope>,
    pub exts: Vec<String>,
    pub mtime_from: Option<i64>,
    pub mtime_to: Option<i64>,
    pub size_min: Option<u64>,
    pub size_max: Option<u64>,
}

impl FileFilter {
    pub fn select<'a>(&self, files: &'a [FileRecord]) -> Vec<search::FileRef<'a>> {
        self.select_within(files, &[])
    }

    /// 逐层核对，交集为空时保留空结果。单层内的空列表仍表示不限。
    pub fn select_within<'a>(
        &self,
        files: &'a [FileRecord],
        outer: &[&Self],
    ) -> Vec<search::FileRef<'a>> {
        // 频繁切换条件时，避免十万行清单不断扩容并留下大块空闲堆页。
        let mut selected = Vec::with_capacity(files.len());
        selected.extend(
            files
                .iter()
                .filter(|f| self.accepts(f) && outer.iter().all(|layer| layer.accepts(f)))
                .map(|f| search::FileRef {
                    id: f.id,
                    name: &f.name,
                    text_id: f.text_id,
                    mtime: f.mtime,
                }),
        );
        selected
    }

    pub fn accepts(&self, f: &FileRecord) -> bool {
        self.matches(f.root, &f.ext, f.mtime, f.size, |prefix| {
            f.relative
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('/'))
        })
    }

    pub(crate) fn matches(
        &self,
        root: i64,
        ext: &str,
        mtime: u64,
        size: u64,
        in_folder: impl Fn(&str) -> bool,
    ) -> bool {
        (self.root_ids.is_empty() || self.root_ids.contains(&root))
            && (self.folders.is_empty()
                || self.folders.iter().any(|scope| {
                    scope.root_id == root && (scope.prefix.is_empty() || in_folder(&scope.prefix))
                }))
            && (self.exts.is_empty() || self.exts.iter().any(|e| ext.eq_ignore_ascii_case(e)))
            && self.mtime_from.is_none_or(|min| mtime as i64 >= min)
            && self.mtime_to.is_none_or(|max| (mtime as i64) <= max)
            && self.size_min.is_none_or(|min| size >= min)
            && self.size_max.is_none_or(|max| size <= max)
    }
}

pub fn find_file(files: &[FileRecord], id: i64) -> Option<&FileRecord> {
    // Reader::files 以文件编号升序读取。删除、改名后编号可以不连续。
    files
        .binary_search_by_key(&id, |f| f.id)
        .ok()
        .map(|slot| &files[slot])
}

pub fn search_files<'a>(
    engine: &search::Engine,
    query: &search::Query,
    files: &'a [FileRecord],
    filter: &FileFilter,
    order: search::SortOrder,
) -> Result<Vec<(&'a FileRecord, search::Hit)>> {
    let selected = filter.select(files);
    let hits = engine.matching_files(query, &selected)?;
    sort_hits(files, &hits, order)
}

/// 同一快照切换排序方式时，仅重排已核对的文件。
pub fn sort_hits<'a>(
    files: &'a [FileRecord],
    hits: &[search::Hit],
    order: search::SortOrder,
) -> Result<Vec<(&'a FileRecord, search::Hit)>> {
    let mut rows = hits
        .iter()
        .map(|hit| {
            let file = find_file(files, hit.id).ok_or_else(|| anyhow::anyhow!("文件记录已失效"))?;
            Ok((file, *hit))
        })
        .collect::<Result<Vec<_>>>()?;
    let rank = |(file, hit): &(&'a FileRecord, search::Hit)| file.rank(*hit);
    rows.sort_unstable_by(|a, b| order.compare(rank(a), rank(b)));
    Ok(rows)
}
