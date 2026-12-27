// SPDX-License-Identifier: AGPL-3.0-only
//! 体检的数据库连接只读。修复仅由持有索引进程写锁的调用方触发。
use crate::{Writer, ocr::PictureLink};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Library {
    Main,
    User,
    Vectors,
}

impl Library {
    fn name(self) -> &'static str {
        match self {
            Self::Main => "main.db",
            Self::User => "user.db",
            Self::Vectors => "vectors.db",
        }
    }
    fn table(self) -> &'static str {
        match self {
            Self::Main => "texts",
            Self::User => "searches",
            Self::Vectors => "chunks",
        }
    }
}

#[derive(Default)]
pub struct Storage {
    pub broken: Vec<Library>,
    pub orphan: (i64, i64),
    pub cache: (i64, i64),
    pub cache_scan: Duration,
    pub stuck: i64,
    pub free: (i64, i64),
    pub vacuum_space: i64,
}

fn open(path: &Path) -> Result<Connection> {
    ensure!(path.symlink_metadata()?.is_file(), "数据库路径异常");
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; BEGIN DEFERRED")?;
    Ok(db)
}

fn open_cancellable(path: &Path, stop: &Arc<AtomicBool>) -> Result<Connection> {
    ensure!(!stop.load(Ordering::Relaxed), "已停止体检");
    let mut db = open(path)?;
    let stop = stop.clone();
    db.progress_handler(10_000, Some(move || stop.load(Ordering::Relaxed)))?;
    Ok(db)
}

fn valid(db: &Connection, kind: Library) -> Result<bool> {
    let ok: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    Ok(ok == "ok"
        && !db.prepare("PRAGMA foreign_key_check")?.exists([])?
        && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?1)",
            [kind.table()],
            |r| r.get::<_, bool>(0),
        )?)
}

fn damaged(path: &Path, kind: Library, stop: &Arc<AtomicBool>) -> Result<bool> {
    let db = open_cancellable(path, stop)?;
    match valid(&db, kind) {
        Ok(v) => Ok(!v),
        Err(e)
            if e.downcast_ref::<rusqlite::Error>().is_some_and(|err| {
                matches!(
                    err.sqlite_error_code(),
                    Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
                )
            }) =>
        {
            Ok(true)
        }
        Err(e) => Err(e),
    }
}

fn fragmentation(db: &Connection) -> Result<(i64, i64)> {
    let (pages,free,size):(i64,i64,i64) = db.query_row(
        "SELECT page_count,freelist_count,page_size FROM pragma_page_count,pragma_freelist_count,pragma_page_size",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    Ok(if free * 4 > pages {
        (free * size, pages * size)
    } else {
        (0, 0)
    })
}

const ORPHAN: &str = "NOT EXISTS (SELECT 1 FROM files f WHERE f.text_id=texts.id)";
const STUCK: &str = "(status='parsing' AND ?1) OR (status='failed' AND attempts>=3)";

// seq 位于两个大字段之后。直接按正文主键逐块读取会反复遍历溢出页。
// 从覆盖索引一次取齐版本号，检查和清理各自在当前事务里建立快照。
const VERSIONS: &str = "WITH versions AS MATERIALIZED (
    SELECT id, ':' || seq AS suffix FROM corpus.texts INDEXED BY texts_seq
)";
const STALE_VECTOR: &str = "model IN (SELECT value FROM json_each(?1))
    OR NOT EXISTS (
        SELECT 1 FROM chunks c JOIN versions t ON c.text_id=t.id
        WHERE c.id=vectors.chunk_id AND substr(vectors.model,-length(t.suffix))=t.suffix
    )";
const EMPTY_CHUNK: &str = "NOT EXISTS(SELECT 1 FROM vectors v WHERE v.chunk_id=chunks.id)";

fn stale_ocr(db: &Connection, missing: &impl Fn(&str) -> bool) -> Result<Vec<(i64, i64)>> {
    // 内嵌图片按图片摘要复用，多份文档可以引用同一张图。
    let mut linked = HashSet::new();
    let mut links = db.prepare("SELECT m.value FROM meta m JOIN texts t ON m.key='pictures:'||t.id WHERE m.key LIKE 'pictures:%'")?;
    for row in links.query_map([], |r| r.get::<_, String>(0))? {
        for link in serde_json::from_str::<Vec<PictureLink>>(&row?)? {
            linked.insert((link.hash, link.engine));
        }
    }
    let mut stale = Vec::new();
    let mut stmt = db.prepare(
        "SELECT rowid,content_hash,engine,length(result) FROM ocr_pages o
        WHERE NOT EXISTS(SELECT 1 FROM texts t WHERE t.content_hash=o.content_hash) OR engine LIKE 'custom-%'",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let hash: Vec<u8> = row.get(1)?;
        let engine: String = row.get(2)?;
        if engine.starts_with("custom-")
            && !missing(&engine)
            && db.query_row(
                "SELECT EXISTS(SELECT 1 FROM texts WHERE content_hash=?1)",
                [&hash],
                |r| r.get::<_, bool>(0),
            )?
        {
            continue;
        }
        if <[u8; 32]>::try_from(hash)
            .ok()
            .is_none_or(|h| !linked.contains(&(h, engine)))
        {
            stale.push((row.get(0)?, row.get(3)?));
        }
    }
    Ok(stale)
}

// 模型键包含正文序号。将失效的键一次传入，省去对每个版本单独扫描向量表。
fn removed_keys_json(db: &Connection, missing: &impl Fn(&str) -> bool) -> Result<String> {
    let mut stmt = db.prepare("SELECT DISTINCT model FROM vectors WHERE model LIKE 'local:%'")?;
    let mut keys = Vec::new();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let key = row.get_ref(0)?.as_str()?;
        if missing(key) {
            keys.push(key.to_owned());
        }
    }
    Ok(serde_json::to_string(&keys)?)
}

pub fn inspect(
    dir: &Path,
    stop: &Arc<AtomicBool>,
    writer_idle: bool,
    missing: &impl Fn(&str) -> bool,
) -> Result<Storage> {
    let mut result = Storage::default();
    for kind in [Library::Main, Library::User, Library::Vectors] {
        ensure!(!stop.load(Ordering::Relaxed), "已停止体检");
        let path = dir.join(kind.name());
        if !path.try_exists()? {
            continue;
        }
        if damaged(&path, kind, stop)? {
            result.broken.push(kind);
            continue;
        }
        let db = open(&path)?;
        let (free, space) = fragmentation(&db)?;
        if free > 0 {
            result.free.0 += 1;
            result.free.1 += free;
            result.vacuum_space = result.vacuum_space.max(space);
        }
    }
    if result.broken.contains(&Library::Main) || !dir.join("main.db").exists() {
        return Ok(result);
    }
    let db = open_cancellable(&dir.join("main.db"), stop)?;
    result.orphan = db.query_row(
        &format!(
            "SELECT count(*),coalesce(sum(length(body)+length(spans)),0) FROM texts WHERE {ORPHAN}"
        ),
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    result.stuck = db.query_row(
        &format!("SELECT count(*) FROM files WHERE {STUCK}"),
        [writer_idle],
        |r| r.get(0),
    )?;
    let start = Instant::now();
    let pages = stale_ocr(&db, missing)?;
    result.cache = (pages.len() as i64, pages.iter().map(|p| p.1).sum());
    if dir.join("vectors.db").is_file() && !result.broken.contains(&Library::Vectors) {
        let db = open_cancellable(&dir.join("vectors.db"), stop)?;
        db.execute(
            "ATTACH DATABASE ?1 AS corpus",
            [dir.join("main.db")
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("目录编码异常"))?],
        )?;
        let (count, bytes): (i64, i64) = db.query_row(
            &format!(
                "{VERSIONS} SELECT count(*),coalesce(sum(length(v)),0)
                      FROM vectors WHERE {STALE_VECTOR}"
            ),
            [removed_keys_json(&db, missing)?],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let fragments: i64 = db.query_row(
            &format!("SELECT count(*) FROM chunks WHERE {EMPTY_CHUNK}"),
            [],
            |r| r.get(0),
        )?;
        result.cache.0 += count + fragments;
        result.cache.1 += bytes;
    }
    result.cache_scan = start.elapsed();
    Ok(result)
}

impl Writer {
    pub fn clean_orphans(&mut self) -> Result<()> {
        self.transaction(|batch| {
            let ids = batch
                .db
                .prepare(&format!("SELECT id FROM texts WHERE {ORPHAN}"))?
                .query_map([], |r| r.get::<_, i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for id in ids {
                batch.delete(id)?;
            }
            Ok(())
        })
    }

    pub fn reset_stuck(&mut self) -> Result<()> {
        self.db.execute(
            &format!("UPDATE files SET status='pending', attempts=0, reason=NULL WHERE {STUCK}"),
            [true],
        )?;
        Ok(())
    }

    pub fn clean_cache(&mut self, dir: &Path, missing: &impl Fn(&str) -> bool) -> Result<()> {
        self.transaction(|batch| {
            for (id, _) in stale_ocr(batch.db, missing)? {
                batch
                    .db
                    .execute("DELETE FROM ocr_pages WHERE rowid=?1", [id])?;
            }
            Ok(())
        })?;
        if dir.join("vectors.db").is_file() {
            let mut db = crate::writer::connect(&dir.join("vectors.db"), false)?;
            db.execute(
                "ATTACH DATABASE ?1 AS corpus",
                [dir.join("main.db")
                    .to_str()
                    .ok_or_else(|| anyhow::anyhow!("目录编码异常"))?],
            )?;
            let tx = db.transaction()?;
            tx.execute(
                &format!("{VERSIONS} DELETE FROM vectors WHERE {STALE_VECTOR}"),
                [removed_keys_json(&tx, missing)?],
            )?;
            tx.execute(&format!("DELETE FROM chunks WHERE {EMPTY_CHUNK}"), [])?;
            tx.commit()?;
        }
        Ok(())
    }

    pub fn compact(&mut self, dir: &Path) -> Result<()> {
        for kind in [Library::Main, Library::User, Library::Vectors] {
            let path = dir.join(kind.name());
            if !path.is_file() {
                continue;
            }
            let db = crate::writer::connect(&path, false)?;
            let (free, space) = fragmentation(&db)?;
            if free > 0 {
                ensure!(
                    fs4::available_space(dir)? >= space as u64,
                    "整理数据库还需要更多可用空间"
                );
                db.execute_batch("VACUUM")?;
            }
        }
        Ok(())
    }
}

fn latest_backup(dir: &Path) -> Result<PathBuf> {
    let mut files = Vec::new();
    for item in fs::read_dir(dir)? {
        let item = item?;
        if item.file_type()?.is_file()
            && item
                .file_name()
                .to_string_lossy()
                .starts_with("user.db.bak-")
            && !["-wal", "-shm", "-journal"]
                .iter()
                .any(|suffix| item.file_name().to_string_lossy().ends_with(suffix))
        {
            files.push((item.metadata()?.modified()?, item.path()));
        }
    }
    files.sort_unstable();
    files
        .into_iter()
        .rev()
        .map(|(_, path)| path)
        .find(|path| {
            open(path)
                .and_then(|db| valid(&db, Library::User))
                .unwrap_or(false)
        })
        .ok_or_else(|| anyhow::anyhow!("缺少有效的个人库备份"))
}

pub fn has_backup(dir: &Path) -> bool {
    latest_backup(dir).is_ok()
}

fn recover_catalog(dir: &Path, db: &mut Connection) -> Result<()> {
    let old = dir.join("main.db");
    db.execute(
        "ATTACH DATABASE ?1 AS damaged",
        [old.to_str()
            .ok_or_else(|| anyhow::anyhow!("数据目录编码异常"))?],
    )?;
    let tx = db.transaction()?;
    tx.execute("INSERT INTO volumes SELECT * FROM damaged.volumes", [])?;
    tx.execute("INSERT INTO roots(id,volume_id,rel_path,excludes,egress,local_ocr,semantic,added_at)
        SELECT id,volume_id,rel_path,excludes,egress,local_ocr,semantic,added_at FROM damaged.roots",[])?;
    let _ = tx.execute(
        "UPDATE roots SET archives=(SELECT archives FROM damaged.roots d WHERE d.id=roots.id)",
        [],
    );
    tx.execute(
        "INSERT INTO meta SELECT key,value FROM damaged.meta WHERE key='projects'",
        [],
    )?;
    tx.commit()?;
    Ok(())
}

/// 先在隔离目录备好替换文件。损坏库、日志和关联索引完整留存，原文件不参与移动。
pub fn replace_damaged(dir: &Path, kind: Library, confirm_main: bool) -> Result<()> {
    ensure!(
        kind != Library::Main || confirm_main,
        "重建原文库需要单独确认"
    );
    let _lock = crate::writer::lock_writer(dir)?;
    let name = kind.name();
    ensure!(
        damaged(&dir.join(name), kind, &Arc::default())?,
        "该库无需替换"
    );
    let stage = tempfile::Builder::new()
        .prefix(".repair-")
        .tempdir_in(dir)?;
    let replacement = stage.path().join(name);
    match kind {
        Library::User => {
            let db = open(&latest_backup(dir)?)?;
            db.backup(
                rusqlite::MAIN_DB,
                &replacement,
                rusqlite::backup::NO_PROGRESS,
            )?;
        }
        Library::Vectors => crate::initialize_vectors(stage.path())?,
        Library::Main => {
            let mut writer = Writer::create(stage.path())?;
            // 严重损坏时保留旧库供人工恢复，重建空库后由用户重新添加目录。
            let _ = recover_catalog(dir, &mut writer.db);
        }
    }
    ensure!(valid(&open(&replacement)?, kind)?, "替换数据库校验失败");
    let archive = tempfile::Builder::new()
        .prefix("damaged-")
        .tempdir_in(dir)?
        .keep();
    let mut names = vec![name];
    if kind == Library::Main {
        names.extend([
            "vectors.db",
            "index",
            "index-next",
            "index-alt",
            "index.current",
        ]);
    }
    let mut moved = Vec::new();
    let result = (|| -> Result<()> {
        for item in names {
            for suffix in if item.ends_with(".db") {
                &["", "-wal", "-shm", "-journal"][..]
            } else {
                &[""][..]
            } {
                let part = format!("{item}{suffix}");
                let src = dir.join(&part);
                if !src.try_exists()? {
                    continue;
                }
                ensure!(!src.symlink_metadata()?.is_symlink(), "拒绝移动符号链接");
                let dst = archive.join(&part);
                fs::rename(&src, &dst)?;
                moved.push((src, dst));
            }
        }
        fs::rename(replacement, dir.join(name))?;
        Ok(())
    })();
    if result.is_err() {
        for (src, dst) in moved.into_iter().rev() {
            if !src.try_exists()? {
                fs::rename(dst, src)?;
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_counts_each_invalid_vector_once_and_preserves_shared_chunks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        crate::create(path, [crate::Input::plain("甲"), crate::Input::plain("乙")])?;
        crate::initialize_vectors(path)?;
        let db = Connection::open(path.join("vectors.db"))?;
        db.execute_batch(
            "INSERT INTO chunks VALUES
                (1,1,0,0,3,''),(2,2,0,0,3,''),(3,99,0,0,3,''),(4,1,1,3,6,'');
             INSERT INTO vectors VALUES
                (1,'remote:1',zeroblob(1)), (2,'local:keep:2',zeroblob(2)),
                (1,'remote:11',zeroblob(4)), (1,'local:gone:11',zeroblob(8)),
                (1,'local:gone:1',zeroblob(16)), (2,'local:gone:2',zeroblob(32)),
                (3,'remote:99',zeroblob(64));",
        )?;
        let missing = |key: &str| key.starts_with("local:gone:");
        let check = || inspect(path, &Arc::default(), true, &missing);
        // 五个失效向量及一个空分块。其中一个向量同时属于旧版本和已移除模型。
        assert_eq!(check()?.cache, (6, 124));
        let mut writer = Writer::open(path)?;
        writer.clean_cache(path, &missing)?;
        assert_eq!(check()?.cache, (0, 0));
        let kept: (i64, i64, i64) = db.query_row(
            "SELECT (SELECT count(*) FROM chunks),count(*),sum(length(v)) FROM vectors",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(kept, (2, 2, 3));
        Ok(())
    }

    #[test]
    fn vector_check_can_stop_after_model_lookup_starts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        crate::create(path, [crate::Input::plain("分块样本")])?;
        crate::initialize_vectors(path)?;
        let db = Connection::open(path.join("vectors.db"))?;
        db.execute_batch(
            "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<4096)
             INSERT INTO chunks SELECT i,1,i-1,0,3,'' FROM n;
             INSERT INTO vectors SELECT id,'local:keep:1',zeroblob(4) FROM chunks;",
        )?;
        let stop = Arc::new(AtomicBool::new(false));
        let result = inspect(path, &stop, true, &|_| {
            stop.store(true, Ordering::Relaxed);
            false
        });
        assert!(stop.load(Ordering::Relaxed));
        let err = result.err().expect("核对向量时应响应取消");
        assert_eq!(
            err.downcast_ref::<rusqlite::Error>()
                .and_then(|e| e.sqlite_error_code()),
            Some(rusqlite::ErrorCode::OperationInterrupted)
        );
        assert_eq!(
            inspect(path, &Arc::default(), true, &|_| false)?.cache,
            (0, 0)
        );
        Ok(())
    }

    #[test]
    fn vector_checks_read_versions_from_the_covering_index() -> Result<()> {
        // 检查查询计划，防止大正文随每个分块被反复读取。耗时随测试机变化。
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("vectors.sql"))?;
        db.execute_batch(
            "ATTACH DATABASE ':memory:' AS corpus;
             CREATE TABLE corpus.texts(id INTEGER PRIMARY KEY,body BLOB,spans BLOB,seq INTEGER);
             CREATE INDEX corpus.texts_seq ON texts(seq);",
        )?;
        for action in ["SELECT count(*),sum(length(v))", "DELETE"] {
            let mut stmt = db.prepare(&format!(
                "EXPLAIN QUERY PLAN {VERSIONS} {action} FROM vectors WHERE {STALE_VECTOR}"
            ))?;
            let plan = stmt
                .query_map(["[]"], |r| r.get::<_, String>(3))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            assert!(
                plan.iter().any(|s| s.contains("COVERING INDEX texts_seq")),
                "{plan:?}"
            );
            assert!(
                plan.iter().any(|s| s.contains("MATERIALIZE versions")),
                "{plan:?}"
            );
        }
        Ok(())
    }
}
