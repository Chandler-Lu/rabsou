// SPDX-License-Identifier: AGPL-3.0-only
//! 搜索会话持有文件清单、原文和索引的同一版本，后台完成更新后整体替换。
use indexer::{Failure, FileRecord};
use search::{Engine, SortOrder};
mod members;
pub use members::cleanup_copies;
mod temporary;
pub use temporary::{ParseProgress, Temporary};
mod diagnose;
pub use diagnose::Diagnosis;
mod duplicates;
pub use duplicates::{DuplicateGroup, DuplicateScope};
mod documents;
pub use documents::Document;
mod export;
mod retrieval;
mod stream;
pub use retrieval::{Retrieval, RetrievalQuery};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use stream::Active;
pub use stream::{PageMark, SearchEvent, Snippet};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub generation: u64,
    pub projects: Vec<store::projects::Project>,
    pub project_id: Option<i64>,
    pub indexing: bool,
    pub roots: Vec<Folder>,
    pub offline: usize,
    pub indexed: usize,
    pub failed: Vec<(i64, Failure)>,
    pub partial: usize,
}

#[derive(Clone, Serialize)]
pub struct Folder {
    pub sample: bool,
    pub archives: bool,
    pub embedded: bool,
    pub images: usize,
    pub scans: usize,
    pub id: i64,
    pub label: String,
    pub path: String,
    pub offline: bool,
    pub unreadable: usize,
    pub shared: bool,
    pub kind: store::catalog::VolumeKind,
    pub excludes: Vec<String>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchSpec {
    pub text: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub word: bool,
    #[serde(default)]
    pub name_only: bool,
    #[serde(default)]
    pub approximate: bool,
    #[serde(default)]
    pub synonyms: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_similar: bool,
    pub filter: indexer::FileFilter,
    #[serde(default)]
    pub within: Vec<SearchSpec>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchRequest {
    pub query_id: u64,
    #[serde(default)]
    pub adhoc: Option<u64>,
    #[serde(flatten)]
    pub spec: SearchSpec,
    #[serde(flatten)]
    pub order: SortOrder,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Container {
    pub file_id: i64,
    pub name: String,
    pub dir: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub container: Option<Container>,
    pub member_dir: String,
    pub approx: bool,
    pub pinyin: bool,
    pub file_id: i64,
    pub name: String,
    pub dir: String,
    pub ext: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_ext: Option<String>,
    pub size: u64,
    pub mtime: u64,
    pub count: usize,
    pub name_hit: bool,
    pub recognizing: bool,
    pub offline: bool,
    pub score: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogItem {
    pub id: i64,
    pub name: String,
    pub relative: String,
    pub root: i64,
    pub failure: Option<Failure>,
    pub limit: Option<String>,
    pub partial: bool,
    pub offline: bool,
}

pub struct Session {
    recognizing: std::collections::HashSet<i64>,
    pub formats: indexer::Formats,
    active: Mutex<Option<Arc<Active>>>,
    pages: stream::Pages,
    pub status: Status,
    vectors: Mutex<store::vectors::Cache>,
    engine: Engine,
    files: indexer::FileTable,
    #[cfg(test)]
    _directory: Option<tempfile::TempDir>,
}

impl Session {
    pub fn temporary_id(&self) -> Option<u64> {
        self.engine.temporary().then_some(self.status.generation)
    }
    pub fn build(root: &Path, data: &Path, generation: u64) -> Result<Self, &'static str> {
        indexer::add_root(data, root).map_err(|_| "无法注册文件夹")?;
        let report = indexer::index(data).map_err(|_| "索引未完成")?;
        Self::open(data, generation, report.offline)
    }

    pub fn open(data: &Path, generation: u64, offline: usize) -> Result<Self, &'static str> {
        let db = store::Reader::open(data).map_err(|_| "无法读取原文库")?;
        let projects = db.projects().map_err(|_| "无法读取项目")?;
        let current = projects.current();
        let mut roots = Vec::new();
        let formats = indexer::Formats::load(data).map_err(|_| "无法读取格式设置")?;
        let deferred = db
            .deferred_by(|ext| formats.alias(ext).unwrap_or(ext) == "pdf")
            .map_err(|_| "无法读取待识别文件")?;
        let mut locations = std::collections::BTreeMap::new();
        for root in db.roots().map_err(|_| "无法读取文件夹")? {
            if !current.is_some_and(|p| p.roots.contains(&root.id)) {
                continue;
            }
            let path = root.display_path();
            locations.insert(path.clone(), root.id);
            let label = root
                .relative
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(&root.label)
                .to_owned();
            let (images, scans) = deferred.get(&root.id).copied().unwrap_or_default();
            roots.push(Folder {
                sample: indexer::guide::managed(data, &path),
                archives: root.archives,
                embedded: root.embedded,
                images,
                scans,
                id: root.id,
                label,
                path: path.to_string_lossy().into_owned(),
                kind: root.kind,
                shared: projects
                    .items
                    .iter()
                    .any(|p| Some(p.id) != projects.active && p.roots.contains(&root.id)),
                offline: root.mount.is_none(),
                unreadable: 0,
                excludes: root.excludes,
            });
        }
        // 一份快照只暴露当前项目。父子目录同在时，以更具体的根目录及其排除规则为准。
        let nested: std::collections::BTreeSet<_> = locations
            .keys()
            .flat_map(|path| path.ancestors().skip(1))
            .filter_map(|parent| locations.get(parent).copied())
            .collect();
        let files = indexer::FileTable::load(&db, |file| {
            current.is_some_and(|p| p.roots.contains(&file.root))
                && (!nested.contains(&file.root)
                    || file.path.ancestors().find_map(|p| locations.get(p)) == Some(&file.root))
        })
        .map_err(|_| "无法读取文件清单")?;
        let pending_names = db.pending_names().map_err(|_| "无法读取待解析文件")?;
        let recognizing = db.recognizing().map_err(|_| "无法读取图片识别进度")?;
        let engine = Engine::from_snapshot(data, db).map_err(|_| "索引版本不一致")?;
        let mut failed = Vec::new();
        for file in files.iter() {
            match (file.text_id, file.failure) {
                (Some(_), None) => {}
                (None, None) if pending_names.contains(&file.id) => {}
                (None, None)
                    if file.record().member.is_some()
                        || formats.for_path(&file.record().path)
                            == Some(indexer::Kind::Archive) => {}
                (None, Some(reason)) => failed.push((file.id, reason)),
                _ => return Err("索引记录不完整，请重试"),
            }
        }
        let status = Status {
            generation,
            projects: projects.items,
            project_id: projects.active,
            indexing: false,
            offline: offline.max(roots.iter().filter(|r| r.offline).count()),
            roots,
            indexed: files.len() - failed.len(),
            partial: files.iter().filter(|f| f.partial).count(),
            failed,
        };
        Ok(Self {
            recognizing,
            formats,
            active: Mutex::default(),
            pages: Default::default(),
            vectors: Default::default(),
            status,
            files,
            engine,
            #[cfg(test)]
            _directory: None,
        })
    }

    pub fn apply_scan(&mut self, scan: &indexer::ScanStatus) {
        self.status.indexing = self
            .status
            .roots
            .iter()
            .any(|r| !scan.scanned.contains(&r.id));
        for root in &mut self.status.roots {
            root.offline |= scan.offline.contains(&root.id);
            root.unreadable = scan.unreadable.get(&root.id).copied().unwrap_or_default();
        }
        self.status.offline = self.status.roots.iter().filter(|r| r.offline).count();
    }

    fn limit_detail(&self, file: &FileRecord) -> Option<String> {
        if file.failure != Some(Failure::Limit) {
            return None;
        }
        if let Some(reason) = file.member.as_ref().and_then(|m| m.limit.as_ref()) {
            return Some(reason.clone());
        }
        let key = match self.formats.for_path(&file.path)? {
            indexer::Kind::Archive => "limit_decoder",
            indexer::Kind::Mobi => "limit_book",
            indexer::Kind::Chm => "limit_help",
            _ => "limit_stream",
        };
        Some(key.into())
    }

    pub fn indexed_types(
        &self,
        folders: Vec<indexer::FolderScope>,
        within: &[indexer::FileFilter],
    ) -> std::collections::BTreeMap<i64, std::collections::BTreeSet<String>> {
        let scope = indexer::FileFilter {
            folders,
            ..Default::default()
        };
        let mut types = std::collections::BTreeMap::<_, std::collections::BTreeSet<_>>::new();
        for file in self.files.iter() {
            if file.failure.is_none()
                && file.accepts(&scope)
                && within.iter().all(|layer| file.accepts(layer))
            {
                types.entry(file.root).or_default().insert(file.ext);
            }
        }
        types
            .into_iter()
            .map(|(id, exts)| (id, exts.into_iter().map(str::to_ascii_lowercase).collect()))
            .collect()
    }

    pub fn catalog(&self, failed: bool, start: usize) -> Vec<CatalogItem> {
        self.files
            .iter()
            .filter(|file| file.failure.is_some() == failed)
            .skip(start)
            .take(50)
            .map(indexer::FileRow::record)
            .map(|file| CatalogItem {
                id: file.id,
                name: file.name.clone(),
                relative: file.relative.clone(),
                root: file.root,
                failure: file.failure,
                limit: self.limit_detail(&file),
                partial: file.partial,
                offline: self.offline(&file),
            })
            .collect()
    }

    fn offline(&self, file: &FileRecord) -> bool {
        file.offline()
            || (self.status.offline > 0
                && self
                    .status
                    .roots
                    .iter()
                    .any(|r| r.id == file.root && r.offline))
    }

    pub fn maintenance(
        &self,
        generation: u64,
        rebuild: bool,
    ) -> Result<indexer::Control, &'static str> {
        if generation != self.status.generation {
            return Err("文件清单已更新，请重试");
        }
        let project = self.status.project_id.ok_or("请先选择项目")?;
        if rebuild {
            let roots: Vec<_> = self
                .status
                .roots
                .iter()
                .filter(|r| !r.offline)
                .map(|r| r.id)
                .collect();
            if roots.is_empty() {
                return Err("当前项目没有在线的文件夹");
            }
            return Ok(indexer::Control::Rebuild { project, roots });
        }
        // 从快照取全部分页，保留嵌套目录去重和离线判定。
        let ids: Vec<_> = self
            .files
            .iter()
            .filter(|f| f.failure.is_some() && !self.offline(&f.record()))
            .map(|f| f.id)
            .collect();
        if ids.is_empty() {
            return Err("目前没有可重试的在线文件");
        }
        Ok(indexer::Control::RetryFiles { project, ids })
    }

    pub fn recognizing_text(&self, id: i64) -> Option<i64> {
        self.files
            .row(id)?
            .text_id
            .filter(|t| self.recognizing.contains(t))
    }

    pub fn file(&self, id: i64) -> Option<PathBuf> {
        let record = self.files.get(id)?;
        if self.offline(&record) || !record.available() {
            return None;
        }
        let path = record.disk_path();
        let meta = path.symlink_metadata().ok()?;
        if (meta.is_file() && self.formats.for_path(path).is_some())
            || (cfg!(target_os = "macos")
                && meta.is_dir()
                && self.formats.for_path(path) == Some(indexer::Kind::Iwork))
        {
            Some(path.to_owned())
        } else {
            None
        }
    }

    pub fn reorder(&self, query_id: u64, order: SortOrder) -> Result<Vec<i64>, &'static str> {
        let current = self.current(query_id)?;
        let hits = current.hits.get().ok_or("搜索尚未完成")?;
        let rows = self
            .files
            .sorted(hits, order)
            .map_err(|_| "文件清单已更新")?;
        let approximate = current.approximate.get().ok_or("搜索尚未完成")?;
        let extra = self
            .files
            .sorted(approximate, order)
            .map_err(|_| "文件清单已更新")?;
        *current.order.lock().unwrap() = order;
        Ok(rows.into_iter().chain(extra).map(|hit| hit.id).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change_files(session: &mut Session, edit: impl FnOnce(&mut [FileRecord])) {
        let mut files: Vec<_> = session.files.iter().map(indexer::FileRow::record).collect();
        edit(&mut files);
        session.files = indexer::FileTable::from_files(files).unwrap();
    }

    fn fixture() -> Session {
        fixture_rows(2, true)
    }

    fn fixture_rows(count: u64, shared: bool) -> Session {
        let dir = tempfile::tempdir().unwrap();
        let inputs = (0..if shared { 1 } else { count }).map(|i| {
            if shared {
                search::Input::plain("兔搜 兔搜")
            } else {
                search::Input::plain(&format!("兔搜 {i:04}"))
            }
        });
        let engine = Engine::build(dir.path(), inputs).unwrap();
        let mut files = vec![];
        for i in 0..count {
            let path = dir.path().join(format!("{i}.pdf"));
            if i == 0 {
                std::fs::write(&path, b"").unwrap();
            }
            files.push(FileRecord {
                member: None,
                external: None,
                id: i as i64 + 1,
                root: 1,
                relative: format!("{i}.pdf"),
                name: format!("{i}.pdf"),
                ext: "pdf".into(),
                path,
                size: 0,
                mtime: i,
                text_id: Some(if shared { 1 } else { i as i64 + 1 }),
                failure: None,
                partial: false,
            });
        }
        Session {
            recognizing: Default::default(),
            formats: Default::default(),
            active: Mutex::default(),
            pages: Default::default(),
            vectors: Default::default(),
            status: Status {
                generation: 1,
                projects: vec![],
                project_id: None,
                indexing: false,
                roots: vec![],
                offline: 0,
                indexed: count as usize,
                failed: vec![],
                partial: 0,
            },
            engine,
            files: indexer::FileTable::from_files(files).unwrap(),
            _directory: Some(dir),
        }
    }

    #[test]
    fn layered_request_preserves_scopes_filters_and_limits() {
        let session = fixture();
        let mut req: SearchRequest = serde_json::from_value(serde_json::json!({
            "queryId":1, "text":"兔.", "regex":true, "caseSensitive":false, "word":false,
            "filter":{"exts":["PDF"],"sizeMax":0},
            "within":[{"text":"0.pdf -兔搜","word":false,"caseSensitive":false,"regex":false,
                "nameOnly":true,"filter":{"rootIds":[1],"mtimeTo":0}}]
        }))
        .unwrap();
        let rows = session.search(&req).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].file_id, rows[0].count, rows[0].name_hit),
            (1, 2, true)
        );
        req.spec.filter.root_ids = vec![2];
        assert!(session.search(&req).unwrap().is_empty());
        req.spec.filter.root_ids.clear();
        req.spec.filter.mtime_from = Some(1);
        assert!(session.search(&req).unwrap().is_empty());
        let layer = req.spec.within[0].clone();
        req.spec.within = vec![layer.clone(); 4];
        assert!(req.spec.compile().is_ok());
        req.spec.within.push(layer.clone());
        assert!(req.spec.compile().is_err());
        req.spec.within.pop();
        req.spec.within[0].within.push(layer);
        assert!(req.spec.compile().is_err());
    }

    #[test]
    fn copies_have_independent_paths_and_offline_state() {
        let session = fixture();
        let mut req = SearchRequest {
            query_id: 1,
            spec: SearchSpec {
                text: "兔搜".into(),
                ..Default::default()
            },
            ..Default::default()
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
        req.spec.regex = true;
        req.spec.text = "[".into();
        assert!(session.search(&req).is_err());
    }

    #[test]
    fn file_names_search_independently_when_text_is_shared_or_missing() {
        let mut session = fixture();
        change_files(&mut session, |files| {
            files[1].id = 9;
            files[1].text_id = None;
            files[1].failure = Some(Failure::Corrupt);
        });
        let mut req = SearchRequest {
            query_id: 1,
            spec: SearchSpec {
                text: "0.pdf 兔搜".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let rows = session.search(&req).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].file_id, rows[0].count, rows[0].name_hit),
            (1, 2, true)
        );
        req.spec.name_only = true;
        assert!(session.search(&req).unwrap().is_empty());
        req.spec.text = "*.pdf".into();
        req.spec.filter.mtime_from = Some(1);
        let rows = session.search(&req).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].file_id, rows[0].count, rows[0].name_hit),
            (9, 0, true)
        );
        assert!(rows[0].offline);
        req.spec.filter.size_min = Some(1);
        assert!(session.search(&req).unwrap().is_empty());
    }

    #[test]
    fn filters_apply_to_individual_copies_with_inclusive_bounds() {
        let mut session = fixture();
        change_files(&mut session, |files| {
            files[1].root = 2;
            files[1].name = "1.docx".into();
            files[1].ext = "docx".into();
            files[1].size = 2048;
            files[1].mtime = 1_780_000_000_000;
        });
        for (index, (mut json, expected)) in [
            (serde_json::json!({"rootIds":[1,2], "exts":[]}), vec![1, 2]),
            (serde_json::json!({"rootIds":[2]}), vec![2]),
            (serde_json::json!({"exts":["pdf","xlsx"]}), vec![1]),
            (serde_json::json!({"sizeMax":0}), vec![1]),
            (
                serde_json::json!({"mtimeTo":1_779_999_999_999_i64}),
                vec![1],
            ),
            (serde_json::json!({"rootIds":[1],"exts":["docx"]}), vec![]),
            (
                serde_json::json!({
                    "rootIds":[2], "exts":["docx"], "sizeMin":2048, "sizeMax":2048,
                    "mtimeFrom":1_780_000_000_000_i64, "mtimeTo":1_780_000_000_000_i64
                }),
                vec![2],
            ),
        ]
        .into_iter()
        .enumerate()
        {
            json = serde_json::json!({"filter":json});
            json["queryId"] = (index + 1).into();
            json["text"] = "兔搜".into();
            json["regex"] = false.into();
            json["caseSensitive"] = false.into();
            json["word"] = false.into();
            let req = serde_json::from_value(json).unwrap();
            let mut ids: Vec<_> = session
                .search(&req)
                .unwrap()
                .iter()
                .map(|h| h.file_id)
                .collect();
            ids.sort_unstable();
            assert_eq!(ids, expected);
        }
    }

    #[test]
    fn request_uses_flat_order_fields_and_reorders_only_the_latest_query() {
        let mut session = fixture();
        change_files(&mut session, |files| {
            files[0].size = 20;
            files[1].size = 10;
        });
        let mut req: SearchRequest = serde_json::from_value(serde_json::json!({
            "queryId": 8, "text":"兔搜", "word":false, "regex":false, "caseSensitive":false,
            "sort":"size", "desc":false, "filter":{"exts":["pdf"], "sizeMin":10}
        }))
        .unwrap();
        assert_eq!(req.order.sort, search::SortKey::Size);
        assert!(!req.order.desc);
        assert_eq!(req.spec.filter.size_min, Some(10));
        let hits = session.search(&req).unwrap();
        assert_eq!(hits.iter().map(|h| h.file_id).collect::<Vec<_>>(), [2, 1]);
        req.query_id = 7;
        req.spec.text = "没有结果".into();
        session.search(&req).unwrap();
        assert!(session.reorder(7, req.order).is_err());
        req.order.desc = true;
        assert_eq!(session.reorder(8, req.order).unwrap(), [1, 2]);
        req.order.sort = search::SortKey::Default;
        assert_eq!(session.reorder(8, req.order).unwrap(), [2, 1]);
        req.order.sort = search::SortKey::Score;
        assert_eq!(session.reorder(8, req.order).unwrap(), [1, 2]);
    }

    fn request(query_id: u64) -> SearchRequest {
        SearchRequest {
            query_id,
            spec: SearchSpec {
                text: "兔搜".into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn previews_require_current_hits_and_work_offline() {
        let mut session = fixture();
        let preview = |session: &Session, id, file| session.preview(id, file, Default::default());
        assert!(preview(&session, 1, 2).is_err());
        session.search(&request(1)).unwrap();
        let body = preview(&session, 1, 2).unwrap().unwrap();
        assert_eq!(body.text, "兔搜 兔搜");
        assert_eq!(body.marks, [(0, 2), (3, 5)]);
        assert!(preview(&session, 1, 3).is_err());
        let mut req = request(2);
        req.spec.name_only = true;
        req.spec.text = "0.pdf".into();
        session.search(&req).unwrap();
        assert!(preview(&session, 1, 2).is_err());
        assert!(preview(&session, 2, 2).is_err());
        assert!(preview(&session, 2, 1).unwrap().unwrap().marks.is_empty());
        session.cancel(2);
        assert!(preview(&session, 2, 1).is_err());
        change_files(&mut session, |files| {
            files[0].text_id = None;
        });
        req.query_id = 3;
        session.search(&req).unwrap();
        assert!(preview(&session, 3, 1).unwrap().is_none());
    }

    #[test]
    fn approximate_results_follow_unchanged_exact_hits() {
        let mut session = fixture();
        change_files(&mut session, |files| {
            files[0].name = "chongqing.pdf".into();
            files[1].name = "重-庆.pdf".into();
        });
        let mut req = request(1);
        req.spec.text = "chongqing".into();
        let exact = session.search(&req).unwrap();
        req.query_id = 2;
        req.spec.approximate = true;
        let all = session.search(&req).unwrap();
        assert_eq!(exact.len(), 1);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].score, exact[0].score);
        assert!(!all[0].approx && all[1].approx);
        assert_eq!(
            session
                .reorder(
                    2,
                    SortOrder {
                        sort: search::SortKey::Mtime,
                        desc: true
                    }
                )
                .unwrap(),
            [1, 2]
        );
        assert_eq!(session.snippets(2, &[2]).unwrap()[0].marks, [(0, 3)]);
    }

    #[test]
    fn duplicate_groups_ignore_availability_and_use_query_ids() {
        let mut s = fixture();
        change_files(&mut s, |files| {
            for file in files {
                file.size = 720;
            }
        });
        let groups = || {
            s.duplicate_groups(1, DuplicateScope::Project, None)
                .unwrap()
        };
        let initial = groups();
        assert_eq!(initial[0].savings, 720);
        assert_eq!(initial[0].copies[0].file_id, 2);
        std::fs::remove_file(&s.files.get(1).unwrap().path).unwrap();
        assert_eq!(groups(), initial);
        let mut req = request(1);
        req.spec.text = "0.pdf".into();
        s.search(&req).unwrap();
        assert!(
            s.duplicate_groups(1, DuplicateScope::Results, Some(1))
                .unwrap()
                .is_empty()
        );
        assert!(
            s.duplicate_groups(2, DuplicateScope::Project, None)
                .is_err()
        );
        change_files(&mut s, |files| {
            files[1].text_id = None;
        });
        assert!(
            s.duplicate_groups(1, DuplicateScope::Project, None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn export_observes_current_order_and_cancellation() {
        use indexer::export::{Format, ZH};
        let session = fixture();
        session.search(&request(1)).unwrap();
        session
            .reorder(
                1,
                SortOrder {
                    sort: search::SortKey::Mtime,
                    desc: false,
                },
            )
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.csv");
        let stop = std::sync::atomic::AtomicBool::new(false);
        let export = || {
            session.export(1, &path, Format::Csv, &ZH, &stop, |done, total| {
                assert_eq!((done, total), (2, 2))
            })
        };
        assert_eq!(export().unwrap(), 2);
        let data = std::fs::read_to_string(&path).unwrap();
        assert!(data.lines().nth(1).unwrap().contains("0.pdf"));
        assert!(data.lines().nth(2).unwrap().contains("1.pdf"));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(export().is_err());
        assert_eq!(data, std::fs::read_to_string(&path).unwrap());
        session.cancel(1);
        assert!(session.export_title(1, Format::Csv).is_err());
    }

    #[test]
    fn stable_page_can_preview_and_export_while_counting() {
        use indexer::export::{Format, ZH};
        use std::sync::atomic::AtomicBool;
        let session = fixture_rows(2050, false);
        let output = tempfile::tempdir().unwrap();
        let path = output.path().join("结果.csv");
        let stop = AtomicBool::new(false);
        let mut page = None;
        std::thread::scope(|scope| {
            let mut export = None;
            let mut req = request(1);
            req.order.sort = search::SortKey::Mtime;
            session.stream(&req, |message| {
                match message {
                    SearchEvent::Started { ranking, .. } => assert!(ranking),
                    SearchEvent::Ranked {
                        order,
                        scores,
                        total,
                        ..
                    } => {
                        assert_eq!(order.len(), 500);
                        assert_eq!(total, Some(2050));
                        assert!(scores.iter().all(|&n| n > 0.0));
                        assert_eq!(session.snippets(1, &order[490..]).unwrap().len(), 10);
                        assert_eq!(session.export_title(1, Format::Csv).unwrap(), "兔搜");
                        let cancelled = AtomicBool::new(true);
                        assert_eq!(
                            session.export(1, &path, Format::Csv, &ZH, &cancelled, |_, _| {}),
                            Err("已取消导出")
                        );
                        page = Some((order, scores));
                        export = Some(scope.spawn(|| {
                            session.export(1, &path, Format::Csv, &ZH, &stop, |_, _| {})
                        }));
                    }
                    SearchEvent::Done { order, scores, .. } => {
                        let (ids, values) = page.as_ref().unwrap();
                        assert_eq!(ids, &order[..500]);
                        assert_eq!(values, &scores[..500]);
                        assert_eq!(order.len(), 2050);
                    }
                    SearchEvent::Failed { .. } => panic!("检索失败"),
                    _ => {}
                }
                true
            });
            assert_eq!(export.unwrap().join().unwrap(), Ok(2050));
        });
        assert_eq!(std::fs::read_to_string(path).unwrap().lines().count(), 2051);
    }

    #[test]
    fn snippets_are_bound_to_emitted_ids_and_not_to_original_paths() {
        let session = fixture();
        let mut events = vec![];
        session.stream(&request(1), |message| {
            let json = serde_json::to_value(&message).unwrap();
            events.push(json["event"].as_str().unwrap().to_owned());
            match message {
                SearchEvent::Started { candidates, .. } => {
                    assert_eq!(candidates, 2);
                    assert!(session.snippets(1, &[1]).is_err());
                }
                SearchEvent::Batch { hits, verified } => {
                    assert_eq!(verified, 2);
                    assert!(hits.iter().all(|h| h.score == 0.0));
                    let rows = session.snippets(1, &[2, 1]).unwrap();
                    assert_eq!(rows[0].file_id, 2);
                    assert_eq!(rows[0].text, "兔搜 兔搜");
                    assert_eq!(rows[0].marks, [(0, 2), (3, 5)]);
                    assert_eq!(serde_json::to_value(&rows[0]).unwrap()["fileId"], 2);
                    assert!(session.snippets(1, &[3]).is_err());
                }
                SearchEvent::Facets(f) => {
                    assert_eq!(f.types[0].count, 2);
                    assert_eq!(f.folders[0].count, 2);
                    assert_eq!(f.years[0].count, 2);
                }
                SearchEvent::Done { order, scores, .. } => {
                    assert_eq!(order, [2, 1]);
                    assert!(scores.iter().all(|&s| s > 0.0));
                    assert!(json["data"]["elapsedMs"].is_number());
                }
                _ => panic!("意外失败"),
            }
            true
        });
        assert_eq!(events, ["started", "batch", "facets", "done"]);
        let mut req = request(2);
        req.spec.name_only = true;
        req.spec.text = "0.pdf".into();
        assert_eq!(session.search(&req).unwrap().len(), 1);
        assert!(session.snippets(1, &[1]).is_err());
        assert!(session.snippets(2, &[2]).is_err());
        assert_eq!(session.snippets(2, &[1]).unwrap()[0].marks, [(0, 5)]);
    }

    #[test]
    fn cancelled_jobs_cannot_finish_or_supersede_a_newer_query() {
        let session = fixture();
        session.cancel(1);
        session.stream(&request(1), |_| panic!("已提前取消"));
        let mut delivered = false;
        session.stream(&request(2), |message| {
            match message {
                SearchEvent::Started { .. } => {}
                SearchEvent::Batch { .. } => {
                    delivered = true;
                    session.cancel(2);
                }
                _ => panic!("取消后不应再发送消息"),
            }
            true
        });
        assert!(delivered);
        assert!(session.snippets(2, &[1]).is_err());
        assert!(session.reorder(2, Default::default()).is_err());
        session.stream(&request(3), |message| {
            match message {
                SearchEvent::Started { .. } => {
                    assert_eq!(session.search(&request(4)).unwrap().len(), 2)
                }
                _ => panic!("已被新查询替代"),
            }
            true
        });
        session.cancel(3);
        assert_eq!(session.snippets(4, &[2]).unwrap().len(), 1);
        let mut req = request(5);
        req.spec.regex = true;
        req.spec.text = "[".into();
        let mut failed = false;
        session.stream(&req, |message| {
            assert!(matches!(
                message,
                SearchEvent::Failed {
                    code: "invalid_query",
                    ..
                }
            ));
            failed = true;
            true
        });
        assert!(failed);
    }
}
