// SPDX-License-Identifier: AGPL-3.0-only
//! 只保存查询需要的列。目录、扩展名共用，磁盘路径在打开或显示文件时拼出。
use crate::{Failure, FileFilter, FileRecord};
use anyhow::{Result, ensure};
use search::{FileRef, Hit, Rank, SortOrder};
use std::{collections::HashMap, path::PathBuf, sync::Arc};

struct Directory {
    root: i64,
    relative: String,
    path: PathBuf,
    external: Option<Arc<store::catalog::Root>>,
}

#[derive(Default)]
pub struct FileTable {
    ids: Vec<i64>,
    texts: Vec<i64>,
    sizes: Vec<u64>,
    times: Vec<u64>,
    flags: Vec<(Option<Failure>, bool)>,
    directories: Vec<Directory>,
    folders: Vec<u32>,
    extensions: Vec<String>,
    types: Vec<u32>,
    names: String,
    ends: Vec<usize>,
    // 压缩包成员和显示名与路径不一致的文件保留完整信息。
    special: HashMap<usize, FileRecord>,
}

#[derive(Default)]
struct Builder {
    table: FileTable,
    directories: HashMap<i64, HashMap<String, u32>>,
    extensions: HashMap<String, u32>,
}

impl Builder {
    fn push(&mut self, f: FileRecord) -> Result<()> {
        let t = &mut self.table;
        ensure!(t.ids.last().is_none_or(|&id| id < f.id), "文件编号顺序错误");
        let (parent, leaf) = f.relative.rsplit_once('/').unwrap_or(("", &f.relative));
        let dirs = self.directories.entry(f.root).or_default();
        let dir = if let Some(&id) = dirs.get(parent) {
            id
        } else {
            let id = u32::try_from(t.directories.len())?;
            dirs.insert(parent.to_owned(), id);
            t.directories.push(Directory {
                root: f.root,
                relative: parent.to_owned(),
                path: f
                    .path
                    .parent()
                    .unwrap_or_else(|| std::path::Path::new(""))
                    .to_owned(),
                external: f.external.clone(),
            });
            id
        };
        let ext = if let Some(&id) = self.extensions.get(&f.ext) {
            id
        } else {
            let id = u32::try_from(t.extensions.len())?;
            self.extensions.insert(f.ext.clone(), id);
            t.extensions.push(f.ext.clone());
            id
        };
        t.folders.push(dir);
        t.types.push(ext);
        t.ids.push(f.id);
        t.texts.push(f.text_id.unwrap_or(0));
        t.sizes.push(f.size);
        t.times.push(f.mtime);
        t.flags.push((f.failure, f.partial));
        t.names.push_str(&f.name);
        t.ends.push(t.names.len());
        if f.member.is_some()
            || leaf != f.name
            || f.text_id == Some(0)
            || f.path
                .file_name()
                .is_none_or(|name| name != f.name.as_str())
            || f.path.parent() != Some(t.directories[dir as usize].path.as_path())
        {
            t.special.insert(t.ids.len() - 1, f);
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub struct FileRow<'a> {
    pub id: i64,
    pub text_id: Option<i64>,
    pub size: u64,
    pub mtime: u64,
    pub root: i64,
    pub name: &'a str,
    pub ext: &'a str,
    pub failure: Option<Failure>,
    pub partial: bool,
    dir: &'a Directory,
    special: Option<&'a FileRecord>,
}

impl<'a> FileRow<'a> {
    pub fn rank(self, hit: Hit) -> Rank<'a> {
        Rank {
            id: self.id,
            name_hit: hit.name_hit,
            score: hit.score,
            size: self.size,
            mtime: self.mtime,
            ext: self.ext,
        }
    }

    pub fn record(self) -> FileRecord {
        if let Some(file) = self.special {
            return file.clone();
        }
        let relative = if self.dir.relative.is_empty() {
            self.name.to_owned()
        } else {
            format!("{}/{}", self.dir.relative, self.name)
        };
        FileRecord {
            id: self.id,
            root: self.root,
            text_id: self.text_id,
            relative,
            name: self.name.to_owned(),
            ext: self.ext.to_owned(),
            size: self.size,
            mtime: self.mtime,
            failure: self.failure,
            partial: self.partial,
            member: None,
            path: self.dir.path.join(self.name),
            external: self.dir.external.clone(),
        }
    }

    pub fn accepts(self, filter: &FileFilter) -> bool {
        filter.matches(self.root, self.ext, self.mtime, self.size, |prefix| {
            if let Some(f) = self.special {
                return f
                    .relative
                    .strip_prefix(prefix)
                    .is_some_and(|s| s.starts_with('/'));
            }
            self.dir.relative == prefix
                || self
                    .dir
                    .relative
                    .strip_prefix(prefix)
                    .is_some_and(|s| s.starts_with('/'))
        })
    }
}

impl FileTable {
    pub fn load(db: &store::Reader, mut keep: impl FnMut(&FileRecord) -> bool) -> Result<Self> {
        let mut builder = Builder::default();
        crate::folder::visit(db, |f| {
            if keep(&f) {
                builder.push(f)?;
            }
            Ok(())
        })?;
        Ok(builder.table)
    }

    pub fn from_files(files: Vec<FileRecord>) -> Result<Self> {
        let mut builder = Builder::default();
        for file in files {
            builder.push(file)?;
        }
        Ok(builder.table)
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    fn at(&self, i: usize) -> FileRow<'_> {
        let dir = &self.directories[self.folders[i] as usize];
        let start = if i == 0 { 0 } else { self.ends[i - 1] };
        let special = self.special.get(&i);
        FileRow {
            id: self.ids[i],
            root: dir.root,
            size: self.sizes[i],
            mtime: self.times[i],
            ext: &self.extensions[self.types[i] as usize],
            name: &self.names[start..self.ends[i]],
            text_id: if self.texts[i] == 0 {
                special.and_then(|f| f.text_id)
            } else {
                Some(self.texts[i])
            },
            failure: self.flags[i].0,
            partial: self.flags[i].1,
            dir,
            special,
        }
    }

    pub fn row(&self, id: i64) -> Option<FileRow<'_>> {
        let direct = id
            .checked_sub(*self.ids.first()?)
            .and_then(|n| usize::try_from(n).ok());
        let slot = direct
            .filter(|&i| self.ids.get(i) == Some(&id))
            .or_else(|| self.ids.binary_search(&id).ok())?;
        Some(self.at(slot))
    }

    pub fn get(&self, id: i64) -> Option<FileRecord> {
        self.row(id).map(FileRow::record)
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = FileRow<'_>> {
        (0..self.len()).map(|i| self.at(i))
    }

    pub fn select(&self, filter: &FileFilter, outer: &[&FileFilter]) -> Vec<FileRef<'_>> {
        let mut selected = Vec::with_capacity(self.len());
        selected.extend(
            self.iter()
                .filter(|f| f.accepts(filter) && outer.iter().all(|layer| f.accepts(layer)))
                .map(|f| FileRef {
                    id: f.id,
                    name: f.name,
                    text_id: f.text_id,
                    mtime: f.mtime,
                }),
        );
        selected
    }

    pub fn sorted(&self, hits: &[Hit], order: SortOrder) -> Result<Vec<Hit>> {
        let mut rows = hits
            .iter()
            .map(|&hit| {
                let row = self
                    .row(hit.id)
                    .ok_or_else(|| anyhow::anyhow!("文件记录已失效"))?;
                Ok((row.rank(hit), hit))
            })
            .collect::<Result<Vec<_>>>()?;
        rows.sort_unstable_by(|a, b| order.compare(a.0, b.0));
        Ok(rows.into_iter().map(|(_, h)| h).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FolderScope;

    #[test]
    fn sparse_rows_restore_paths_and_match_nested_filters() -> Result<()> {
        let files = [
            "目录/项目/甲.md",
            "目录/项目2/乙.md",
            "目录/项目/子/丙.md",
            "无扩展名",
            "目录/项目/原名",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, relative)| {
            let name = if i == 4 {
                "显示名"
            } else {
                relative.rsplit('/').next().unwrap()
            };
            FileRecord {
                member: None,
                id: 100 + i as i64 * 10,
                root: 2,
                relative: relative.into(),
                name: name.into(),
                ext: if i < 3 { "md".into() } else { String::new() },
                path: PathBuf::from("样本").join(relative),
                external: None,
                size: 10 + i as u64,
                mtime: 800,
                text_id: (i < 4).then_some(i as i64),
                failure: (i == 4).then_some(Failure::Io),
                partial: i == 3,
            }
        })
        .collect::<Vec<_>>();
        let table = FileTable::from_files(files.clone())?;
        for f in &files {
            let got = table.get(f.id).unwrap();
            assert_eq!(
                (&got.path, &got.name, &got.relative),
                (&f.path, &f.name, &f.relative)
            );
            assert_eq!(
                (got.failure, got.text_id, got.partial),
                (f.failure, f.text_id, f.partial)
            );
        }
        for id in [0, 99, 101, i64::MAX, i64::MIN] {
            assert!(table.get(id).is_none());
        }
        let scope = FileFilter {
            folders: vec![FolderScope {
                root_id: 2,
                prefix: "目录/项目".into(),
            }],
            ..Default::default()
        };
        let md = FileFilter {
            exts: vec!["MD".into()],
            size_min: Some(11),
            ..Default::default()
        };
        let ids = |rows: Vec<FileRef<'_>>| rows.into_iter().map(|f| f.id).collect::<Vec<_>>();
        assert_eq!(ids(table.select(&scope, &[])), [100, 120, 140]);
        assert_eq!(
            ids(table.select(&scope, &[&md])),
            ids(scope.select_within(&files, &[&md]))
        );
        assert_eq!(ids(table.select(&scope, &[&md])), [120]);
        Ok(())
    }
}
