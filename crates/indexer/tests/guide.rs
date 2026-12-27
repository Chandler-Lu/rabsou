// SPDX-License-Identifier: AGPL-3.0-only
//! 安装、直接读取、复用、共享和删除均使用临时数据目录。
use std::{fs, process::ExitCode};
use store::projects::{Change, change};

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let root = data.join("samples");
    let id = indexer::guide::install(data, "示例资料").unwrap();
    assert_eq!(indexer::guide::install(data, "示例资料").unwrap(), id);
    assert!(indexer::add_root(data, data).is_err());
    let mut bytes = 0;
    let mut names = vec![];
    let mut pdfium = true;
    for entry in fs::read_dir(&root).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none() {
            continue;
        }
        bytes += fs::metadata(&path).unwrap().len();
        let result = indexer::extract_file(path.clone());
        if path.extension().unwrap() == "pdf"
            && matches!(result, Err(indexer::Failure::Unsupported))
        {
            assert!(std::env::var_os("RABSOU_REQUIRE_PDFIUM").is_none());
            pdfium = false;
        } else {
            let doc = result.unwrap();
            assert!(
                !doc.document.partial
                    && doc.pictures.is_empty()
                    && !doc.pages.iter().any(|page| page.needs_ocr)
            );
            for word in ["电解液", "高温"] {
                assert!(doc.document.text.matches(word).count() >= 2);
            }
        }
        names.push(path);
    }
    assert_eq!(names.len(), 6);
    assert!(bytes <= 1_000_000);
    fs::write(
        data.join("settings.json"),
        r#"{"guide":{"step":2,"finished":false}}"#,
    )
    .unwrap();
    let mut monitor = indexer::Monitor::start(data).unwrap();
    loop {
        match monitor.next_event().unwrap() {
            indexer::MonitorEvent::GuideIndex => break,
            indexer::MonitorEvent::Snapshot(..) => panic!("缺少文件名快照"),
            _ => {}
        }
    }
    let (report, _) = monitor.next_snapshot().unwrap();
    assert_eq!(report.ocr_pages, 0);
    assert_eq!(report.indexed, if pdfium { 6 } else { 5 });
    let query = search::parse("高温 电解液", search::Flags::default()).unwrap();
    let hits = search::Engine::open(data).unwrap().search(&query).unwrap();
    assert_eq!(hits.len(), report.indexed);
    drop(monitor);
    indexer::save_project(data, None, "共享".into(), std::slice::from_ref(&root)).unwrap();
    let second = store::Reader::open(data)
        .unwrap()
        .projects()
        .unwrap()
        .active
        .unwrap();
    change(data, Change::Delete(id)).unwrap();
    indexer::guide::release(data).unwrap();
    assert!(names.iter().all(|p| p.is_file()));
    change(data, Change::Delete(second)).unwrap();
    indexer::guide::release(data).unwrap();
    assert!(!root.exists());
    let id = indexer::guide::install(data, "示例资料").unwrap();
    fs::write(&names[0], "用户编辑").unwrap();
    fs::write(root.join("extra.txt"), "新增文件").unwrap();
    change(data, Change::Delete(id)).unwrap();
    indexer::guide::release(data).unwrap();
    assert_eq!(fs::read_to_string(&names[0]).unwrap(), "用户编辑");
    assert_eq!(
        fs::read_to_string(root.join("extra.txt")).unwrap(),
        "新增文件"
    );
    assert!(names[1..].iter().all(|p| !p.exists()));
    println!(
        "示例资料=6 字节={bytes} 直接命中={} 深度解析=0 共享与删除核对通过",
        hits.len()
    );
    ExitCode::SUCCESS
}
