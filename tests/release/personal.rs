// SPDX-License-Identifier: AGPL-3.0-only
//! 每次终止子进程后重新打开两个数据库，检查项目、保存的搜索、同义词和摘录。
use super::database::{
    Reader,
    projects::{Change, change},
    user::{Synonyms, User, evidence::Entry},
};
use serde_json::{Value, json};
use std::path::Path;

pub fn seed(dir: &Path) -> anyhow::Result<Value> {
    let active = Reader::open(dir)?.projects()?.active;
    change(
        dir,
        Change::Save {
            id: active,
            name: "中断恢复".into(),
            folders: vec![],
            now: 1,
        },
    )?;
    let id = Reader::open(dir)?.projects()?.active.unwrap();
    let mut user = User::open(dir)?;
    user.put(&json!({"text": "样本"}), id, Some(1), Some("已保存"))?;
    user.save_synonyms(&[Synonyms {
        terms: vec!["资料".into(), "文档".into()],
        enabled: true,
        note: Some("保留".into()),
    }])?;
    user.add_evidence(
        id,
        &[Entry {
            file_id: 1,
            quote: "样本".into(),
            end: "样本".len(),
            origin: "preview".into(),
            ..Default::default()
        }],
    )?;
    drop(user);
    snapshot(dir)
}

pub fn snapshot(dir: &Path) -> anyhow::Result<Value> {
    let projects = Reader::open(dir)?.projects()?;
    let user = User::open(dir)?;
    let library = user.library()?;
    let entries = user.evidence(projects.active.unwrap())?;
    assert_eq!(
        (library.saved.len(), library.synonyms.len(), entries.len()),
        (1, 1, 1)
    );
    Ok(json!([projects, library, entries]))
}
