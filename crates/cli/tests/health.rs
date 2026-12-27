// SPDX-License-Identifier: AGPL-3.0-only
//! 测试全程使用合成目录，只比较计数、编号和摘要。
use anyhow::{Result, ensure};
use indexer::health::{Item, Report, Status};
use rusqlite::Connection;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime},
};

fn cli(data: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new(env!("CARGO_BIN_EXE_rabsou-cli"))
        .arg("--data")
        .arg(data)
        .arg("--json")
        .args(args)
        .output()?;
    if args[0] == "check" && !output.stdout.is_empty() {
        let report = serde_json::from_slice::<Report>(&output.stdout)?;
        assert_eq!(
            output.status.code(),
            Some(if report.issues() { 2 } else { 0 })
        );
    } else {
        ensure!(output.status.success(), "命令失败 {}", args[0]);
    }
    Ok(output.stdout)
}

fn fixture() -> Result<(tempfile::TempDir, PathBuf, PathBuf)> {
    let base = tempfile::tempdir()?;
    let dir = base.path().join("storage");
    let root = base.path().join("samples");
    fs::create_dir(&root)?;
    fs::write(root.join("sample.txt"), "回归用资料，文件正文核对。")?;
    cli(&dir, &["root", "add", root.to_str().unwrap()])?;
    cli(&dir, &["index"])?;
    store::user::User::open(&dir)?.put(
        &serde_json::json!({"text":"个人检索词"}),
        1,
        None,
        Some("样本"),
    )?;
    store::initialize_vectors(&dir)?;
    Ok((base, dir, root))
}

fn inspect(dir: &Path) -> Result<Report> {
    let digest = || {
        ["main.db", "user.db", "vectors.db"]
            .map(|name| blake3::hash(&fs::read(dir.join(name)).unwrap()))
    };
    let before = digest();
    let report = tempfile::tempdir()?;
    let path = report.path().join("report.json");
    let bytes = cli(dir, &["check", "--report", path.to_str().unwrap()])?;
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&bytes)?,
        serde_json::from_slice::<serde_json::Value>(&fs::read(&path)?)?
    );
    assert_eq!(before, digest());
    let raw = std::str::from_utf8(&bytes)?;
    for private in [
        "sample.txt",
        "回归用资料",
        "个人检索词",
        dir.to_str().unwrap(),
    ] {
        assert!(!raw.contains(private));
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn fix(dir: &Path, item: Item) -> Result<()> {
    let before = inspect(dir)?;
    assert!(
        before
            .findings
            .iter()
            .any(|f| f.item == item && f.count > 0),
        "{item:?}"
    );
    let report: Report = serde_json::from_slice(&cli(
        dir,
        &[
            "check",
            "--repair",
            serde_json::to_value(item)?.as_str().unwrap(),
        ],
    )?)?;
    assert!(!report.issues(), "{:?}", report.findings);
    eprintln!("{item:?} 检出=1 修复后异常=0");
    Ok(())
}

#[test]
fn read_only_checks_and_repairs_all_categories() -> Result<()> {
    let (_base, dir, root) = fixture()?;
    let report = inspect(&dir)?;
    assert_eq!(report.findings.len(), 8);
    assert!(report.findings.iter().all(|f| f.status == Status::Normal));
    let db = || Connection::open(dir.join("main.db"));

    fs::write(root.join("sample.txt"), "已更新")?;
    fs::write(root.join("added.txt"), "新增样本")?;
    assert_eq!(inspect(&dir)?.changes, [1, 1, 0, 0]);
    fix(&dir, Item::Changes)?;
    fs::remove_file(root.join("added.txt"))?;
    assert_eq!(inspect(&dir)?.changes, [0, 0, 1, 0]);
    fix(&dir, Item::Changes)?;

    let meta = dir.join("index/meta.json");
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&meta)?)?;
    let mut payload: serde_json::Value = serde_json::from_str(json["payload"].as_str().unwrap())?;
    payload["seq"] = serde_json::json!(0);
    json["payload"] = serde_json::Value::String(payload.to_string());
    fs::write(&meta, json.to_string())?;
    fix(&dir, Item::Index)?;
    let segment = fs::read_dir(dir.join("index"))?
        .flatten()
        .find(|e| e.path().extension().is_some_and(|s| s == "idx"))
        .unwrap()
        .path();
    fs::OpenOptions::new()
        .write(true)
        .open(segment)?
        .set_len(0)?;
    fix(&dir, Item::Index)?;

    store::Writer::open(&dir)?.transaction(|batch| {
        batch.put(store::Input::plain("遗留正文"))?;
        Ok(())
    })?;
    search::synchronize(&dir)?;
    fix(&dir, Item::Orphans)?;

    db()?.execute(
        "INSERT INTO ocr_pages VALUES(zeroblob(32),1,'old',0.9,zeroblob(20))",
        [],
    )?;
    Connection::open(dir.join("vectors.db"))?.execute_batch("INSERT INTO chunks VALUES (1,999,0,0,1,''); INSERT INTO vectors VALUES(1,'old:1',zeroblob(10))")?;
    fix(&dir, Item::Cache)?;

    db()?.execute("UPDATE files SET status='parsing'", [])?;
    fix(&dir, Item::Stuck)?;
    let temp = dir.join("index-next");
    fs::create_dir(&temp)?;
    let marker = temp.join(".rabsou-rebuild");
    fs::write(&marker, b"RabSou")?;
    assert!(!inspect(&dir)?.issues());
    for path in [&marker, &temp] {
        fs::File::open(path)?.set_modified(SystemTime::now() - Duration::from_secs(90000))?;
    }
    fix(&dir, Item::Temporary)?;

    db()?.execute_batch("CREATE TABLE junk(data BLOB); INSERT INTO junk VALUES (zeroblob(2000000)); DROP TABLE junk;")?;
    fix(&dir, Item::Vacuum)?;

    fs::copy(dir.join("user.db"), dir.join("user.db.bak-0.7.0"))?;
    fs::write(dir.join("user.db"), b"broken database")?;
    fix(&dir, Item::Database)?;
    assert_eq!(store::user::User::open(&dir)?.list(10, "")?.len(), 1);
    Ok(())
}

#[test]
fn rebuilding_main_requires_confirmation_and_keeps_original() -> Result<()> {
    let (_base, dir, root) = fixture()?;
    let db = dir.join("main.db");
    Connection::open(&db)?
        .execute_batch("PRAGMA foreign_keys=OFF; UPDATE files SET text_id=987654;")?;
    let before = inspect(&dir)?;
    assert!(before.broken.contains(&store::health::Library::Main));
    let damaged = blake3::hash(&fs::read(&db)?);
    assert!(cli(&dir, &["check", "--repair", "database"]).is_err());
    assert_eq!(blake3::hash(&fs::read(&db)?), damaged);
    cli(&dir, &["check", "--repair", "database", "--confirm-main"])?;
    assert!(
        fs::read_dir(&dir)?.flatten().any(|e| e
            .file_name()
            .to_string_lossy()
            .starts_with("damaged-")
            && e.path().join("main.db").is_file())
    );
    assert_eq!(
        fs::read_to_string(root.join("sample.txt"))?,
        "回归用资料，文件正文核对。"
    );
    assert_eq!(store::Reader::open(&dir)?.text_count()?, 1);
    assert!(!inspect(&dir)?.issues());
    Ok(())
}
