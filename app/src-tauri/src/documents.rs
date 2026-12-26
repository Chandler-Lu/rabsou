// SPDX-License-Identifier: AGPL-3.0-only
//! 总结和对比前，核对所选文件是否属于本次搜索结果。
use crate::Session;
use egress::Result;
use std::{collections::BTreeSet, path::Path};
use store::{Reader, vectors::Source};

const STALE: &str = "资料或设置已更新，请重新提问";
pub struct Document {
    pub name: String,
    pub source: Option<Source>,
}

impl Session {
    pub fn evidence_file(&self, source: Source) -> Option<(String, String)> {
        let file = self.files.get(source.file)?;
        (file.root == source.root && file.text_id == Some(source.text))
            .then_some((file.name, file.relative))
    }

    pub fn documents(&self, dir: &Path, query_id: u64, ids: &[i64]) -> Result<Vec<Document>> {
        if !(1..=2).contains(&ids.len()) || ids.iter().collect::<BTreeSet<_>>().len() != ids.len() {
            return Err(STALE);
        }
        let current = self.current(query_id)?;
        let mut hits = BTreeSet::new();
        for hit in current
            .hits
            .get()
            .ok_or(STALE)?
            .iter()
            .chain(current.approximate.get().into_iter().flatten())
        {
            hits.insert(hit.id);
        }
        let db = Reader::open(dir).map_err(|_| STALE)?;
        ids.iter()
            .map(|&id| {
                let file = self
                    .files
                    .get(id)
                    .filter(|_| hits.contains(&id))
                    .ok_or(STALE)?;
                let source = db
                    .file_source(id)
                    .ok()
                    .filter(|s| s.root == file.root && Some(s.text) == file.text_id);
                Ok(Document {
                    name: file.name.clone(),
                    source,
                })
            })
            .collect()
    }
}
