// SPDX-License-Identifier: AGPL-3.0-only
//! 项目只保存根目录编号。同一路径可供多个项目使用，注册和关联在同一事务提交。
use crate::{Reader, catalog::register_in, writer::connect};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::Path};

#[derive(Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: i64,
    pub name: String,
    pub roots: BTreeSet<i64>,
}

#[derive(Serialize, Deserialize)]
pub struct Projects {
    pub active: Option<i64>,
    pub items: Vec<Project>,
    next_id: i64,
}

pub struct Location {
    pub kind: crate::catalog::VolumeKind,
    pub uid: String,
    pub mount: String,
    pub relative: String,
}

impl Reader {
    pub fn projects(&self) -> Result<Projects> {
        load(&self.0)
    }
}

impl Projects {
    pub fn current(&self) -> Option<&Project> {
        self.items.iter().find(|p| Some(p.id) == self.active)
    }

    fn create(&mut self, name: String) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        self.items.push(Project {
            id,
            name,
            roots: BTreeSet::new(),
        });
        self.active = Some(id);
        id
    }

    fn persist(&self, db: &Connection) -> Result<()> {
        db.execute(
            "INSERT INTO meta(key,value) VALUES('projects',?1)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [serde_json::to_string(self)?],
        )?;
        Ok(())
    }
}

fn stored(db: &Connection) -> Result<Option<Projects>> {
    let row: Option<String> = db
        .query_row("SELECT value FROM meta WHERE key='projects'", [], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(row.map(|text| serde_json::from_str(&text)).transpose()?)
}

fn load(db: &Connection) -> Result<Projects> {
    if let Some(data) = stored(db)? {
        return Ok(data);
    }
    // 旧索引先只读呈现。第一次修改项目时才把归属写回。
    let mut data = Projects {
        active: None,
        next_id: 1,
        items: Vec::new(),
    };
    let roots = db
        .prepare("SELECT id FROM roots")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<BTreeSet<i64>>>()?;
    if !roots.is_empty() {
        data.create("默认项目".into());
        data.items[0].roots = roots;
    }
    Ok(data)
}

// 保持命令行原有的全库目录操作，避免被移除的编号复用后串入旧项目。
pub(crate) fn include_new_root(db: &Connection, root: i64) -> Result<()> {
    if let Some(mut data) = stored(db)?
        && !data.items.iter().any(|p| p.roots.contains(&root))
    {
        if data.items.is_empty() {
            data.create("默认项目".into());
        }
        let active = data
            .items
            .iter_mut()
            .find(|p| Some(p.id) == data.active)
            .ok_or_else(|| anyhow::anyhow!("找不到当前项目"))?;
        active.roots.insert(root);
        data.persist(db)?;
    }
    Ok(())
}

pub(crate) fn forget_root(db: &Connection, root: i64) -> Result<()> {
    if let Some(mut data) = stored(db)? {
        for project in &mut data.items {
            project.roots.remove(&root);
        }
        data.persist(db)?;
    }
    Ok(())
}

pub enum Change {
    Save {
        id: Option<i64>,
        name: String,
        folders: Vec<Location>,
        now: i64,
    },
    Select(i64),
    Detach {
        project: i64,
        root: i64,
    },
    Delete(i64),
}

pub fn change(dir: &Path, change: Change) -> Result<()> {
    let mut db = connect(&dir.join("main.db"), false)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut data = load(&tx)?;
    let mut removed = BTreeSet::new();
    match change {
        Change::Save {
            id,
            name,
            folders,
            now,
        } => {
            let name = name.trim();
            ensure!(
                !name.is_empty() && !name.contains(char::is_control),
                "请填写项目名称"
            );
            ensure!(
                !data
                    .items
                    .iter()
                    .any(|p| Some(p.id) != id && p.name == name),
                "项目名称已存在"
            );
            let id = id.unwrap_or_else(|| data.create(name.into()));
            let project = data
                .items
                .iter_mut()
                .find(|p| p.id == id)
                .ok_or_else(|| anyhow::anyhow!("找不到项目"))?;
            project.name = name.to_owned();
            for folder in folders {
                let root = register_in(
                    &tx,
                    &folder.uid,
                    &folder.mount,
                    &folder.relative,
                    now,
                    folder.kind,
                )?;
                project.roots.insert(root);
            }
            data.active = Some(id);
        }
        Change::Select(id) => {
            ensure!(data.items.iter().any(|p| p.id == id), "找不到项目");
            data.active = Some(id);
        }
        Change::Detach { project, root } => {
            ensure!(
                data.items
                    .iter_mut()
                    .any(|p| p.id == project && p.roots.remove(&root)),
                "项目中没有这个文件夹"
            );
            removed.insert(root);
        }
        Change::Delete(id) => {
            let index = data
                .items
                .iter()
                .position(|p| p.id == id)
                .ok_or_else(|| anyhow::anyhow!("找不到项目"))?;
            removed = data.items.remove(index).roots;
            if data.active == Some(id) {
                data.active = data.items.first().map(|p| p.id);
            }
        }
    }
    for root in removed {
        if !data.items.iter().any(|p| p.roots.contains(&root)) {
            tx.execute("DELETE FROM roots WHERE id=?1", [root])?;
        }
    }
    data.persist(&tx)?;
    tx.commit()?;
    Ok(())
}
