// SPDX-License-Identifier: AGPL-3.0-only
//! 一次查询的核对、排序和按需摘要共用同一份文件清单与编译后的查询。
mod pages;
use super::{Hit, SearchRequest, Session};
pub use pages::PageMark;
pub(super) use pages::Pages;
use search::{Flags, Progress, Query, RankProgress};
use serde::Serialize;
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

#[derive(Serialize)]
#[serde(
    tag = "event",
    content = "data",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum SearchEvent {
    Started {
        candidates: usize,
        limited: bool,
        ranking: bool,
    },
    Ranked {
        order: Vec<i64>,
        scores: Vec<f64>,
        verified: usize,
        total: Option<usize>,
    },
    Counting {
        verified: usize,
        candidates: usize,
        matched: usize,
    },
    Batch {
        hits: Vec<Hit>,
        verified: usize,
    },
    Facets(indexer::facets::Facets),
    Approx {
        hits: Vec<Hit>,
    },
    #[serde(rename = "approxDone")]
    ApproxDone {
        total: usize,
        order: Vec<i64>,
        scores: Vec<f64>,
    },
    Done {
        total: usize,
        elapsed_ms: u64,
        order: Vec<i64>,
        scores: Vec<f64>,
    },
    Failed {
        code: &'static str,
        message: &'static str,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    pub file_id: i64,
    pub text: String,
    pub marks: Vec<(usize, usize)>,
}

#[derive(Default)]
pub(super) struct Active {
    id: u64,
    stop: AtomicBool,
    pub(super) query: OnceLock<Query>,
    pub(super) abbreviation: OnceLock<(String, indexer::FileFilter)>,
    // 只能读取该查询已经返回的文件，值表示正文是否命中。
    sent: Mutex<HashMap<i64, bool>>,
    pub(super) spec: OnceLock<super::SearchSpec>,
    pub(super) order: Mutex<search::SortOrder>,
    pub(super) hits: OnceLock<Vec<search::Hit>>,
    pub(super) approximate: OnceLock<Vec<search::Hit>>,
    pub(super) relaxed: OnceLock<Query>,
    approximate_ids: Mutex<std::collections::HashSet<i64>>,
}

impl Active {
    fn for_file(&self, id: i64) -> Option<&Query> {
        if self.relaxed.get().is_some() && self.approximate_ids.lock().unwrap().contains(&id) {
            self.relaxed.get()
        } else {
            self.query.get()
        }
    }

    pub(super) fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

impl super::SearchSpec {
    pub fn compile(&self) -> Result<Query, &'static str> {
        self.compile_with_distance(10)
    }

    pub fn compile_with_distance(&self, distance: usize) -> Result<Query, &'static str> {
        self.compile_configured(distance, &search::Dictionary::default())
    }

    pub fn compile_configured(
        &self,
        distance: usize,
        dictionary: &search::Dictionary,
    ) -> Result<Query, &'static str> {
        self.compile_layers(distance, dictionary, None)
    }

    pub fn wants_approx(&self) -> bool {
        self.within
            .iter()
            .chain(std::iter::once(self))
            .any(|layer| layer.approximate && !layer.regex)
    }

    pub fn compile_layers(
        &self,
        distance: usize,
        dictionary: &search::Dictionary,
        lattice: Option<&Arc<search::Lattice>>,
    ) -> Result<Query, &'static str> {
        if self.within.len() > 4 || self.within.iter().any(|layer| !layer.within.is_empty()) {
            return Err("最多保留四层外部搜索条件");
        }
        let mut layers = self.within.iter().chain(std::iter::once(self));
        let first = layers
            .next()
            .unwrap()
            .compile_layer(distance, dictionary, lattice)?;
        layers.try_fold(first, |query, layer| {
            Ok(query.and(layer.compile_layer(distance, dictionary, lattice)?))
        })
    }

    pub fn select<'a>(&self, files: &'a [indexer::FileRecord]) -> Vec<search::FileRef<'a>> {
        let outer: Vec<_> = self.within.iter().map(|s| &s.filter).collect();
        self.filter.select_within(files, &outer)
    }

    fn compile_layer(
        &self,
        distance: usize,
        dictionary: &search::Dictionary,
        lattice: Option<&Arc<search::Lattice>>,
    ) -> Result<Query, &'static str> {
        let flags = Flags {
            regex: self.regex,
            case: self.case_sensitive,
            word: self.word,
            name_only: self.name_only,
        };
        let query = if self.approximate
            && let Some(lattice) = lattice
        {
            let empty = search::Dictionary::default();
            search::parse_relaxed(
                &self.text,
                flags,
                distance,
                if self.synonyms { dictionary } else { &empty },
                lattice.clone(),
            )
        } else if self.synonyms {
            search::parse_expanded(&self.text, flags, distance, dictionary)
        } else {
            search::parse_with_distance(&self.text, flags, distance)
        };
        query.map_err(|reason| {
            if flags.regex && reason.contains("匹配空内容") {
                "表达式可以匹配空内容，请写得更具体"
            } else if flags.regex {
                "正则表达式有误，请检查括号和转义符"
            } else if reason.contains("NEAR") {
                match reason.as_str() {
                    "排除词不能用 NEAR" => "排除词不能用 NEAR",
                    "NEAR 距离须为 1 到 100 的整数" => "NEAR 距离须为 1 到 100 的整数",
                    _ => "NEAR 两侧各需要一个词或短语",
                }
            } else {
                "请至少输入一个不带排除符的关键词"
            }
        })
    }
}

impl Session {
    pub(super) fn current(&self, id: u64) -> Result<Arc<Active>, &'static str> {
        self.active
            .lock()
            .unwrap()
            .as_ref()
            .filter(|q| q.id == id && !q.cancelled())
            .cloned()
            .ok_or("查询已更新，请重新搜索")
    }

    // 取消命令有时先于排队中的检索到达，保留编号以防旧任务重新启动。
    pub fn cancel(&self, id: u64) {
        let mut active = self.active.lock().unwrap();
        if let Some(previous) = active.as_ref() {
            if previous.id > id {
                return;
            }
            previous.stop.store(true, Ordering::Relaxed);
        }
        *active = Some(Arc::new(Active {
            id,
            stop: AtomicBool::new(true),
            ..Default::default()
        }));
    }

    fn start(&self, id: u64) -> Option<Arc<Active>> {
        let mut active = self.active.lock().unwrap();
        if let Some(previous) = active.as_ref() {
            if previous.id > id || (previous.id == id && previous.cancelled()) {
                return None;
            }
            previous.stop.store(true, Ordering::Relaxed);
        }
        let next = Arc::new(Active {
            id,
            ..Default::default()
        });
        *active = Some(next.clone());
        Some(next)
    }

    fn hit(
        &self,
        found: search::Hit,
        distribution: Option<&mut indexer::facets::Distribution>,
        approx: bool,
    ) -> Option<Hit> {
        let file = indexer::find_file(&self.files, found.id)?;

        if let Some(counts) = distribution {
            counts.add(file);
        }
        let container = file.member.as_ref().map(|m| crate::Container {
            file_id: m.outer_id,
            name: m
                .outer_path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            dir: m
                .outer_path
                .parent()
                .unwrap_or(Path::new(""))
                .to_string_lossy()
                .into_owned(),
        });
        let member_dir = file
            .member
            .as_ref()
            .and_then(|m| {
                m.chain
                    .join("/")
                    .rsplit_once('/')
                    .map(|(dir, _)| dir.to_owned())
            })
            .unwrap_or_default();
        Some(Hit {
            container,
            member_dir,
            approx,
            pinyin: false,
            file_id: file.id,
            name: file.name.clone(),
            dir: file
                .path
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .to_string_lossy()
                .into_owned(),
            ext: file.ext.clone(),
            preview_ext: self.formats.alias(&file.ext).map(str::to_owned),
            size: file.size,
            mtime: file.mtime,
            count: found.count,
            name_hit: found.name_hit,
            offline: self.offline(file),
            score: found.score,
        })
    }

    pub fn stream(&self, req: &SearchRequest, send: impl FnMut(SearchEvent) -> bool) {
        self.stream_configured(req, 10, &search::Dictionary::default(), send);
    }

    pub fn stream_configured(
        &self,
        req: &SearchRequest,
        distance: usize,
        dictionary: &search::Dictionary,
        mut send: impl FnMut(SearchEvent) -> bool,
    ) {
        let start = Instant::now();
        let Some(current) = self.start(req.query_id) else {
            return;
        };
        let compiled = req.spec.compile_configured(distance, dictionary);
        let limited = compiled.as_ref().is_ok_and(Query::expansion_limit);
        let query = match if limited {
            req.spec.compile_with_distance(distance)
        } else {
            compiled
        } {
            Ok(query) => current.query.get_or_init(|| query),
            Err(message) => {
                if !current.cancelled() {
                    send(SearchEvent::Failed {
                        code: "invalid_query",
                        message,
                    });
                }
                return;
            }
        };
        if current.cancelled() {
            return;
        }
        // 缩写只能来自本次检索的第一组，界面不能另外指定待发送的词或原文。
        if req.spec.within.is_empty()
            && !req.spec.regex
            && let Some(term) = req.spec.text.split_whitespace().next()
            && semantic::expansion::abbreviation(term)
        {
            current
                .abbreviation
                .get_or_init(|| (term.to_owned(), req.spec.filter.clone()));
        }
        let distribution_for_query = || {
            indexer::facets::Distribution::new(
                req.spec
                    .within
                    .iter()
                    .chain(std::iter::once(&req.spec))
                    .map(|layer| &layer.filter),
                self.status.roots.iter().map(|f| (f.id, f.label.clone())),
            )
        };
        let mut distribution = distribution_for_query();
        let mut last = Instant::now();
        let mut counting = None;
        let mut matched = 0;
        let mut candidates = 0;
        let mut complete_facets = false;

        let files = req.spec.select(&self.files);
        let hide = req.spec.hide_similar;
        let mut checked = 0;
        let results = self.engine.ranked_files(
            query,
            &files,
            req.order,
            |hit| {
                indexer::find_file(&self.files, hit.id)
                    .expect("命中来自当前清单")
                    .rank(hit)
            },
            &current.stop,
            |event| {
                if current.cancelled() {
                    return false;
                }
                match event {
                    RankProgress::Started { candidates: n } => {
                        candidates = n;
                        let ranking = !hide
                            && !self.engine.temporary()
                            && !req.spec.regex
                            && !req.spec.within.iter().any(|layer| layer.regex)
                            && n > 500;
                        return send(SearchEvent::Started {
                            candidates,
                            limited,
                            ranking,
                        });
                    }
                    RankProgress::Ranked {
                        hits,
                        verified,
                        exact_ids,
                    } => {
                        if hide || candidates <= 500 {
                            return true;
                        }
                        current.spec.get_or_init(|| req.spec.clone());
                        *current.order.lock().unwrap() = req.order;
                        let (order, scores) = hits.iter().map(|h| (h.id, h.score)).unzip();
                        let total = exact_ids.as_ref().map(Vec::len);
                        if !send(SearchEvent::Ranked {
                            order,
                            scores,
                            verified,
                            total,
                        }) {
                            return false;
                        }
                        counting = Some(Instant::now());
                        if let Some(ids) = exact_ids {
                            let mut all = distribution_for_query();
                            for id in ids {
                                if current.cancelled() {
                                    return false;
                                }
                                if let Some(file) = indexer::find_file(&self.files, id) {
                                    all.add(file);
                                }
                            }
                            distribution = all;
                            complete_facets = true;
                        }
                        return send(SearchEvent::Facets(distribution.snapshot()));
                    }
                    RankProgress::Batch { mut hits, verified } => {
                        checked = verified;
                        matched += hits.len();
                        // 旧批次协议在收到排定事件前不展示分数。
                        for hit in &mut hits {
                            hit.score = 0.0;
                        }
                        let hits = if hide {
                            vec![]
                        } else {
                            self.batch(
                                &current,
                                hits,
                                (!complete_facets).then_some(&mut distribution),
                                false,
                            )
                        };
                        if !send(SearchEvent::Batch { hits, verified }) {
                            return false;
                        }
                    }
                }
                if let Some(tick) = &mut counting
                    && tick.elapsed().as_millis() >= 200
                {
                    *tick = Instant::now();
                    if !send(SearchEvent::Counting {
                        verified: checked,
                        candidates,
                        matched,
                    }) {
                        return false;
                    }
                }
                if !hide && !complete_facets && last.elapsed().as_millis() >= 300 {
                    last = Instant::now();
                    return !current.cancelled()
                        && send(SearchEvent::Facets(distribution.snapshot()));
                }
                true
            },
        );
        if current.cancelled() {
            return;
        }
        let Ok(mut rows) = results.map_err(|_| ()).and_then(|hits| {
            hits.into_iter()
                .map(|hit| {
                    let file = indexer::find_file(&self.files, hit.id).ok_or(())?;
                    Ok((file, hit))
                })
                .collect::<Result<Vec<_>, ()>>()
        }) else {
            self.cancel(req.query_id);
            send(SearchEvent::Failed {
                code: "read_error",
                message: "读取原文失败，请重新建立索引",
            });
            return;
        };

        let approximate = req.spec.wants_approx();
        let search_extra =
            |send: &mut dyn FnMut(SearchEvent) -> bool,
             exact: &[(&indexer::FileRecord, search::Hit)]| {
                let ids: std::collections::HashSet<_> = exact.iter().map(|(_, h)| h.id).collect();
                let remaining: Vec<_> = files
                    .iter()
                    .copied()
                    .filter(|f| !ids.contains(&f.id))
                    .collect();
                if self.lattice.get().is_none() {
                    let grid = search::Lattice::build(
                        self.files.iter().map(|f| f.name.as_str()),
                        &current.stop,
                    )
                    .ok_or("搜索已取消")?;
                    let _ = self.lattice.set(Arc::new(grid));
                }
                let relaxed = req
                    .spec
                    .compile_layers(distance, dictionary, self.lattice.get())?;
                let query = current.relaxed.get_or_init(|| relaxed);
                let hits = self
                    .engine
                    .stream_files(query, &remaining, &current.stop, |event| {
                        if current.cancelled() {
                            return false;
                        }
                        if !hide
                            && let Progress::Batch { hits, .. } = event
                            && !hits.is_empty()
                        {
                            return send(SearchEvent::Approx {
                                hits: self.batch(&current, hits, None, true),
                            });
                        }
                        true
                    })
                    .map_err(|_| "读取原文失败")?;
                indexer::sort_hits(&self.files, &hits, req.order).map_err(|_| "文件清单已更新")
            };
        // 隐藏重复时一起比较两组命中，避免旧的精确结果遮住更新的近似结果。
        let mut early = (hide && approximate).then(|| search_extra(&mut send, &rows));
        if hide {
            let mut empty = Vec::new();
            let extra = early
                .as_mut()
                .and_then(|result| result.as_mut().ok())
                .unwrap_or(&mut empty);
            self.hide_similar(&current, &mut rows, extra);
            for batch in rows.chunks(50) {
                if current.cancelled() {
                    return;
                }
                let hits = self.batch(
                    &current,
                    batch.iter().map(|(_, hit)| *hit),
                    Some(&mut distribution),
                    false,
                );
                if !send(SearchEvent::Batch {
                    hits,
                    verified: checked,
                }) {
                    self.cancel(req.query_id);
                    return;
                }
            }
        }
        if current.cancelled() || !send(SearchEvent::Facets(distribution.snapshot())) {
            self.cancel(req.query_id);
            return;
        }
        current.spec.get_or_init(|| req.spec.clone());
        *current.order.lock().unwrap() = req.order;
        let hits = current
            .hits
            .get_or_init(|| rows.iter().map(|(_, hit)| *hit).collect());
        if !approximate {
            let _ = current.approximate.set(vec![]);
        }
        let (order, scores) = hits.iter().map(|hit| (hit.id, hit.score)).unzip();
        if current.cancelled()
            || !send(SearchEvent::Done {
                total: hits.len(),
                elapsed_ms: start.elapsed().as_millis() as u64,
                order,
                scores,
            })
        {
            self.cancel(req.query_id);
            return;
        }
        if !approximate || current.cancelled() {
            return;
        }
        let extra = early.unwrap_or_else(|| search_extra(&mut send, &rows));
        if current.cancelled() {
            return;
        }
        let Ok(rows) = extra else {
            let _ = current.approximate.set(vec![]);
            send(SearchEvent::Failed {
                code: "approx",
                message: "近似搜索失败，已保留精确结果",
            });
            return;
        };
        if hide {
            for batch in rows.chunks(50) {
                if current.cancelled() {
                    return;
                }
                let hits = self.batch(&current, batch.iter().map(|(_, hit)| *hit), None, true);
                if !send(SearchEvent::Approx { hits }) {
                    self.cancel(req.query_id);
                    return;
                }
            }
        }
        let approx = current
            .approximate
            .get_or_init(|| rows.into_iter().map(|(_, h)| h).collect());
        let (order, scores) = approx.iter().map(|h| (h.id, h.score)).unzip();
        if !current.cancelled()
            && !send(SearchEvent::ApproxDone {
                total: approx.len(),
                order,
                scores,
            })
        {
            self.cancel(req.query_id);
        }
    }

    fn batch(
        &self,
        active: &Active,
        hits: impl IntoIterator<Item = search::Hit>,
        mut distribution: Option<&mut indexer::facets::Distribution>,
        approx: bool,
    ) -> Vec<Hit> {
        let mut rows: Vec<_> = hits
            .into_iter()
            .filter_map(|hit| self.hit(hit, distribution.as_deref_mut(), approx))
            .collect();
        if approx && let Some(relaxed) = active.relaxed.get() {
            let mut ids = active.approximate_ids.lock().unwrap();
            for row in &mut rows {
                row.pinyin = relaxed.pinyin_match(&row.name);
                ids.insert(row.file_id);
            }
        }
        active
            .sent
            .lock()
            .unwrap()
            .extend(rows.iter().map(|h| (h.file_id, h.count > 0)));
        rows
    }

    fn hide_similar(
        &self,
        active: &Active,
        exact: &mut Vec<(&indexer::FileRecord, search::Hit)>,
        extra: &mut Vec<(&indexer::FileRecord, search::Hit)>,
    ) {
        let mut candidates = Vec::new();
        for (rows, query) in [
            (exact.as_slice(), active.query.get()),
            (extra.as_slice(), active.relaxed.get()),
        ] {
            let Some(query) = query else { continue };
            for (file, hit) in rows {
                if hit.count > 0
                    && let Some(id) = file.text_id
                {
                    candidates.push((file.mtime, file.id, id, query));
                }
            }
        }
        candidates.sort_unstable_by_key(|&(mtime, id, ..)| std::cmp::Reverse((mtime, id)));
        let mut passages = search::MatchedPassages::default();
        let mut hidden = std::collections::HashSet::new();
        for (_, file, text, query) in candidates {
            if active.cancelled() {
                return;
            }
            if passages.duplicate(&self.engine, query, text, &active.stop) {
                hidden.insert(file);
            }
        }
        exact.retain(|(_, hit)| !hidden.contains(&hit.id));
        extra.retain(|(_, hit)| !hidden.contains(&hit.id));
    }

    pub fn preview(
        &self,
        id: u64,
        file_id: i64,
        request: search::PreviewRequest,
    ) -> Result<Option<search::Preview>, &'static str> {
        let active = self.current(id)?;
        let query = active.for_file(file_id).ok_or("搜索尚未开始")?;
        let has_hits = *active
            .sent
            .lock()
            .unwrap()
            .get(&file_id)
            .ok_or("该文件不在结果中")?;
        let file = indexer::find_file(&self.files, file_id).ok_or("文件已更新")?;
        let Some(text_id) = file.text_id else {
            return Ok(None);
        };
        if !self.engine.has_document(text_id) {
            return Ok(None);
        }
        let result = self
            .engine
            .preview(query, text_id, has_hits, request, &active.stop)
            .map_err(|_| "无法读取预览")?;
        if active.cancelled() {
            return Err("查询已更新");
        }
        Ok(Some(result))
    }

    pub fn snippets(&self, id: u64, files: &[i64]) -> Result<Vec<Snippet>, &'static str> {
        let active = self.current(id)?;
        let mut output = Vec::new();
        for &file_id in files {
            if active.cancelled() {
                return Err("查询已更新");
            }
            let query = active.for_file(file_id).ok_or("搜索尚未开始")?;
            let has_body = *active
                .sent
                .lock()
                .unwrap()
                .get(&file_id)
                .ok_or("该文件不在结果中")?;
            let file = indexer::find_file(&self.files, file_id).ok_or("文件已更新")?;
            let item = if has_body {
                self.engine
                    .snippet(query, file.text_id.ok_or("没有正文")?)
                    .map_err(|_| "读取摘要失败")?
            } else {
                query.name_snippet(&file.name)
            };
            output.push(Snippet {
                file_id,
                text: item.text,
                marks: item.marks,
            });
        }
        if active.cancelled() {
            return Err("查询已更新");
        }
        Ok(output)
    }

    /// 验证程序使用同一事件流，按最终编号收集结果。
    pub fn search(&self, req: &SearchRequest) -> Result<Vec<Hit>, &'static str> {
        let mut pending = HashMap::new();
        let mut result = Ok(Vec::new());
        self.stream(req, |event| {
            match event {
                SearchEvent::Started { .. }
                | SearchEvent::Ranked { .. }
                | SearchEvent::Counting { .. }
                | SearchEvent::Facets(_) => {}
                SearchEvent::Batch { hits, .. } | SearchEvent::Approx { hits } => {
                    pending.extend(hits.into_iter().map(|h| (h.file_id, h)))
                }
                SearchEvent::Failed { message, .. } => result = Err(message),
                SearchEvent::Done { order, scores, .. }
                | SearchEvent::ApproxDone { order, scores, .. } => {
                    let batch: Result<Vec<_>, &'static str> = order
                        .into_iter()
                        .zip(scores)
                        .map(|(id, score)| {
                            let mut hit = pending.remove(&id).ok_or("结果缺失")?;
                            hit.score = score;
                            Ok(hit)
                        })
                        .collect();
                    match batch {
                        Ok(batch) => {
                            if let Ok(rows) = &mut result {
                                rows.extend(batch);
                            }
                        }
                        Err(e) => result = Err(e),
                    }
                }
            }
            true
        });
        result
    }
}
