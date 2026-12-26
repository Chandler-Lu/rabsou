// SPDX-License-Identifier: AGPL-3.0-only
//! 本机核对拼音，只从首轮原词命中里提取释义。模型问题不包含本地提取的名称。
use super::*;
use egress::api::{self, AnswerTask, Evidence};
use semantic::expansion::{Finder, alternatives};

const STALE: &str = "搜索结果已更新，请重新检索";

impl Session {
    pub fn expand_term(
        &self,
        dir: &Path,
        prompts: &egress::Confirmations,
        query_id: u64,
        current_project: impl Fn() -> bool,
    ) -> egress::Result<Vec<String>> {
        let active = self.current(query_id)?;
        let (term, filter) = active.abbreviation.get().ok_or(STALE)?;
        let finder = Finder::new(term).ok_or(STALE)?;
        let valid = || current_project() && self.current(query_id).is_ok();
        let hits = active.hits.get().ok_or(STALE)?;
        if !valid() {
            return Err(STALE);
        }
        // 即使原词零命中，仍可在本机独立找出只写中文名的资料。拼音候选始终留在本机。
        let query = active.query.get().ok_or(STALE)?;
        let names = self
            .engine
            .initial_names(term, query, &filter.select(&self.files), valid)
            .map_err(|_| STALE)?;
        if !valid() {
            return Err(STALE);
        }
        if query.name_only() || !hits.iter().any(|h| h.count > 0) {
            return Ok(names);
        }
        let mut ranked: Vec<_> = hits.iter().filter(|h| h.count > 0).collect();
        ranked.sort_unstable_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then(b.count.cmp(&a.count))
                .then(a.id.cmp(&b.id))
        });
        let settings = egress::load(dir)?;
        let db = store::Reader::open(dir).map_err(|_| STALE)?;
        let mut seen = BTreeSet::new();
        let mut definitions = BTreeSet::new();
        let mut candidates = Vec::new();
        for hit in ranked {
            if !valid() {
                return Err(STALE);
            }
            if seen.len() >= 16 {
                break;
            }
            let file = indexer::find_file(&self.files, hit.id).ok_or(STALE)?;
            let Some(text) = file.text_id else { continue };
            if !seen.insert(text) {
                continue;
            }
            let source = db.file_source(file.id).map_err(|_| STALE)?;
            if source.root != file.root || source.text != text {
                return Err(STALE);
            }
            let doc = db.document(text).map_err(|_| STALE)?;
            let Some(window) = finder.best(&doc.text) else {
                continue;
            };
            // 释义冲突时不猜全称，独立核实的拼音匹配仍可使用。
            if window.conflicting {
                return Ok(names);
            }
            let explicit = window.definition.is_some();
            if let Some(name) = window.definition
                && !definitions
                    .iter()
                    .any(|d: &String| d.eq_ignore_ascii_case(&name))
            {
                definitions.insert(name);
                if definitions.len() > 1 {
                    return Ok(names);
                }
            }
            let Some(rule) = settings.roots.iter().find(|r| r.id == file.root) else {
                continue;
            };
            if rule.mode == Some(egress::Mode::Off) {
                continue;
            }
            candidates.push((
                !explicit,
                Evidence {
                    source,
                    identity: rule.identity.clone(),
                    start: window.start as u32,
                    end: window.end as u32,
                    heading: String::new(),
                },
            ));
        }
        drop(db);
        if !valid() {
            return Err(STALE);
        }
        let merge = |mut aliases: Vec<String>| {
            // 确保最有依据的拼音匹配不会被三个模型建议挤掉。
            for (rank, name) in names.into_iter().enumerate() {
                if !aliases.contains(&name) {
                    aliases.insert(aliases.len().min(1 + rank), name);
                }
            }
            aliases.truncate(3);
            aliases
        };
        candidates.sort_by_key(|(indirect, _)| *indirect);
        let evidence: Vec<_> = candidates.into_iter().take(4).map(|(_, e)| e).collect();
        if !evidence.is_empty()
            && let Ok(answer) = api::answer(
                dir,
                prompts,
                AnswerTask::Expansion(term),
                &evidence,
                valid,
                |_| Ok(()),
                None,
            )
        {
            if !valid() {
                return Err(STALE);
            }
            let sources = answer
                .sources
                .iter()
                .map(|s| s.body.as_str())
                .collect::<Vec<_>>();
            return Ok(merge(alternatives(
                term,
                &definitions,
                &answer.text,
                &sources,
            )));
        }
        if !valid() {
            return Err(STALE);
        }
        Ok(merge(alternatives(term, &definitions, "", &[])))
    }
}
