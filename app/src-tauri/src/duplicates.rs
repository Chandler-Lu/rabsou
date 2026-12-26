// SPDX-License-Identifier: AGPL-3.0-only
//! 已解析文件按快照中的原文编号分组，离线时保留同样的分组与排序。
use super::Session;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DuplicateScope {
    Project,
    Results,
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    pub savings: u64,
    pub copies: Vec<CopyInfo>,
}
#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CopyInfo {
    pub file_id: i64,
    pub path: String,
    pub size: u64,
    pub mtime: u64,
}

impl Session {
    pub fn duplicate_groups(
        &self,
        generation: u64,
        scope: DuplicateScope,
        query_id: Option<u64>,
    ) -> Result<Vec<DuplicateGroup>, &'static str> {
        if self.status.generation != generation {
            return Err("文件清单已更新");
        }
        let allowed = match scope {
            DuplicateScope::Project => None,
            DuplicateScope::Results => {
                let active = self.current(query_id.ok_or("搜索尚未完成")?)?;
                let exact = active.hits.get().ok_or("搜索尚未完成")?;
                let extra = active.approximate.get().ok_or("搜索尚未完成")?;
                Some(
                    exact
                        .iter()
                        .chain(extra)
                        .map(|h| h.id)
                        .collect::<HashSet<_>>(),
                )
            }
        };
        let mut by_id = HashMap::<i64, Vec<_>>::new();
        for file in self.files.iter() {
            if let Some(id) = file.text_id
                && allowed.as_ref().is_none_or(|set| set.contains(&file.id))
            {
                by_id.entry(id).or_default().push(file);
            }
        }
        let mut result = Vec::new();
        for mut group in by_id.into_values().filter(|v| v.len() > 1) {
            group.sort_unstable_by_key(|f| (std::cmp::Reverse(f.mtime), f.id));
            result.push(DuplicateGroup {
                savings: group[0].size.saturating_mul(group.len() as u64 - 1),
                copies: group
                    .into_iter()
                    .map(|f| CopyInfo {
                        file_id: f.id,
                        path: f.record().path.to_string_lossy().into_owned(),
                        size: f.size,
                        mtime: f.mtime,
                    })
                    .collect(),
            });
        }
        result.sort_unstable_by_key(|g| (std::cmp::Reverse(g.savings), g.copies[0].file_id));
        Ok(result)
    }
}
