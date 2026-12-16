// SPDX-License-Identifier: AGPL-3.0-only
//! 搜索只读已提交的文件清单。明确请求的结果使用相对路径，失败时不回显用户输入。
use anyhow::Result;
use indexer::FileFilter;
use search::{Engine, Flags, SortKey, SortOrder};
use serde_json::json;
use std::{ffi::OsString, path::PathBuf, process::ExitCode};

#[derive(Default)]
pub struct Lookup {
    pub text: String,
    flags: Flags,
    filter: FileFilter,
    since: Option<String>,
    until: Option<String>,
    limit: Option<usize>,
    sort: Option<SortKey>,
    asc: bool,
}

impl Lookup {
    pub fn option(&mut self, key: &str, args: &mut impl Iterator<Item = OsString>) -> Option<()> {
        let mut value = || {
            args.next()?
                .into_string()
                .ok()
                .filter(|s| !s.is_empty() && !s.starts_with("--"))
        };
        match key {
            "--regex" if !self.flags.regex => self.flags.regex = true,
            "--case" if !self.flags.case => self.flags.case = true,
            "--word" if !self.flags.word => self.flags.word = true,
            "--name-only" if !self.flags.name_only => self.flags.name_only = true,
            "--sort" if self.sort.is_none() => {
                self.sort = Some(serde_json::from_value(json!(value()?)).ok()?);
            }
            "--asc" if !self.asc => self.asc = true,
            "--root" if self.filter.root_ids.is_empty() => self
                .filter
                .root_ids
                .push(value()?.parse().ok().filter(|id| *id > 0)?),
            "--ext" if self.filter.exts.is_empty() => {
                for item in value()?.split(',') {
                    let ext = item.trim().trim_start_matches('.');
                    if ext.is_empty() {
                        return None;
                    }
                    self.filter.exts.push(ext.to_owned());
                }
            }
            "--since" if self.since.is_none() => self.since = Some(value()?),
            "--until" if self.until.is_none() => self.until = Some(value()?),
            "--limit" if self.limit.is_none() => {
                self.limit = Some(value()?.parse().ok().filter(|n| *n > 0)?)
            }
            _ => return None,
        }
        Some(())
    }

    pub fn run(mut self, dir: Option<PathBuf>, json: bool) -> Result<ExitCode> {
        let Ok(query) = search::parse(&self.text, self.flags) else {
            eprintln!(
                "{}",
                if self.flags.regex {
                    "正则表达式无效或可匹配空内容"
                } else {
                    "请至少输入一个有效的非排除词"
                }
            );
            return Ok(ExitCode::from(2));
        };
        let dir = match dir {
            Some(path) => path,
            None => super::catalog::default_dir()?,
        };
        let db = store::Reader::open(&dir)?;
        if let Some(date) = self.since {
            let Some((start, _)) = db.local_day(&date)? else {
                return Ok(invalid_date());
            };
            self.filter.mtime_from = Some(start);
        }
        if let Some(date) = self.until {
            let Some((_, end)) = db.local_day(&date)? else {
                return Ok(invalid_date());
            };
            if self.filter.mtime_from.is_some_and(|start| start > end) {
                return Ok(invalid_date());
            }
            self.filter.mtime_to = Some(end);
        }
        let files = indexer::files(&db)?;
        let engine = Engine::from_snapshot(&dir, db)?;
        let order = SortOrder {
            sort: self.sort.unwrap_or_default(),
            desc: !self.asc,
        };
        let mut hits = indexer::search_files(&engine, &query, &files, &self.filter, order)?;
        let total = hits.len();
        hits.truncate(self.limit.unwrap_or(50));
        if json {
            let rows: Vec<_> = hits
                .into_iter()
                .map(|(file, hit)| {
                    json!({
                        "fileId":file.id, "rootId":file.root, "relative":file.relative,
                        "name":file.name, "ext":file.ext, "size":file.size, "mtime":file.mtime,
                        "count":hit.count, "nameHit":hit.name_hit, "score":hit.score,
                        "offline":file.offline() || !file.available()
                    })
                })
                .collect();
            println!("{}", json!({"total":total, "hits":rows}));
        } else {
            println!("找到 {total} 个文件，显示 {} 个", hits.len());
            for (file, hit) in hits {
                let name = if hit.name_hit { " 文件名命中" } else { "" };
                println!(
                    "[{}] {}{} 正文命中={} 次 得分={:.6}",
                    file.root,
                    file.relative.escape_debug(),
                    name,
                    hit.count,
                    hit.score
                );
            }
        }
        Ok(ExitCode::SUCCESS)
    }
}

fn invalid_date() -> ExitCode {
    eprintln!("请按 YYYY-MM-DD 输入有效日期，起始日期不能晚于结束日期");
    ExitCode::from(2)
}
