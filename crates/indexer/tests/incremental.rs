// SPDX-License-Identifier: AGPL-3.0-only
//! 目录、进程、数据库和检索都走正式入口，测试解析器只读取生成的 UTF-8 内容。
use anyhow::{Result, ensure};
use indexer::{Extracted, Failure, Monitor, Report};
use search::{Engine, Flags, parse};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::mpsc,
    time::{Duration, Instant},
};
use store::Reader;

fn parser() -> Result<()> {
    loop {
        let path: PathBuf = ipc::receive(&mut io::stdin().lock())?;
        let value: Result<Extracted, Failure> = Ok(Extracted {
            pictures: Vec::new(),
            skipped_pictures: 0,
            document: text::CanonicalText::from_lines(&fs::read_to_string(path)?),
            joins: 0,
            pages: Vec::new(),
        });
        ipc::send(&mut io::stdout().lock(), &value)?;
    }
}

fn count(dir: &Path, term: &str) -> Result<usize> {
    let engine = Engine::open(dir)?;
    let query = parse(term, Flags::default()).map_err(anyhow::Error::msg)?;
    let hits = engine.search(&query)?;
    ensure!(hits == engine.full_scan(&query)?, "检索和全量核对不一致");
    let files = Reader::open(dir)?.files()?;
    Ok(files
        .iter()
        .filter(|file| hits.iter().any(|hit| Some(hit.id) == file.text_id))
        .count())
}

fn verify() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("one");
    let other = temp.path().join("two");
    let data = temp.path().join("cache");
    for sub in [".git", "node_modules", ".hidden", "excluded", "nested"] {
        fs::create_dir_all(root.join(sub))?;
    }
    fs::create_dir(&other)?;
    for rel in [
        ".git/a.pdf",
        "node_modules/a.pdf",
        ".hidden/a.pdf",
        "excluded/a.pdf",
        ".b.pdf",
        "~$a.pdf",
        "nested/c.tmp.pdf",
        "a.bin",
    ] {
        fs::write(root.join(rel), "排除内容")?;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&root, root.join("loop"))?;
    let one = indexer::add_root(&data, &root)?;
    assert_eq!(indexer::add_root(&data, &root)?, one);
    let two = indexer::add_root(&data, &other)?;
    indexer::update_excludes(&data, one, &["excluded/**".into(), "*.tmp.pdf".into()])?;
    assert!(indexer::update_excludes(&data, one, &["[".into()]).is_err());
    let first = root.join("测试.PDF");
    let renamed = root.join("nested/改名.pdf");
    let moved = other.join("移动.pdf");
    let copy = other.join("副本.pdf");
    let mut monitor = Monitor::start(&data)?;
    let (tx, rx) = mpsc::channel::<Report>();
    let (stop, done) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        while let Ok(report) = monitor.next_report() {
            if tx.send(report).is_err() || done.try_recv().is_ok() {
                break;
            }
        }
    });
    let initial = rx.recv_timeout(Duration::from_secs(5))?;
    assert_eq!(initial.indexed, 0);
    println!(
        "监听模式={}",
        if initial.polling {
            "定时比对"
        } else {
            "系统通知"
        }
    );
    let check = |action: &str,
                 start: Instant,
                 name: &str,
                 term: &str,
                 expected: usize,
                 parsed: usize|
     -> Result<()> {
        let report = rx.recv_timeout(Duration::from_secs(5))?;
        assert_eq!(report.parsed, parsed);
        assert_eq!(count(&data, term)?, expected);
        let files = Reader::open(&data)?.files()?;
        if !name.is_empty() {
            assert!(files.iter().any(|f| f.meta.relative == name));
        }
        let ms = start.elapsed().as_millis();
        ensure!(ms <= 5000, "文件变化超过 5 秒");
        println!(
            "{action} {ms} ms，解析={parsed}，复用={}，命中={expected}",
            report.reused
        );
        Ok(())
    };
    let start = Instant::now();
    fs::write(&first, "第一版内容")?;
    check("新增", start, "测试.PDF", "第一版", 1, 1)?;
    let start = Instant::now();
    fs::write(&first, "改写过程一")?;
    std::thread::sleep(Duration::from_millis(120));
    fs::write(&first, "改写过程二")?;
    std::thread::sleep(Duration::from_millis(120));
    fs::write(&first, "第二版内容")?;
    check("连续修改", start, "测试.PDF", "第二版", 1, 1)?;
    assert_eq!(count(&data, "第一版")?, 0);
    let start = Instant::now();
    fs::rename(&first, &renamed)?;
    check("改名", start, "nested/改名.pdf", "第二版", 1, 0)?;
    let start = Instant::now();
    fs::rename(&renamed, &moved)?;
    check("跨根移动", start, "移动.pdf", "第二版", 1, 0)?;
    let start = Instant::now();
    fs::copy(&moved, &copy)?;
    check("复制", start, "副本.pdf", "第二版", 2, 0)?;
    assert_eq!(Reader::open(&data)?.lengths()?.len(), 1);
    let start = Instant::now();
    fs::remove_file(&copy)?;
    check("删除副本", start, "移动.pdf", "第二版", 1, 0)?;
    stop.send(())?;
    let start = Instant::now();
    fs::remove_file(&moved)?;
    check("删除最后一份", start, "", "第二版", 0, 0)?;
    thread.join().unwrap();
    assert!(Reader::open(&data)?.lengths()?.is_empty());
    fs::write(&first, "离线仍可查")?;
    fs::copy(&first, &copy)?;
    let report = indexer::index(&data)?;
    assert_eq!((report.parsed, report.reused), (1, 1));
    fs::remove_file(&copy)?;
    assert_eq!(indexer::index(&data)?.parsed, 0);
    // 模拟已有旧解析器的结果，升级后只重做旧行及其文件关联。
    let mut old = store::Input::plain("离线仍可查");
    old.parser = "pdf";
    old.version = 0;
    store::Writer::open(&data)?.transaction(|batch| batch.put(old))?;
    assert_eq!(indexer::index(&data)?.parsed, 1);
    assert_eq!(indexer::index(&data)?.parsed, 0);
    println!("同批去重和旧版解析器升级通过");
    let away = temp.path().join("away");
    fs::rename(&root, &away)?;
    assert_eq!(indexer::index(&data)?.offline, 1);
    assert_eq!(count(&data, "离线仍可查")?, 1);
    fs::rename(&away, &root)?;
    assert_eq!(indexer::index(&data)?.parsed, 0);
    indexer::remove_root(&data, one)?;
    indexer::remove_root(&data, two)?;
    indexer::index(&data)?;
    assert!(Reader::open(&data)?.lengths()?.is_empty());
    assert!(first.is_file());
    println!("排除规则、重启复用、离线保留和移除目录通过");
    Ok(())
}

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--parser") {
        let _ = parser();
        return ExitCode::FAILURE;
    }
    if let Some(code) = indexer::run_child() {
        return code;
    }
    if verify().is_err() {
        eprintln!("增量验证失败");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
