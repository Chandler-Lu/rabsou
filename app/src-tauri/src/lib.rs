// SPDX-License-Identifier: AGPL-3.0-only
//! 搜索会话持有文件清单、原文和索引的同一版本，后台完成更新后整体替换。
use indexer::{Failure, FileRecord};
use search::{Engine, Flags, SortOrder};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub generation: u64,
    pub folder: String,
    pub roots: Vec<Folder>,
    pub offline: usize,
    pub indexed: usize,
    pub failed: Vec<(i64, Failure)>,
    pub partial: usize,
}

#[derive(Clone, Serialize)]
pub struct Folder {
    pub id: i64,
    pub label: String,
    pub excludes: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchRequest {
    pub query_id: u64,
    pub text: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub word: bool,
    #[serde(default)]
    pub name_only: bool,
    #[serde(flatten)]
    pub filter: indexer::FileFilter,
    #[serde(flatten)]
    pub order: SortOrder,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub file_id: i64,
    pub name: String,
    pub dir: String,
    pub ext: String,
    pub size: u64,
    pub mtime: u64,
    pub count: usize,
    pub name_hit: bool,
    pub offline: bool,
    pub score: f64,
}

struct RankedQuery {
    query_id: u64,
    hits: Arc<[search::Hit]>,
}

pub struct Session {
    ranking: Mutex<Option<RankedQuery>>,
    pub status: Status,
    engine: Engine,
    files: Vec<FileRecord>,
    #[cfg(test)]
    _directory: Option<tempfile::TempDir>,
}

impl Session {
    pub fn build(root: &Path, data: &Path, generation: u64) -> Result<Self, &'static str> {
        indexer::add_root(data, root).map_err(|_| "无法注册文件夹")?;
        let report = indexer::index(data).map_err(|_| "索引未完成")?;
        Self::open(data, generation, report.offline)
    }

    pub fn open(data: &Path, generation: u64, offline: usize) -> Result<Self, &'static str> {
        let db = store::Reader::open(data).map_err(|_| "无法读取原文库")?;
        let roots: Vec<Folder> = db
            .roots()
            .map_err(|_| "无法读取文件夹")?
            .into_iter()
            .map(|root| {
                let label = root
                    .relative
                    .rsplit('/')
                    .next()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("本机")
                    .to_string();
                Folder {
                    id: root.id,
                    label,
                    excludes: root.excludes,
                }
            })
            .collect();
        let files = indexer::files(&db).map_err(|_| "无法读取文件清单")?;
        let engine = Engine::from_snapshot(data, db).map_err(|_| "索引版本不一致")?;
        let mut failed = Vec::new();
        for file in &files {
            match (file.text_id, file.failure) {
                (Some(_), None) => {}
                (None, Some(reason)) => failed.push((file.id, reason)),
                _ => return Err("索引记录不完整，请重试"),
            }
        }
        let status = Status {
            generation,
            folder: if roots.len() == 1 {
                roots[0].label.clone()
            } else {
                format!("{} 个文件夹", roots.len())
            },
            roots,
            offline,
            indexed: files.len() - failed.len(),
            partial: files.iter().filter(|f| f.partial).count(),
            failed,
        };
        Ok(Self {
            ranking: Mutex::default(),
            status,
            files,
            engine,
            #[cfg(test)]
            _directory: None,
        })
    }

    pub fn file(&self, id: i64) -> Option<PathBuf> {
        let record = indexer::find_file(&self.files, id)?;
        let path = &record.path;
        if path.symlink_metadata().ok()?.is_file() && indexer::Kind::for_path(path).is_some() {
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
            name_only: request.name_only,
        };
        let query = search::parse(&request.text, flags).map_err(|reason| {
            if flags.regex && reason.contains("匹配空内容") {
                "表达式可以匹配空内容，请写得更具体"
            } else if flags.regex {
                "正则表达式有误，请检查括号和转义符"
            } else {
                "请至少输入一个不带排除符的关键词"
            }
        })?;
        let matches = indexer::search_files(
            &self.engine,
            &query,
            &self.files,
            &request.filter,
            request.order,
        )
        .map_err(|_| "读取原文失败，请重新建立索引")?;
        // 仅保存当前快照下最近一次查询的数字结果。较慢的旧查询不得覆盖新查询。
        let ranked = RankedQuery {
            query_id: request.query_id,
            hits: matches.iter().map(|(_, hit)| *hit).collect(),
        };
        {
            let mut latest = self.ranking.lock().map_err(|_| "无法保存排序结果")?;
            if latest
                .as_ref()
                .is_none_or(|prev| prev.query_id <= ranked.query_id)
            {
                *latest = Some(ranked);
            }
        }
        let mut hits = Vec::with_capacity(matches.len());
        for (file, found) in matches {
            hits.push(Hit {
                file_id: file.id,
                name: file.name.clone(),
                dir: file
                    .path
                    .parent()
                    .unwrap_or_else(|| Path::new(""))
                    .to_string_lossy()
                    .into_owned(),
                ext: file.ext.clone(),
                size: file.size,
                mtime: file.mtime,
                count: found.count,
                name_hit: found.name_hit,
                offline: !file.path.is_file(),
                score: found.score,
            });
        }
        Ok(hits)
    }

    pub fn reorder(&self, query_id: u64, order: SortOrder) -> Result<Vec<i64>, &'static str> {
        let hits = self
            .ranking
            .lock()
            .map_err(|_| "无法读取排序结果")?
            .as_ref()
            .filter(|q| q.query_id == query_id)
            .map(|q| Arc::clone(&q.hits))
            .ok_or("查询已更新，请重新搜索")?;
        let rows = indexer::sort_hits(&self.files, &hits, order).map_err(|_| "文件清单已更新")?;
        Ok(rows.into_iter().map(|(_, hit)| hit.id).collect())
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
                id: i as i64 + 1,
                root: 1,
                relative: format!("{i}.pdf"),
                name: format!("{i}.pdf"),
                ext: "pdf".into(),
                path,
                size: 0,
                mtime: i,
                text_id: Some(1),
                failure: None,
                partial: false,
            });
        }
        Session {
            ranking: Mutex::default(),
            status: Status {
                generation: 1,
                folder: String::new(),
                roots: vec![],
                offline: 0,
                indexed: 2,
                failed: vec![],
                partial: 0,
            },
            engine,
            files,
            _directory: Some(dir),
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
            name_only: false,
            filter: Default::default(),
            order: Default::default(),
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

    #[test]
    fn file_names_search_independently_when_text_is_shared_or_missing() {
        let mut session = fixture();
        session.files[1].id = 9;
        session.files[1].text_id = None;
        session.files[1].failure = Some(Failure::Corrupt);
        let mut req = SearchRequest {
            query_id: 1,
            text: "0.pdf 兔搜".into(),
            regex: false,
            case_sensitive: false,
            word: false,
            name_only: false,
            filter: Default::default(),
            order: Default::default(),
        };
        let rows = session.search(&req).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].file_id, rows[0].count, rows[0].name_hit),
            (1, 2, true)
        );
        req.name_only = true;
        assert!(session.search(&req).unwrap().is_empty());
        req.text = "*.pdf".into();
        req.filter.mtime_from = Some(1);
        let rows = session.search(&req).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].file_id, rows[0].count, rows[0].name_hit),
            (9, 0, true)
        );
        assert!(rows[0].offline);
        req.filter.size_min = Some(1);
        assert!(session.search(&req).unwrap().is_empty());
    }

    #[test]
    fn request_uses_flat_order_fields_and_reorders_only_the_latest_query() {
        let mut session = fixture();
        session.files[0].size = 20;
        session.files[1].size = 10;
        let mut req: SearchRequest = serde_json::from_value(serde_json::json!({
            "queryId": 8, "text":"兔搜", "word":false, "regex":false, "caseSensitive":false,
            "sort":"size", "desc":false, "exts":["pdf"], "sizeMin":10
        }))
        .unwrap();
        assert_eq!(req.order.sort, search::SortKey::Size);
        assert!(!req.order.desc);
        assert_eq!(req.filter.size_min, Some(10));
        let hits = session.search(&req).unwrap();
        assert_eq!(hits.iter().map(|h| h.file_id).collect::<Vec<_>>(), [2, 1]);
        req.query_id = 7;
        req.text = "没有结果".into();
        session.search(&req).unwrap();
        assert!(session.reorder(7, req.order).is_err());
        req.order.desc = true;
        assert_eq!(session.reorder(8, req.order).unwrap(), [1, 2]);
        req.order.sort = search::SortKey::Default;
        assert_eq!(session.reorder(8, req.order).unwrap(), [2, 1]);
        req.order.sort = search::SortKey::Score;
        assert_eq!(session.reorder(8, req.order).unwrap(), [1, 2]);
    }
}
