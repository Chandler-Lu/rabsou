// SPDX-License-Identifier: AGPL-3.0-only
//! 第一次运行新版时先创建个人库的一致快照，原子发布后才记录应用版本。
use anyhow::{Result, ensure};
use rusqlite::{Connection, MAIN_DB, OpenFlags, backup::NO_PROGRESS};
use std::{fs, io::Write, path::Path};
use tempfile::NamedTempFile;

fn check(path: &Path) -> Result<()> {
    ensure!(path.symlink_metadata()?.is_file(), "备份文件异常");
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let state: String = db.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    ensure!(
        state == "ok" && !db.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "个人库备份校验失败"
    );
    let _: i64 = db.query_row("SELECT count(*) FROM searches", [], |row| row.get(0))?;
    Ok(())
}

pub fn prepare_release(dir: &Path) -> Result<bool> {
    fs::create_dir_all(dir)?;
    let marker = dir.join("app-version");
    let current = env!("CARGO_PKG_VERSION");
    let old = match fs::read_to_string(&marker) {
        Ok(value) if value == current => return Ok(false),
        Ok(value) => {
            ensure!(
                value.len() <= 32
                    && value.split('.').count() == 3
                    && value.split('.').all(|n| n.parse::<u32>().is_ok()),
                "旧版本标记异常"
            );
            value
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "0.7".to_owned(),
        Err(e) => return Err(e.into()),
    };
    let path = dir.join("user.db");
    let upgraded = path.try_exists()? || dir.join("main.db").try_exists()?;
    if path.try_exists()? && path.symlink_metadata()?.len() > 0 {
        ensure!(path.symlink_metadata()?.is_file(), "个人库不是常规文件");
        let dest = dir.join(format!("user.db.bak-{old}"));
        if !dest.try_exists()? {
            let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            let temp = NamedTempFile::new_in(dir)?;
            db.backup(MAIN_DB, temp.path(), NO_PROGRESS)?;
            temp.as_file().sync_all()?;
            check(temp.path())?;
            temp.persist_noclobber(&dest)?;
        }
        check(&dest)?;
    }
    let mut temp = NamedTempFile::new_in(dir)?;
    temp.write_all(current.as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist(marker)?;
    Ok(upgraded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn online_backup_includes_wal_and_survives_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        fs::write(path.join("app-version"), "0.7.0")?;
        let db = Connection::open(path.join("user.db"))?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE searches(id INTEGER); INSERT INTO searches VALUES (1);")?;
        assert!(prepare_release(path)?);
        db.execute("INSERT INTO searches VALUES(2)", [])?;
        assert!(!prepare_release(path)?);
        let backup = Connection::open(path.join("user.db.bak-0.7.0"))?;
        assert_eq!(
            backup.query_row("SELECT count(*) FROM searches", [], |row| row
                .get::<_, i64>(0))?,
            1
        );
        assert!(!path.join("main.db").exists());
        Ok(())
    }

    #[test]
    fn unmarked_versions_share_the_legacy_backup_name() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Connection::open(dir.path().join("user.db"))?;
        db.execute_batch("CREATE TABLE searches(id INTEGER);")?;
        assert!(prepare_release(dir.path())?);
        check(&dir.path().join("user.db.bak-0.7"))
    }

    #[test]
    fn corrupt_backup_does_not_advance_marker_or_replace_data() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path();
        fs::write(path.join("user.db"), b"broken")?;
        assert!(prepare_release(path).is_err());
        assert!(!path.join("app-version").exists());
        assert!(!path.join("user.db.bak-0.7").exists());
        assert_eq!(fs::read(path.join("user.db"))?, b"broken");
        Ok(())
    }
}
