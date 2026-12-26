// SPDX-License-Identifier: AGPL-3.0-only
//! 主进程的外发配置与审计。文件夹身份包含卷、相对目录与添加时间，避免复用编号。
use crate::writer::connect;
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(PartialEq, Eq)]
pub struct Snapshot {
    pub config: Option<String>,
    pub grants: std::collections::BTreeMap<String, Grant>,
    pub roots: Vec<Rule>,
}

#[derive(PartialEq, Eq)]
pub struct Rule {
    pub id: i64,
    pub identity: String,
    pub mode: String,
}

fn read(db: &Connection) -> Result<Snapshot> {
    let config = db
        .query_row("SELECT value FROM meta WHERE key='egress'", [], |r| {
            r.get(0)
        })
        .optional()?;
    let mut stmt = db.prepare(
        "SELECT r.id,v.uid,r.rel_path,r.added_at,r.egress FROM roots r
         JOIN volumes v ON v.id=r.volume_id ORDER BY r.id",
    )?;
    let roots: Vec<Rule> = stmt
        .query_map([], |r| {
            let mut hash = blake3::Hasher::new();
            hash.update(r.get::<_, String>(1)?.as_bytes())
                .update(&[0])
                .update(r.get::<_, String>(2)?.as_bytes())
                .update(&[0])
                .update(&r.get::<_, i64>(3)?.to_le_bytes());
            Ok(Rule {
                id: r.get(0)?,
                identity: hash.finalize().to_hex().to_string(),
                mode: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let data: Option<String> = db
        .query_row(
            "SELECT value FROM meta WHERE key='embedding_grants'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let mut grants: std::collections::BTreeMap<String, Grant> = data
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_default();
    grants.retain(|identity, _| roots.iter().any(|root| &root.identity == identity));
    Ok(Snapshot {
        config,
        roots,
        grants,
    })
}

pub fn load(dir: &Path) -> Result<Snapshot> {
    let db = crate::Reader::open(dir)?;
    read(&db.0)
}

pub fn save(dir: &Path, config: &str, rules: &[Rule]) -> Result<()> {
    save_with_projects(dir, config, rules, None)
}

pub fn save_with_projects(
    dir: &Path,
    config: &str,
    rules: &[Rule],
    projects: Option<crate::projects::Restore>,
) -> Result<()> {
    let mut db = connect(&dir.join("main.db"), false)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(projects) = projects {
        crate::projects::merge(&tx, projects)?;
    }
    let current = read(&tx)?;
    for rule in rules {
        ensure!(
            current
                .roots
                .iter()
                .any(|r| r.id == rule.id && r.identity == rule.identity),
            "目录已变更"
        );
        tx.execute(
            "UPDATE roots SET egress=?1 WHERE id=?2",
            params![rule.mode, rule.id],
        )?;
    }
    tx.execute(
        "INSERT INTO meta(key,value) VALUES('egress',?1)
                ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [config],
    )?;
    tx.commit()?;
    Ok(())
}

#[derive(Deserialize, Serialize)]
pub struct FileCount {
    /// 仅保留文件夹编号和文件编号，不落盘真实路径。
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<usize>,
    pub chars: i64,
    pub pages: u32,
}

#[derive(Serialize)]
pub struct Record {
    pub task: Option<String>,
    pub id: i64,
    pub at: i64,
    pub purpose: String,
    pub endpoint: String,
    pub mode: String,
    pub files: Vec<FileCount>,
    pub chars: i64,
    pub ok: bool,
}

/// 确认期间可能更改了目录或策略。与检查同一事务预写失败记录，崩溃也可追溯。
pub fn begin(
    dir: &Path,
    expected: &Snapshot,
    purpose: &str,
    origin: &str,
    mode: &str,
    files: &[FileCount],
) -> Result<i64> {
    begin_task(dir, expected, purpose, origin, mode, files, None)
}

pub fn begin_task(
    dir: &Path,
    expected: &Snapshot,
    purpose: &str,
    origin: &str,
    mode: &str,
    files: &[FileCount],
    task: Option<&str>,
) -> Result<i64> {
    let mut db = connect(&dir.join("main.db"), false)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    ensure!(&read(&tx)? == expected, "外发设置已变更");
    let chars: i64 = files.iter().map(|f| f.chars).sum();
    // 旧库的 mode 只记录自动和手动触发。关闭档自动拦截时在文件明细中另记结果。
    let mut detail = serde_json::to_value(files)?;
    if let Some(task) = task {
        for file in detail.as_array_mut().unwrap() {
            file["task"] = task.into();
        }
    }
    let trigger = if mode == "off" {
        ensure!(
            purpose == "ocr" && files.len() == 1 && files[0].pages == 0 && chars == 0,
            "无效的拦截记录"
        );
        detail[0]["blocked"] = true.into();
        "auto"
    } else {
        mode
    };
    let id = tx.query_row(
        "INSERT INTO egress_log(at,purpose,endpoint,mode,files,chars,ok)
         VALUES(CAST(unixepoch('subsec')*1000 AS INTEGER),?1,?2,?3,?4,?5,0) RETURNING id",
        params![purpose, origin, trigger, detail.to_string(), chars],
        |r| r.get(0),
    )?;
    tx.commit()?;
    Ok(id)
}

pub fn success(dir: &Path, id: i64) -> Result<()> {
    let db = connect(&dir.join("main.db"), false)?;
    ensure!(
        db.execute("UPDATE egress_log SET ok=1 WHERE id=?1", [id])? == 1,
        "外发记录不存在"
    );
    Ok(())
}

pub fn list(dir: &Path, before: Option<i64>) -> Result<Vec<Record>> {
    let db = crate::Reader::open(dir)?;
    let mut stmt = db.0.prepare(
        "SELECT id,at,purpose,endpoint,
          CASE WHEN json_extract(files,'$[0].blocked') THEN 'off' ELSE mode END,files,chars,ok,json_extract(files,'$[0].task')
        FROM egress_log WHERE id<?1 ORDER BY id DESC LIMIT 50",
    )?;
    let mut rows = stmt.query([before.unwrap_or(i64::MAX)])?;
    let mut logs = Vec::new();
    while let Some(r) = rows.next()? {
        logs.push(Record {
            id: r.get(0)?,
            at: r.get(1)?,
            purpose: r.get(2)?,
            endpoint: r.get(3)?,
            mode: r.get(4)?,
            files: serde_json::from_str(&r.get::<_, String>(5)?)?,
            chars: r.get(6)?,
            ok: r.get(7)?,
            task: r.get(8)?,
        });
    }
    Ok(logs)
}

/// 主进程下发引擎标识。索引进程既不接触密钥，也不用解释地址和信任规则。
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Plan {
    pub embedded: Option<String>,
    pub image: Option<String>,
    pub pdf: Option<String>,
    pub whole: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Document {
    pub embedded: bool,
    pub engine: String,
    pub hash: [u8; 32],
    pub root: i64,
    pub identity: String,
    pub relative: String,
    pub pages: u32,
    /// None 表示将整份 PDF 交给选定的解析服务，单页的编号从零开始。
    pub page: Option<u32>,
}

/// 授权绑定文件夹身份和服务指纹，不能由普通设置保存接口写入。
#[derive(PartialEq, Eq, Clone, Serialize, Deserialize)]
pub struct Grant {
    pub model: String,
    pub paused: bool,
}

pub fn set_grant(
    dir: &Path,
    expected: &Snapshot,
    identity: &str,
    grant: Option<Grant>,
) -> Result<()> {
    let mut conn = connect(&dir.join("main.db"), false)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut current = read(&tx)?;
    ensure!(&current == expected, "外发设置已变更");
    let root = current
        .roots
        .iter()
        .find(|r| r.identity == identity)
        .ok_or_else(|| anyhow::anyhow!("目录已变更"))?;
    tx.execute(
        "UPDATE roots SET semantic=?1 WHERE id=?2",
        params![grant.is_some(), root.id],
    )?;
    if let Some(grant) = grant {
        current.grants.insert(identity.into(), grant);
    } else {
        current.grants.remove(identity);
    }
    tx.execute(
        "INSERT INTO meta(key,value) VALUES('embedding_grants',?1)
      ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [serde_json::to_string(&current.grants)?],
    )?;
    tx.commit()?;
    Ok(())
}
