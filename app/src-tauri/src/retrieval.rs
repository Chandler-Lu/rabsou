// SPDX-License-Identifier: AGPL-3.0-only
use crate::Session;
use semantic::recall::{Passage, Semantic, recall};
use std::{collections::BTreeSet, path::Path};

mod expansion;
mod summary;

pub struct RetrievalQuery<'a> {
    pub text: &'a str,
    pub name_only: bool,
    pub filter: &'a indexer::FileFilter,
}
pub struct Retrieval {
    pub passages: Vec<Passage>,
    pub semantic: bool,
    pub warning: Option<&'static str>,
}

impl Session {
    /// 只在当前项目、筛选范围和已启用的文件夹交集内使用向量。
    pub fn retrieve(
        &self,
        dir: &Path,
        query: RetrievalQuery<'_>,
        settings: &egress::Settings,
        embed: impl FnOnce(&str) -> egress::Result<Vec<f32>>,
    ) -> egress::Result<Retrieval> {
        self.retrieve_within(dir, query, settings, None, &[], embed)
    }

    pub fn retrieve_within(
        &self,
        dir: &Path,
        query: RetrievalQuery<'_>,
        settings: &egress::Settings,
        query_id: Option<u64>,
        scope: &[egress::api::Evidence],
        embed: impl FnOnce(&str) -> egress::Result<Vec<f32>>,
    ) -> egress::Result<Retrieval> {
        let mut files = query.filter.select(&self.files);
        if !scope.is_empty() {
            let allowed = scope.iter().map(|e| e.source.file).collect::<BTreeSet<_>>();
            files.retain(|f| allowed.contains(&f.id));
        }
        if let Some(id) = query_id {
            let current = self.current(id)?;
            let hits = current.hits.get().ok_or("搜索结果已更新，请重新提问")?;
            let ids = hits.iter().map(|h| h.id).collect::<BTreeSet<_>>();
            files.retain(|f| ids.contains(&f.id));
        }
        let words = search::parse(
            query.text,
            search::Flags {
                name_only: query.name_only,
                ..Default::default()
            },
        )
        .map_err(|_| "检索条件无效")?;
        let db = store::Reader::open(dir).map_err(|_| "无法读取检索资料")?;
        let run = |semantic: Option<Semantic<'_>>| {
            recall(&db, &self.engine, &files, &words, semantic).map_err(|_| "无法召回资料")
        };
        let mut warning = None;
        if !query.name_only
            && let Some(model) = settings.embedding_id.as_deref()
        {
            let roots: BTreeSet<_> = settings
                .roots
                .iter()
                .filter(|r| {
                    (model.starts_with("local:") || r.mode != Some(egress::Mode::Off))
                        && r.vectors
                            .as_ref()
                            .is_some_and(|g| !g.paused && g.model == model)
                })
                .map(|r| r.id)
                .collect();
            let ids = files
                .iter()
                .filter_map(|f| indexer::find_file(&self.files, f.id))
                .filter(|file| roots.contains(&file.root))
                .filter_map(|file| file.text_id)
                .collect::<BTreeSet<_>>();
            let available = !ids.is_empty()
                && self
                    .vectors
                    .lock()
                    .unwrap()
                    .load(dir, model)
                    .is_ok_and(|rows| rows.iter().any(|v| ids.contains(&v.text)));
            if available {
                match embed(model).and_then(|v| semantic::quantize(&v).ok_or("问题向量无效"))
                {
                    Ok(question) => {
                        let mut cache = self.vectors.lock().unwrap();
                        if let Ok(vectors) = cache.load(dir, model)
                            && vectors
                                .iter()
                                .any(|v| v.data.len() == question.len() && ids.contains(&v.text))
                        {
                            let passages = run(Some(Semantic {
                                roots: &roots,
                                vectors,
                                question: &question,
                            }))?;
                            return Ok(Retrieval {
                                passages,
                                semantic: true,
                                warning: None,
                            });
                        }
                        warning = Some("向量不可用或维度不同，已改用关键词");
                    }
                    Err(error) => warning = Some(error),
                }
            }
        }
        Ok(Retrieval {
            passages: run(None)?,
            semantic: false,
            warning,
        })
    }
}
