// SPDX-License-Identifier: AGPL-3.0-only
//! 旧版本逐级升级。每次提交同时保存改写的行和进度，最后一步再提升版本号。
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use text::NORM_VERSION;

type Rewrite = fn(&Transaction<'_>, i64, usize) -> Result<Option<i64>>;

pub(super) struct Migration {
    from: u32,
    rewrite: Option<Rewrite>,
    finish: &'static str,
}

pub(super) const MAIN: &[Migration] = &[Migration {
    from: 1,
    rewrite: None,
    finish: include_str!("migrate_v2.sql"),
}];

const USER: &[&str] = &[include_str!("user.sql"), include_str!("user_v2.sql")];

pub(super) fn upgrade_user(db: &Connection, version: i64) -> Result<()> {
    let start = usize::try_from(version)?;
    ensure!(start <= USER.len(), "检索库版本较新");
    for (from, sql) in USER.iter().enumerate().skip(start) {
        // 每份脚本已包含事务和 user_version。
        db.execute_batch(sql)?;
        let actual: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        ensure!(actual == from as i64 + 1, "个人库迁移版本有误");
    }
    Ok(())
}

pub(super) fn upgrade(db: &mut Connection, steps: &[Migration]) -> Result<()> {
    let mut tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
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
    let mut version = schema;
    for (i, step) in steps.iter().enumerate() {
        ensure!(step.from == i as u32 + 1, "迁移顺序有误");
        if version > step.from {
            continue;
        }
        ensure!(step.from == version, "缺少迁移步骤");
        if let Some(rewrite) = step.rewrite {
            let saved: Option<String> = tx
                .query_row("SELECT value FROM meta WHERE key='migration'", [], |r| {
                    r.get(0)
                })
                .optional()?;
            let mut after = 0;
            if let Some(saved) = saved {
                let (from, id): (u32, i64) = serde_json::from_str(&saved)?;
                ensure!(from == version && id > 0, "迁移断点异常");
                after = id;
            }
            while let Some(last) = rewrite(&tx, after, 500)? {
                ensure!(last > after, "迁移没有前进");
                tx.execute(
                    "INSERT OR REPLACE INTO meta VALUES ('migration',?1)",
                    [serde_json::to_string(&(version, last))?],
                )?;
                tx.commit()?;
                tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                after = last;
            }
            tx.execute("DELETE FROM meta WHERE key='migration'", [])?;
        }
        tx.execute_batch(step.finish)?;
        version += 1;
        ensure!(crate::schema_version(&tx)? == version, "原文库迁移版本有误");
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
use crate as database;
#[cfg(test)]
#[path = "../../../tests/release/personal.rs"]
mod personal;

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(tx: &Transaction<'_>, after: i64, limit: usize) -> Result<Option<i64>> {
        let mut stmt = tx.prepare("SELECT id FROM sample WHERE id>?1 ORDER BY id LIMIT ?2")?;
        let ids = stmt
            .query_map((after, limit as i64), |row| row.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in &ids {
            tx.execute("UPDATE sample SET visits=visits+1 WHERE id=?1", [id])?;
        }
        Ok(ids.last().copied())
    }

    #[test]
    fn killed_rewrite_keeps_the_last_commit() -> Result<()> {
        use std::{process::Command, time::Duration};
        const CHILD: &str = "RABSOU_MIGRATION_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let mut db = crate::writer::connect(std::path::Path::new("main.db"), false)?;
            let step = Migration {
                from: 1,
                rewrite: Some(|tx, after, limit| {
                    let last = rows(tx, after, limit)?;
                    if after == std::env::var(CHILD)?.parse::<i64>()? {
                        std::fs::write("in-transaction", b"")?;
                        std::thread::sleep(Duration::from_secs(30));
                    }
                    Ok(last)
                }),
                finish: MAIN[0].finish,
            };
            return upgrade(&mut db, &[step]);
        }

        let dir = tempfile::tempdir()?;
        let path = dir.path().join("main.db");
        let db = crate::writer::connect(&path, true)?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch("INSERT INTO meta VALUES ('schema_version','1'),('norm_version','1'),('commit_seq','0');
            CREATE TABLE sample(id INTEGER PRIMARY KEY, visits INTEGER);
            WITH RECURSIVE ids(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<2501)
            INSERT INTO sample SELECT i, 0 FROM ids;")?;
        drop(db);
        let preserved = personal::seed(dir.path())?;
        for cut in [0, 500, 1000, 1500, 2000] {
            let mut worker = Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "migration::tests::killed_rewrite_keeps_the_last_commit",
                ])
                .env(CHILD, cut.to_string())
                .current_dir(dir.path())
                .spawn()?;
            for _ in 0..500 {
                if dir.path().join("in-transaction").exists() || worker.try_wait()?.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            worker.kill()?;
            assert!(!worker.wait()?.success());
            std::fs::remove_file(dir.path().join("in-transaction"))?;
            assert_eq!(personal::snapshot(dir.path())?, preserved);
            let db = crate::writer::connect(&path, false)?;
            assert_eq!(
                db.query_row("SELECT sum(visits) FROM sample", [], |r| r.get::<_, i64>(0))?,
                cut
            );
        }
        let mut db = crate::writer::connect(&path, false)?;
        upgrade(
            &mut db,
            &[Migration {
                from: 1,
                rewrite: Some(rows),
                finish: MAIN[0].finish,
            }],
        )?;
        assert_eq!(
            db.query_row("SELECT count(*) FROM sample WHERE visits=1", [], |r| r
                .get::<_, i64>(0))?,
            2501
        );
        assert_eq!(personal::snapshot(dir.path())?, preserved);
        Ok(())
    }

    #[test]
    fn rewrite_resumes_after_committed_batch_without_double_writes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("main.db");
        let mut db = crate::writer::connect(&path, true)?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch("INSERT INTO meta VALUES ('schema_version','1'),('norm_version','1'),('commit_seq','0');
            CREATE TABLE sample(id INTEGER PRIMARY KEY, visits INTEGER);
            WITH RECURSIVE ids(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<1001)
            INSERT INTO sample SELECT i, 0 FROM ids;
            CREATE TRIGGER interrupt BEFORE UPDATE ON sample WHEN NEW.id=725 BEGIN SELECT RAISE(ABORT,'模拟中断'); END;")?;
        let steps = &[Migration {
            from: 1,
            rewrite: Some(rows),
            finish: MAIN[0].finish,
        }];
        assert!(upgrade(&mut db, steps).is_err());
        drop(db);
        let mut db = crate::writer::connect(&path, false)?;
        assert_eq!(crate::schema_version(&db)?, 1);
        let progress: String =
            db.query_row("SELECT value FROM meta WHERE key='migration'", [], |r| {
                r.get(0)
            })?;
        assert_eq!(progress, "[1,500]");
        assert_eq!(
            db.query_row("SELECT sum(visits) FROM sample", [], |r| r.get::<_, i64>(0))?,
            500
        );
        db.execute_batch("DROP TRIGGER interrupt")?;
        upgrade(&mut db, steps)?;
        upgrade(&mut db, steps)?;
        assert_eq!(
            db.query_row("SELECT count(*) FROM sample WHERE visits=1", [], |r| r
                .get::<_, i64>(0))?,
            1001
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM meta WHERE key='migration'", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }
}
