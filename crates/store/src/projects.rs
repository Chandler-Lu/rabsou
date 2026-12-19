// SPDX-License-Identifier: AGPL-3.0-only
//! 项目只保存根目录编号。同一路径可供多个项目使用，注册和关联在同一事务提交。
use crate::{Reader, catalog::register_in, writer::connect};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::Path};

#[derive(Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: i64,
    pub name: String,
    pub roots: BTreeSet<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<SavedPath>,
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
    /// 授权随项目保存在本机索引库，旧库默认关闭，设置备份不携带授权。
    pub fn mcp_projects(&self) -> Result<BTreeSet<i64>> {
        mcp_projects(&self.0)
    }

    pub fn projects(&self) -> Result<Projects> {
        load(&self.0)
    }
}

fn mcp_projects(db: &Connection) -> Result<BTreeSet<i64>> {
    // 旧版只存一个十进制编号。首次修改授权时在同一事务中迁移。
    let value: String = db.query_row(
        "SELECT COALESCE((SELECT value FROM meta WHERE key='mcp_projects'),
                         (SELECT '[' || value || ']' FROM meta WHERE key='mcp_project'), '[]')",
        [],
        |row| row.get(0),
    )?;
    Ok(serde_json::from_str(&value)?)
}

fn save_mcp_projects(db: &Connection, ids: &BTreeSet<i64>) -> Result<()> {
    db.execute("DELETE FROM meta WHERE key='mcp_project'", [])?;
    db.execute(
        "INSERT INTO meta(key,value) VALUES('mcp_projects',?1)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [serde_json::to_string(ids)?],
    )?;
    Ok(())
}

/// 在同一事务里检查所有项目，任一编号无效都保留原授权。
pub fn set_mcp_projects(dir: &Path, projects: &[i64]) -> Result<()> {
    let mut db = connect(&dir.join("main.db"), false)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let ids: BTreeSet<_> = projects.iter().copied().collect();
    if !ids.is_empty() {
        let data = load(&tx)?;
        ensure!(
            ids.is_subset(&data.items.iter().map(|p| p.id).collect()),
            "找不到项目"
        );
        // 旧版的默认项目是动态生成的，授权前须固定它的编号。
        data.persist(&tx)?;
    }
    save_mcp_projects(&tx, &ids)?;
    tx.commit()?;
    Ok(())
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
            missing: Vec::new(),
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

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPath {
    pub path: String,
    pub home: Option<String>,
    pub volume: Option<(String, String)>,
    pub excludes: Vec<String>,
}

pub struct Restore {
    pub active: Option<String>,
    pub items: Vec<RestoredProject>,
    pub now: i64,
}

pub struct RestoredProject {
    pub name: String,
    pub folders: Vec<(SavedPath, Option<Location>)>,
}

fn attach(
    tx: &rusqlite::Transaction<'_>,
    project: &mut Project,
    saved: SavedPath,
    folder: Location,
    now: i64,
) -> Result<()> {
    let existing: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM roots r JOIN volumes v ON r.volume_id=v.id WHERE v.uid=?1 AND r.rel_path=?2)",
        params![folder.uid, folder.relative], |r| r.get(0))?;
    let id = register_in(
        tx,
        &folder.uid,
        &folder.mount,
        &folder.relative,
        now,
        folder.kind,
    )?;
    if !existing && !saved.excludes.is_empty() {
        tx.execute(
            "UPDATE roots SET excludes=?1 WHERE id=?2",
            params![serde_json::to_string(&saved.excludes)?, id],
        )?;
    }
    project.roots.insert(id);
    Ok(())
}

// 同名项目合并。找不到的路径没有卷编号，不参加扫描和授权。
pub(crate) fn merge(tx: &rusqlite::Transaction<'_>, restore: Restore) -> Result<()> {
    let mut data = load(tx)?;
    let mut selected = data.active;
    for item in restore.items {
        let id = data
            .items
            .iter()
            .find(|p| p.name == item.name)
            .map(|p| p.id)
            .unwrap_or_else(|| data.create(item.name.clone()));
        if restore.active.as_ref() == Some(&item.name) {
            selected = Some(id);
        }
        let project = data.items.iter_mut().find(|p| p.id == id).unwrap();
        for (saved, folder) in item.folders {
            project.missing.retain(|entry| entry.path != saved.path);
            if let Some(folder) = folder {
                attach(tx, project, saved, folder, restore.now)?;
            } else {
                project.missing.push(saved);
            }
        }
    }
    data.active = selected.or(data.active);
    data.persist(tx)
}

pub enum Change {
    Resolve {
        project: i64,
        path: String,
        replacement: Option<Location>,
        now: i64,
    },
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
        Change::Resolve {
            project,
            path,
            replacement,
            now,
        } => {
            let item = data
                .items
                .iter_mut()
                .find(|p| p.id == project)
                .ok_or_else(|| anyhow::anyhow!("找不到项目"))?;
            let index = item
                .missing
                .iter()
                .position(|p| p.path == path)
                .ok_or_else(|| anyhow::anyhow!("待修正路径已变更"))?;
            let saved = item.missing.remove(index);
            if let Some(folder) = replacement {
                attach(&tx, item, saved, folder, now)?;
            }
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
            let mut allowed = mcp_projects(&tx)?;
            if allowed.remove(&id) {
                save_mcp_projects(&tx, &allowed)?;
            }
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

#[test]
fn single_mcp_grant_survives_upgrade_and_cannot_reappear_after_revocation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    drop(crate::Writer::create(path).unwrap());
    let db = connect(&path.join("main.db"), false).unwrap();
    db.execute("INSERT INTO meta VALUES ('mcp_project', '7')", [])
        .unwrap();
    assert_eq!(mcp_projects(&db).unwrap(), [7].into());
    set_mcp_projects(path, &[]).unwrap();
    assert!(mcp_projects(&db).unwrap().is_empty());
    assert_eq!(
        db.query_row(
            "SELECT COUNT(*) FROM meta WHERE key='mcp_project'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
}
