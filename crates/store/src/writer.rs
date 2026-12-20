// SPDX-License-Identifier: AGPL-3.0-only
//! 原文、变更序号和删除记录始终在同一事务中提交。
use super::Input;
use anyhow::{Result, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use std::{fs, path::Path};
use text::{MAX_TEXT_BYTES, NORM_VERSION};

fn prepare_dir(dir: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(dir)?;
    Ok(())
}

pub(crate) fn connect(path: &Path, create: bool) -> Result<Connection> {
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if create {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let db = Connection::open_with_flags(path, flags)?;
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")?;
    Ok(db)
}

/// 只在启用语义功能时建立向量库。
pub fn initialize_vectors(dir: &Path) -> Result<()> {
    prepare_dir(dir)?;
    let mut db = connect(&dir.join("vectors.db"), true)?;
    let tx = db.transaction()?;
    tx.execute_batch(include_str!("vectors.sql"))?;
    tx.commit()?;
    Ok(())
}

pub struct Writer {
    db: Connection,
    // 系统在进程被杀后自动释放。保护范围覆盖 SQLite 提交和随后写入的 Tantivy 批次。
    _lock: fs::File,
}

impl Writer {
    pub fn create(dir: &Path) -> Result<Self> {
        prepare_dir(dir)?;
        fs::File::create_new(dir.join("main.db"))?;
        Self::open(dir)
    }

    /// 打开已有库。允许首次建表期间被中断留下的空文件，拒绝接管无关的数据库。
    pub fn open(dir: &Path) -> Result<Self> {
        let lock = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(".writer.lock"))?;
        lock.try_lock()
            .map_err(|_| anyhow::anyhow!("已有索引进程在写入"))?;
        let mut db = connect(&dir.join("main.db"), false)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let empty: bool = tx.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table')",
            [],
            |r| r.get(0),
        )?;
        let schema = if empty {
            1
        } else {
            let schema = super::schema_version(&tx)?;
            let norm: String =
                tx.query_row("SELECT value FROM meta WHERE key='norm_version'", [], |r| {
                    r.get(0)
                })?;
            ensure!(norm == NORM_VERSION.to_string(), "原文库规范版本不一致");
            schema
        };
        // 新库与升级使用同一组建表和迁移语句。
        tx.execute_batch(include_str!("schema.sql"))?;
        if empty {
            tx.execute(
                "INSERT INTO meta VALUES ('schema_version','1'),('commit_seq','0'),('norm_version',?1)",
                [NORM_VERSION.to_string()],
            )?;
        }
        if schema == 1 {
            tx.execute_batch(include_str!("migrate_v2.sql"))?;
        }
        tx.commit()?;
        Ok(Self { db, _lock: lock })
    }

    /// 仅在索引进程启动时调用，保留之前已经消耗的尝试次数。
    pub fn reset_interrupted(&mut self) -> Result<usize> {
        Ok(self.db.execute(
            "UPDATE files SET status='pending' WHERE status='parsing'",
            [],
        )?)
    }

    /// 每张图开始前读取当前开关，长文档识别期间用户仍可关闭。
    pub fn embedded_enabled(&self, root: i64) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM meta WHERE key='embedded:'||?1)")?
            .query_row([root], |r| r.get(0))?)
    }

    pub fn transaction<T>(&mut self, apply: impl FnOnce(&mut Batch<'_>) -> Result<T>) -> Result<T> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let value: String =
            tx.query_row("SELECT value FROM meta WHERE key='commit_seq'", [], |r| {
                r.get(0)
            })?;
        let initial: i64 = value.parse()?;
        ensure!(initial >= 0, "原文库序号异常");
        let mut batch = Batch {
            db: &tx,
            seq: initial,
        };
        let result = apply(&mut batch)?;
        if batch.seq != initial {
            tx.execute(
                "UPDATE meta SET value=?1 WHERE key='commit_seq'",
                [batch.seq.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(result)
    }
}

pub struct Batch<'a> {
    pub(crate) db: &'a Connection,
    seq: i64,
}

impl Batch<'_> {
    pub fn put(&mut self, input: Input<'_>) -> Result<i64> {
        self.put_with_flags(input, 0)
    }

    pub fn put_with_flags(&mut self, input: Input<'_>, flags: u32) -> Result<i64> {
        let doc = input.document;
        ensure!(doc.text.len() <= MAX_TEXT_BYTES, "文本超限");
        let positions = rmp_serde::to_vec(&(doc.spans, doc.sheet_names))?;
        let next = self
            .seq
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("序号溢出"))?;
        // 用新增时的序号作为主键，保证删除最大编号后也不复用旧编号。
        let changed: Option<i64> = self.db.prepare_cached(
            "INSERT INTO texts(id,content_hash,parser,parser_version,char_len,body,spans,flags,seq)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?1)
             ON CONFLICT(content_hash,parser) DO UPDATE SET
               parser_version=excluded.parser_version, char_len=excluded.char_len,
               body=excluded.body, spans=excluded.spans, flags=excluded.flags, seq=excluded.seq
             WHERE texts.parser_version<>excluded.parser_version OR texts.body<>excluded.body
                OR texts.spans<>excluded.spans OR texts.flags<>excluded.flags
             RETURNING id"
        )?.query_row(params![
            next, input.hash.as_slice(), input.parser, input.version, u32::try_from(doc.text.chars().count())?,
            zstd::bulk::compress(doc.text.as_bytes(), 3)?, zstd::bulk::compress(&positions, 3)?, flags | u32::from(doc.partial)
        ], |r| r.get(0)).optional()?;
        if let Some(id) = changed {
            self.seq = next;
            return Ok(id);
        }
        Ok(self
            .db
            .prepare_cached("SELECT id FROM texts WHERE content_hash=?1 AND parser=?2")?
            .query_row(params![input.hash.as_slice(), input.parser], |r| r.get(0))?)
    }

    /// 只刷新本次重建独占的正文。即使新旧正文相同也要让检索索引重新收录。
    pub fn reset_content(
        &mut self,
        hash: &[u8; 32],
        roots: &std::collections::BTreeSet<i64>,
    ) -> Result<()> {
        let mut stmt = self.db.prepare_cached(
            "SELECT DISTINCT f.root_id FROM texts t JOIN files f ON f.text_id=t.id WHERE t.content_hash=?1")?;
        for id in stmt.query_map([hash.as_slice()], |r| r.get::<_, i64>(0))? {
            if !roots.contains(&id?) {
                return Ok(());
            }
        }
        self.db
            .prepare_cached("DELETE FROM ocr_pages WHERE content_hash=?1")?
            .execute([hash.as_slice()])?;
        let ids = self
            .db
            .prepare_cached("SELECT id FROM texts WHERE content_hash=?1")?
            .query_map([hash.as_slice()], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in ids {
            self.seq = self
                .seq
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("序号溢出"))?;
            self.db
                .prepare_cached("UPDATE texts SET seq=?1 WHERE id=?2")?
                .execute(params![self.seq, id])?;
        }
        Ok(())
    }

    pub fn delete(&mut self, id: i64) -> Result<bool> {
        let next = self
            .seq
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("序号溢出"))?;
        if self.db.execute("DELETE FROM texts WHERE id=?1", [id])? == 0 {
            return Ok(false);
        }
        self.db
            .prepare_cached("DELETE FROM meta WHERE key='pictures:'||?1")?
            .execute([id])?;
        self.db.execute(
            "INSERT INTO tombstones(text_id,seq) VALUES (?1,?2)",
            params![id, next],
        )?;
        self.seq = next;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Reader;

    fn version_one(dir: &Path) -> Result<Connection> {
        let db = connect(&dir.join("main.db"), true)?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute(
            "INSERT INTO meta VALUES ('schema_version','1'),('commit_seq','19'),('norm_version',?1)",
            [NORM_VERSION.to_string()],
        )?;
        db.execute_batch(
            "INSERT INTO volumes VALUES (1,'test','internal','测试',NULL,1);
             INSERT INTO roots(id,volume_id,rel_path,added_at) VALUES(1,1,'docs',1);
             INSERT INTO files(id,root_id,rel_path,name,ext,size,mtime,ctime,status,reason,attempts)
             VALUES (7,1,'a.pdf','a.pdf','pdf',100,1,1,'failed','password',2);",
        )?;
        Ok(db)
    }

    #[test]
    fn upgrade_preserves_snapshot_and_cascades_nested_members() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        drop(version_one(dir)?);
        let before = Reader::open(dir)?;
        assert_eq!(crate::schema_version(&before.0)?, 1);
        let writer = Writer::open(dir)?;
        let db = &writer.db;
        assert_eq!(crate::schema_version(db)?, 2);
        assert_eq!(crate::schema_version(&before.0)?, 1);
        assert_eq!(before.files()?[0].id, 7);
        let after = Reader::open(dir)?;
        assert_eq!(after.sequence()?, 19);
        let files = after.files()?;
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].id, 7);
        assert_eq!(files[0].reason.as_deref(), Some("password"));
        assert_eq!(files[0].attempts, 2);
        let flags: (i64, Option<i64>) = db.query_row(
            "SELECT archives,container_id FROM roots JOIN files ON roots.id=files.root_id",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(flags, (0, None));
        assert!(db.execute("UPDATE roots SET archives=2", []).is_err());
        db.execute_batch(
            "INSERT INTO files(id,root_id,rel_path,name,ext,size,mtime,ctime,status,container_id)
             VALUES (8,1,'x.zip','x.zip','zip',123,1,1,'ok',NULL),
                    (9,1,'x.zip/y.zip','y.zip','zip',64,1,1,'ok',8),
                    (10,1,'x.zip/y.zip/z.txt','z.txt','txt',4,1,1,'ok',9);",
        )?;
        let plan: String = db.query_row(
            "EXPLAIN QUERY PLAN SELECT id FROM files WHERE container_id=8",
            [],
            |r| r.get(3),
        )?;
        assert!(plan.contains("files_container"));
        assert!(
            db.execute("UPDATE files SET container_id=99 WHERE id=10", [])
                .is_err()
        );
        db.execute("DELETE FROM files WHERE id=8", [])?;
        assert_eq!(Reader::open(dir)?.files()?.len(), 1);
        drop(writer);
        assert_eq!(crate::schema_version(&Writer::open(dir)?.db)?, 2);
        Ok(())
    }

    #[test]
    fn failed_upgrade_rolls_back_columns_and_index_then_retries() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let db = version_one(dir)?;
        db.execute_batch(
            "CREATE TRIGGER interrupt BEFORE UPDATE OF value ON meta
             WHEN OLD.key='schema_version' BEGIN SELECT RAISE(ABORT,'模拟中断'); END;",
        )?;
        assert!(Writer::open(dir).is_err());
        assert_eq!(crate::schema_version(&db)?, 1);
        assert_eq!(Reader::open(dir)?.files()?.len(), 1);
        let remaining: i64 = db.query_row(
            "SELECT (SELECT count(*) FROM pragma_table_info('files') WHERE name='container_id')
                  + (SELECT count(*) FROM pragma_table_info('roots') WHERE name='archives')
                  + (SELECT count(*) FROM sqlite_schema WHERE name='files_container')",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(remaining, 0);
        db.execute_batch("DROP TRIGGER interrupt;")?;
        assert_eq!(crate::schema_version(&Writer::open(dir)?.db)?, 2);
        Ok(())
    }

    #[test]
    fn tables_constraints_and_interrupted_queue() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let mut writer = Writer::create(dir)?;
        assert!(Writer::open(dir).is_err());
        let db = &writer.db;
        let count: i64 = db.query_row(
            "SELECT count(*) FROM pragma_table_list WHERE schema='main' AND strict=1",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(count, 8);
        assert_eq!(
            db.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))?,
            "wal"
        );
        assert!(
            db.execute(
                "INSERT INTO roots(volume_id,rel_path,added_at) VALUES(90,'',1)",
                []
            )
            .is_err()
        );
        db.execute_batch(
            "INSERT INTO volumes VALUES (1,'test','internal','测试',NULL,1);
             INSERT INTO roots(id,volume_id,rel_path,added_at) VALUES(1,1,'docs',1);
             INSERT INTO files(id,root_id,rel_path,name,ext,size,mtime,ctime,status,attempts)
             VALUES (1,1,'a.pdf','a.pdf','pdf',100,1,1,'parsing',1),
                    (2,1,'b.pdf','b.pdf','pdf',200,1,1,'failed',2);",
        )?;
        assert!(db.execute("UPDATE files SET status='invalid'", []).is_err());
        assert_eq!(writer.reset_interrupted()?, 1);
        assert_eq!(writer.reset_interrupted()?, 0);
        let actual: Vec<(String, i64)> = writer
            .db
            .prepare("SELECT status,attempts FROM files ORDER BY id")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(actual, [("pending".into(), 1), ("failed".into(), 2)]);
        assert_eq!(writer.db.execute("DELETE FROM roots", [])?, 1);
        assert_eq!(
            writer
                .db
                .query_row("SELECT count(*) FROM files", [], |r| r.get::<_, i64>(0))?,
            0
        );
        assert!(!dir.join("vectors.db").exists());
        initialize_vectors(dir)?;
        initialize_vectors(dir)?;
        let vectors = connect(&dir.join("vectors.db"), false)?;
        vectors.execute_batch(
            "INSERT INTO chunks VALUES(1,1,0,0,3,'');
            INSERT INTO vectors VALUES(1,'test',X'01'); DELETE FROM chunks;",
        )?;
        assert_eq!(
            vectors.query_row("SELECT count(*) FROM vectors", [], |r| r.get::<_, i64>(0))?,
            0
        );
        Ok(())
    }

    #[test]
    fn rollback_snapshot_and_monotonic_sequence() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let mut writer = Writer::create(dir)?;
        let first = writer.transaction(|batch| batch.put(Input::plain("第一条")))?;
        let before = Reader::open(dir)?;
        let failed: Result<()> = writer.transaction(|batch| {
            batch.delete(first)?;
            batch.put(Input::plain("不能出现"))?;
            anyhow::bail!("中止提交")
        });
        assert!(failed.is_err());
        let after = Reader::open(dir)?;
        assert_eq!(after.sequence()?, 1);
        assert_eq!(after.body(first)?, "第一条");
        assert!(after.changes(1)?.is_empty());
        let second = writer.transaction(|batch| {
            assert_eq!(batch.put(Input::plain("第一条"))?, first);
            assert!(batch.delete(first)?);
            assert!(!batch.delete(first)?);
            batch.put(Input::plain("新内容"))
        })?;
        assert_eq!(before.body(first)?, "第一条");
        assert_eq!(before.sequence()?, 1);
        assert_eq!(second, 3);
        let current = Reader::open(dir)?;
        assert_eq!(current.sequence()?, 3);
        assert_eq!(current.changes(1)?, [(second, false), (first, true)]);
        assert!(current.body(first).is_err());
        Ok(())
    }

    #[test]
    fn resumes_interrupted_creation_but_rejects_foreign_schema() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        assert!(Writer::open(dir).is_err());
        fs::File::create_new(dir.join("main.db"))?;
        let writer = Writer::open(dir)?;
        assert_eq!(Reader::open(dir)?.sequence()?, 0);
        writer
            .db
            .execute("UPDATE meta SET value='99' WHERE key='schema_version'", [])?;
        drop(writer);
        assert!(Reader::open(dir).is_err());
        assert!(Writer::open(dir).is_err());
        Ok(())
    }
}
