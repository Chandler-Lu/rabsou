// SPDX-License-Identifier: AGPL-3.0-only
//! 一次会话持有一个只读索引。新索引可用之后再替换旧会话。
use indexer::{Failure, FileRecord};
use search::{Engine, Flags};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub generation: u64,
    pub folder: String,
    pub indexed: usize,
    pub failed: Vec<(usize, Failure)>,
    pub partial: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchRequest {
    pub query_id: u64,
    pub text: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub word: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub file_id: usize,
    pub name: String,
    pub dir: String,
    pub ext: &'static str,
    pub size: u64,
    pub mtime: u64,
    pub count: usize,
    pub name_hit: bool,
    pub offline: bool,
    pub score: f64,
}

pub struct Session {
    pub status: Status,
    engine: Engine,
    files: Vec<FileRecord>,
    by_text: HashMap<i64, Vec<usize>>,
    _directory: TempDir,
}

impl Session {
    pub fn build(root: &Path, data: &Path, generation: u64) -> Result<Self, &'static str> {
        let directory = tempfile::Builder::new()
            .prefix("m0-")
            .tempdir_in(data)
            .map_err(|_| "无法建立临时目录，请检查存储空间和权限")?;
        let files = indexer::build_folder(root, directory.path())
            .map_err(|_| "无法完成索引，请检查文件夹权限和可用空间")?;
        let engine =
            Engine::open(directory.path()).map_err(|_| "无法读取索引，请重新选择文件夹")?;
        let mut by_text = HashMap::<i64, Vec<usize>>::new();
        let mut failed = Vec::new();
        for (i, file) in files.iter().enumerate() {
            match (file.text_id, file.failure) {
                (Some(id), None) => by_text.entry(id).or_default().push(i),
                (None, Some(reason)) => failed.push((i + 1, reason)),
                _ => return Err("索引记录不完整，请重试"),
            }
        }
        let status = Status {
            generation,
            folder: root
                .file_name()
                .unwrap_or(root.as_os_str())
                .to_string_lossy()
                .into_owned(),
            indexed: files.len() - failed.len(),
            partial: files.iter().filter(|f| f.partial).count(),
            failed,
        };
        Ok(Self {
            status,
            files,
            by_text,
            engine,
            _directory: directory,
        })
    }

    pub fn file(&self, id: usize) -> Option<PathBuf> {
        let record = self.files.get(id.checked_sub(1)?)?;
        record.text_id?;
        let path = &record.path;
        if path.symlink_metadata().ok()?.is_file() && path.extension()?.eq_ignore_ascii_case("pdf")
        {
            Some(path.clone())
        } else {
            None
        }
    }

    pub fn search(&self, request: &SearchRequest) -> Result<Vec<Hit>, &'static str> {
        let flags = Flags {
            regex: request.regex,
            case: request.case_sensitive,
            word: request.word,
        };
        let query = search::parse(&request.text, flags).map_err(|_| {
            if flags.regex {
                "正则表达式有误，请检查括号和转义符"
            } else {
                "请至少输入一个不带排除符的关键词"
            }
        })?;
        let matches = self
            .engine
            .search(&query)
            .map_err(|_| "读取原文失败，请重新建立索引")?;
        let mut hits = Vec::new();
        for found in matches {
            for &i in self.by_text.get(&found.id).ok_or("文件记录已失效")? {
                let file = &self.files[i];
                let path = &file.path;
                hits.push(Hit {
                    file_id: i + 1,
                    name: path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    dir: path
                        .parent()
                        .unwrap_or_else(|| Path::new(""))
                        .to_string_lossy()
                        .into_owned(),
                    ext: "pdf",
                    size: file.size,
                    mtime: file.mtime,
                    count: found.count,
                    name_hit: false,
                    offline: !path.is_file(),
                    score: found.score,
                });
            }
        }
        hits.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then(b.mtime.cmp(&a.mtime))
                .then(a.file_id.cmp(&b.file_id))
        });
        Ok(hits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Session {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::build(dir.path(), [search::Input::plain("兔搜 兔搜")]).unwrap();
        let mut files = vec![];
        for i in 0..2 {
            let path = dir.path().join(format!("{i}.pdf"));
            if i == 0 {
                std::fs::write(&path, b"").unwrap();
            }
            files.push(FileRecord {
                path,
                size: 0,
                mtime: i,
                text_id: Some(1),
                failure: None,
                partial: false,
            });
        }
        Session {
            status: Status {
                generation: 1,
                folder: String::new(),
                indexed: 2,
                failed: vec![],
                partial: 0,
            },
            engine,
            files,
            by_text: HashMap::from([(1, vec![0, 1])]),
            _directory: dir,
        }
    }

    #[test]
    fn copies_have_independent_paths_and_offline_state() {
        let session = fixture();
        let mut req = SearchRequest {
            query_id: 1,
            text: "兔搜".into(),
            regex: false,
            case_sensitive: false,
            word: false,
        };
        let hits = session.search(&req).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(
            (hits[0].file_id, hits[0].count, hits[0].offline),
            (2, 2, true)
        );
        assert_eq!(
            (hits[1].file_id, hits[1].count, hits[1].offline),
            (1, 2, false)
        );
        assert!(session.file(0).is_none());
        assert!(session.file(1).is_some());
        assert!(session.file(2).is_none());
        assert!(session.file(3).is_none());
        req.regex = true;
        req.text = "[".into();
        assert!(session.search(&req).is_err());
    }
}
