// SPDX-License-Identifier: AGPL-3.0-only
//! 只用临时生成的文本，经过真实索引子进程和桌面检索会话。
use rabsou::{SearchRequest, Session};
use std::{fs, path::Path, process::ExitCode};
use store::projects::{Change, change};

fn query(session: &Session, id: u64, roots: &[i64]) -> Vec<i64> {
    session
        .search(&SearchRequest {
            query_id: id,
            spec: rabsou::SearchSpec {
                text: "资料".into(),
                filter: indexer::FileFilter {
                    root_ids: roots.to_vec(),
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap()
        .into_iter()
        .map(|hit| hit.file_id)
        .collect()
}

fn open(data: &Path) -> Session {
    Session::open(data, 1, 0).unwrap()
}

#[cfg(target_os = "macos")]
fn restricted_subfolder() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let root = temp.path().join("disk");
    let locked = root.join("docs");
    let sibling = root.join("docs-copy");
    fs::create_dir_all(locked.join("nested")).unwrap();
    fs::create_dir_all(&sibling).unwrap();
    fs::write(locked.join("nested/a.txt"), "保留资料").unwrap();
    fs::write(sibling.join("b.txt"), "旧资料").unwrap();
    let id = indexer::add_root(&data, &root).unwrap();
    assert_eq!(indexer::index(&data).unwrap().indexed, 2);

    // 两个相似目录各删一个文件。受限目录的删除须等恢复读取后再确认。
    fs::remove_file(locked.join("nested/a.txt")).unwrap();
    fs::remove_file(sibling.join("b.txt")).unwrap();
    fs::write(sibling.join("c.txt"), "新资料").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    assert!(fs::read_dir(&locked).is_err());
    let health = indexer::health::inspect(&data, &Default::default()).unwrap();
    assert_eq!(health.changes, [1, 0, 1, 1]);
    let (files, limited, unreadable) =
        indexer::temporary_with_formats(&root, &data, &Default::default()).unwrap();
    assert_eq!((files.len(), limited, unreadable), (1, 0, 1));
    let (report, scan) = indexer::Monitor::start(&data)
        .unwrap()
        .next_snapshot()
        .unwrap();
    assert_eq!((report.indexed, report.removed, report.offline), (2, 1, 0));
    assert_eq!(scan.unreadable.get(&id), Some(&1));
    let mut session = open(&data);
    session.apply_scan(&scan);
    assert_eq!(session.status.offline, 0);
    assert_eq!(session.status.roots[0].unreadable, 1);
    let hits = query(&session, 1, &[]);
    assert_eq!(hits.len(), 2);
    assert_eq!(
        hits.iter()
            .filter(|&&id| session.file(id).is_some())
            .count(),
        1
    );
    drop(session);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    let (report, scan) = indexer::Monitor::start(&data)
        .unwrap()
        .next_snapshot()
        .unwrap();
    assert_eq!((report.indexed, report.removed, report.offline), (1, 1, 0));
    assert!(scan.unreadable.is_empty());
    fs::set_permissions(&root, fs::Permissions::from_mode(0o000)).unwrap();
    let report = indexer::index(&data).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!((report.indexed, report.removed, report.offline), (1, 0, 1));
    println!("受限子目录=1 根目录在线 可读文件更新=1 旧正文保留=1 恢复后移除=1 根目录离线保护通过");
}

fn guide_early_search() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let root = temp.path().join("samples");
    fs::create_dir(&root).unwrap();
    let folder = indexer::add_root(&data, &root).unwrap();
    let file = store::catalog::FileMeta {
        root: folder,
        relative: "资料.txt".into(),
        size: 0,
        mtime: 0,
        ctime: 0,
    };
    fs::write(root.join(&file.relative), "初次使用").unwrap();
    let mut writer = store::Writer::open(&data).unwrap();
    writer.transaction(|batch| batch.stage_name(&file)).unwrap();
    drop(writer);
    let session = open(&data);
    let named = query(&session, 1, &[]);
    assert_eq!(named.len(), 1);
    drop(session);
    fs::write(
        data.join("settings.json"),
        r#"{"guide":{"step":2,"finished":false}}"#,
    )
    .unwrap();
    for i in 0..25 {
        fs::write(root.join(format!("note{i}.txt")), format!("资料第{i}份")).unwrap();
    }
    let mut monitor = indexer::Monitor::start(&data).unwrap();
    let mut snapshots = 0;
    loop {
        match monitor.next_event().unwrap() {
            indexer::MonitorEvent::GuideIndex => snapshots += 1,
            indexer::MonitorEvent::Snapshot(..) => break,
            _ => {}
        }
    }
    assert!(snapshots >= 2);
    let matches = query(&open(&data), 1, &[]);
    assert_eq!(matches.len(), 26);
    assert!(matches.contains(&named[0]));
    println!("引导首轮文件名命中=1 中间快照={snapshots} 最终命中=26");
}

fn first_run() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("empty");
    let mut monitor = indexer::Monitor::start(&data).unwrap();
    let (_, scan) = monitor.next_snapshot().unwrap();
    assert!(scan.scanned.is_empty());
    assert!(open(&data).status.project_id.is_none());
    let paths = ["a", "b"].map(|part| {
        let path = temp.path().join(part);
        fs::create_dir(&path).unwrap();
        fs::write(path.join("note.txt"), "共享资料").unwrap();
        path
    });
    indexer::save_project(&data, None, "第一组".into(), &paths).unwrap();
    let (report, scan) = monitor.next_snapshot().unwrap();
    assert_eq!(report.parsed, 1);
    let mut first = open(&data);
    first.apply_scan(&scan);
    assert!(!first.status.indexing);
    assert_eq!(first.status.roots.len(), 2);
    assert_eq!(query(&first, 1, &[]).len(), 2);
    indexer::save_project(&data, None, "空项目".into(), &[]).unwrap();
    let empty = open(&data);
    assert_eq!(empty.status.indexed, 0);
    assert!(query(&empty, 1, &[]).is_empty());
    indexer::save_project(&data, empty.status.project_id, "第二组".into(), &paths[..1]).unwrap();
    let shared = open(&data);
    assert_eq!(shared.status.indexed, 1);
    assert_eq!(query(&shared, 1, &[]).len(), 1);
    assert!(shared.status.roots[0].shared);
    println!("首次启动、监听批量添加、空项目与复用通过，文件=2 解析=1");
}

fn maintenance() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("index");
    drop(store::Writer::create(&data).unwrap());
    let dirs = ["a", "b", "c"].map(|name| {
        let dir = tmp.path().join(name);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("note.txt"), format!("资料{name}")).unwrap();
        for i in 0..26 {
            fs::write(dir.join(format!("{i}.txt")), "").unwrap();
        }
        dir
    });
    indexer::save_project(&data, None, "其他".into(), &dirs[2..]).unwrap();
    indexer::save_project(&data, None, "测试".into(), &dirs[..2]).unwrap();
    let mut monitor = indexer::Monitor::start(&data).unwrap();
    let mut sender = monitor.take_sender().unwrap();
    let initial = monitor.next_report().unwrap();
    assert_eq!((initial.indexed, initial.failed), (3, 78));
    let mut session = open(&data);
    assert!(session.maintenance(0, false).is_err());
    assert_eq!(session.catalog(true, 50).len(), 2);
    sender.send(session.maintenance(1, false).unwrap()).unwrap();
    let mut folders = Vec::new();
    loop {
        match monitor.next_event().unwrap() {
            indexer::MonitorEvent::Progress(counts) => folders = counts,
            indexer::MonitorEvent::Snapshot(report, _) => {
                assert_eq!((report.parsed, report.failed), (1, 78));
                assert_eq!(folders.len(), 2);
                assert!(folders.iter().all(|&(_, n, total)| (n, total) == (26, 26)));
                break;
            }
            _ => {}
        }
    }
    let versions = || {
        let db = store::Reader::open(&data).unwrap();
        db.roots()
            .unwrap()
            .iter()
            .map(|r| db.sources(r.id).unwrap()[0].seq)
            .collect::<Vec<_>>()
    };
    let before = versions();
    sender.send(session.maintenance(1, true).unwrap()).unwrap();
    let report = monitor.next_report().unwrap();
    assert_eq!((report.parsed, report.reused), (3, 0));
    let after = versions();
    assert_eq!(before[0], after[0]);
    assert!(after[1] > before[1] && after[2] > before[2]);
    assert_eq!(query(&open(&data), 1, &[]).len(), 2);
    session.status.offline = 1;
    session.status.roots[0].offline = true;
    assert!(
        matches!(session.maintenance(1,false),Ok(indexer::Control::RetryFiles {ids,..}) if ids.len()==26)
    );
    assert!(
        matches!(session.maintenance(1,true),Ok(indexer::Control::Rebuild {roots,..}) if roots.len()==1)
    );
    println!("未索引分页=50+2 批量重试=52 离线过滤后=26 重建目录=2 其他项目版本未变");
}

fn hide_similar() {
    use indexer::export::{Format, ZH};
    use rabsou::SearchEvent;
    use std::time::{Duration, UNIX_EPOCH};
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("db");
    let root = temp.path().join("docs");
    fs::create_dir(&root).unwrap();
    for (i, (path, body)) in [
        (
            "a.txt",
            "材料一\n预算复核由项目组负责，年度预算执行情况将在月底统一公布。\n附录",
        ),
        (
            "b.md",
            "材料二\n预算复核由项目组负责 年度预算执行情况将在月末统一公布！",
        ),
        (
            "c.txt",
            "预算调整需要提交董事会并获得书面审批后再办理入账。",
        ),
        ("预算甲.txt", "只命中文件名"),
        ("预算乙.txt", "只命中文件名"),
    ]
    .into_iter()
    .enumerate()
    {
        let path = root.join(path);
        fs::write(&path, body).unwrap();
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000 + i as u64))
            .unwrap();
    }
    let session = Session::build(&root, &data, 1).unwrap();
    let mut req = SearchRequest {
        query_id: 1,
        spec: rabsou::SearchSpec {
            text: "预算".into(),
            ..Default::default()
        },
        order: search::SortOrder {
            sort: search::SortKey::Mtime,
            desc: false,
        },
        ..Default::default()
    };
    let all = session.search(&req).unwrap();
    assert_eq!(all.len(), 5);
    req.query_id = 2;
    req.spec.hide_similar = true;
    let mut count = 0;
    let mut shown = vec![];
    session.stream(&req, |event| {
        match event {
            SearchEvent::Batch { hits, .. } => {
                shown.extend(hits.into_iter().map(|hit| hit.file_id))
            }
            SearchEvent::Facets(f) => {
                count = f.types.iter().map(|bucket| bucket.count).sum::<usize>()
            }
            SearchEvent::Done { total, order, .. } => {
                assert_eq!(total, 4);
                assert_eq!(order, shown);
            }
            SearchEvent::Failed { .. } => panic!("搜索失败"),
            _ => {}
        }
        true
    });
    assert_eq!(count, 4);
    assert_eq!(
        shown,
        all[1..].iter().map(|h| h.file_id).collect::<Vec<_>>()
    );
    assert_eq!(session.reorder(2, Default::default()).unwrap().len(), 4);
    assert!(session.snippets(2, &[all[0].file_id]).is_err());
    let csv = temp.path().join("out.csv");
    assert_eq!(
        session
            .export(2, &csv, Format::Csv, &ZH, &false.into(), |_, _| {})
            .unwrap(),
        4
    );
    let csv = fs::read_to_string(csv).unwrap();
    assert!(!csv.contains("a.txt") && csv.contains("b.md"));
    req.query_id = 3;
    req.spec.approximate = true;
    assert_eq!(session.search(&req).unwrap().len(), 4);
    req.query_id = 4;
    req.spec.filter.exts = vec!["txt".into()];
    let narrowed = session.search(&req).unwrap();
    assert_eq!(narrowed.len(), 4);
    assert_eq!(narrowed[0].name, "a.txt");
    req.query_id = 5;
    req.spec.filter.exts.clear();
    req.spec.hide_similar = false;
    assert_eq!(session.search(&req).unwrap().len(), 5);
    println!("命中段落去重 5→4，名称命中保留 2，目录内排序和导出 4，移除条件恢复 5");
}

fn indexed_types() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("db");
    let root = temp.path().join("a");
    let other = temp.path().join("b");
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::create_dir(&other).unwrap();
    fs::write(root.join("a.TXT"), "资料甲").unwrap();
    fs::write(root.join("sub/b.md"), "资料乙").unwrap();
    fs::write(root.join("bad.pdf"), "损坏").unwrap();
    fs::write(other.join("c.html"), "<p>资料丙</p>").unwrap();
    let a = indexer::add_root(&data, &root).unwrap();
    let b = indexer::add_root(&data, &other).unwrap();
    indexer::index(&data).unwrap();
    let session = open(&data);
    let types = session.indexed_types(vec![], &[]);
    assert_eq!(types[&a], ["md".into(), "txt".into()].into());
    assert_eq!(types[&b], ["html".into()].into());
    let sub = session.indexed_types(
        vec![indexer::FolderScope {
            root_id: a,
            prefix: "sub".into(),
        }],
        &[],
    );
    assert_eq!(sub.len(), 1);
    assert_eq!(sub[&a], ["md".into()].into());
    let layer = indexer::FileFilter {
        root_ids: vec![b],
        ..Default::default()
    };
    assert_eq!(
        session
            .indexed_types(vec![], &[layer])
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        [b]
    );
    println!("已索引类型按目录分组=2 子目录类型=1 失败类型已排除");
}

fn progress_and_retry() {
    use indexer::MonitorEvent;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("input");
    let data = temp.path().join("cache");
    fs::create_dir(&root).unwrap();
    for i in 0..51 {
        fs::write(root.join(format!("{i}.txt")), "相同资料").unwrap();
    }
    for i in 0..2 {
        fs::write(root.join(format!("{i}.txt.empty.txt")), "").unwrap();
    }
    let folder = indexer::add_root(&data, &root).unwrap();
    let mut monitor = indexer::Monitor::start(&data).unwrap();
    let mut sender = monitor.take_sender().unwrap();
    let mut events = Vec::new();
    loop {
        match monitor.next_event().unwrap() {
            MonitorEvent::Embed(_)
            | MonitorEvent::VectorsCleared(_, _)
            | MonitorEvent::VectorProgress(_)
            | MonitorEvent::VectorError => panic!("未启用向量化"),
            MonitorEvent::Recognize(..) => panic!("未启用外部识别"),
            MonitorEvent::Current(_) => panic!("未请求当前文件"),
            MonitorEvent::GuideIndex
            | MonitorEvent::Recognition(..)
            | MonitorEvent::PicturesReady(..) => {
                panic!("未启用图片识别")
            }
            MonitorEvent::Repaired(_) => panic!("未请求修复"),
            MonitorEvent::Upgrade(..) | MonitorEvent::SpaceNeeded(_) => panic!("新库无需升级"),
            MonitorEvent::Progress(v) => events.push(v[0]),
            MonitorEvent::Paused(_) => panic!("未请求暂停"),
            MonitorEvent::Snapshot(report, _) => {
                assert_eq!((report.indexed, report.failed), (51, 2));
                break;
            }
        }
    }
    assert_eq!(events.first(), Some(&(folder, 0, 53)));
    assert_eq!(events.last(), Some(&(folder, 53, 53)));
    assert!(events.windows(2).all(|pair| pair[0].1 < pair[1].1));
    let session = open(&data);
    assert_eq!(session.catalog(false, 0).len(), 50);
    assert_eq!(session.catalog(false, 50).len(), 1);
    let failed = session.catalog(true, 0);
    assert_eq!(failed.len(), 2);
    sender.send(indexer::Control::Current).unwrap();
    assert!(
        matches!(monitor.next_event().unwrap(), MonitorEvent::Current(files) if files.is_empty())
    );
    sender.send(indexer::Control::Pause(true)).unwrap();
    assert!(matches!(
        monitor.next_event().unwrap(),
        MonitorEvent::Paused(true)
    ));
    sender.send(indexer::Control::Retry(failed[0].id)).unwrap();
    sender.send(indexer::Control::Pause(false)).unwrap();
    assert!(matches!(
        monitor.next_event().unwrap(),
        MonitorEvent::Paused(false)
    ));
    let report = monitor.next_report().unwrap();
    assert_eq!((report.parsed, report.failed), (1, 2));
    assert_eq!(query(&session, 1, &[]).len(), 51);
    sender.send(indexer::Control::Rescan(folder)).unwrap();
    let again = monitor.next_report().unwrap();
    assert_eq!((again.reused, again.failed), (51, 2));
    println!("进度={events:?} 已索引分页=50+1 未索引=2 指定重试解析=1");
}

fn verify() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let data = base.join("db");
    let parent = base.join("one");
    let child = parent.join("two");
    let other = base.join("three with spaces");
    fs::create_dir_all(&child).unwrap();
    fs::create_dir(&other).unwrap();
    fs::write(parent.join("a.txt"), "资料甲").unwrap();
    fs::write(child.join("b.txt"), "资料乙").unwrap();
    fs::write(other.join("c.txt"), "资料丙").unwrap();

    let original = indexer::add_root(&data, &parent).unwrap();
    assert_eq!(indexer::index(&data).unwrap().indexed, 2);
    let legacy = open(&data);
    assert_eq!(legacy.status.projects[0].name, "默认项目");
    assert_eq!(legacy.status.indexed, 2);
    let old = legacy.status.project_id.unwrap();
    let initial = query(&legacy, 1, &[]);
    let only_parent = initial
        .iter()
        .copied()
        .find(|&id| legacy.file(id).unwrap().ends_with("a.txt"))
        .unwrap();
    drop(legacy);

    let error = indexer::save_project(
        &data,
        None,
        "新项目".into(),
        &[child.clone(), base.join("missing")],
    )
    .unwrap_err();
    assert!(error.contains("第 2 个"));
    assert!(indexer::save_project(&data, None, "项目".into(), &["relative".into()]).is_err());
    assert_eq!(indexer::list_roots(&data).unwrap().len(), 1);
    assert_eq!(open(&data).status.projects.len(), 1);
    indexer::save_project(
        &data,
        None,
        " 新项目 ".into(),
        &[child.clone(), other.clone(), child.clone()],
    )
    .unwrap();
    assert!(indexer::save_project(&data, None, "新项目".into(), &[]).is_err());
    let mut current = open(&data);
    current.apply_scan(&indexer::ScanStatus {
        scanned: vec![original],
        offline: vec![original],
        unreadable: [(original, 3)].into(),
    });
    assert!(current.status.indexing);
    assert_eq!(current.status.offline, 0);
    assert!(current.status.roots.iter().all(|r| r.unreadable == 0));
    let new = current.status.project_id.unwrap();
    assert_ne!(old, new);
    assert_eq!(current.status.roots.len(), 2);
    assert_eq!(current.status.indexed, 0);
    assert!(query(&current, 1, &[]).is_empty());
    drop(current);

    let report = indexer::index(&data).unwrap();
    assert_eq!(report.parsed, 1);
    let current = open(&data);
    let second = current.status.roots[0].id;
    let third = current.status.roots[1].id;
    assert_eq!(current.status.indexed, 2);
    assert_eq!(query(&current, 1, &[]).len(), 2);
    assert_eq!(query(&current, 2, &[second]).len(), 1);
    assert!(query(&current, 3, &[original]).is_empty());
    assert!(current.file(only_parent).is_none());
    drop(current);

    change(&data, Change::Select(old)).unwrap();
    let original_project = open(&data);
    assert_eq!(query(&original_project, 1, &[]), initial);
    assert_eq!(original_project.status.roots.len(), 1);
    drop(original_project);
    indexer::save_project(
        &data,
        Some(old),
        "旧项目".into(),
        &[child.clone(), other.clone()],
    )
    .unwrap();
    assert_eq!(indexer::index(&data).unwrap().parsed, 0);
    let combined = open(&data);
    assert_eq!(combined.status.roots.len(), 3);
    assert_eq!(combined.status.roots.iter().filter(|r| r.shared).count(), 2);
    assert_eq!(query(&combined, 1, &[]).len(), 3);
    drop(combined);

    change(
        &data,
        Change::Detach {
            project: old,
            root: third,
        },
    )
    .unwrap();
    assert_eq!(query(&open(&data), 1, &[]).len(), 2);
    change(&data, Change::Delete(old)).unwrap();
    let reopened = open(&data);
    assert_eq!(reopened.status.project_id, Some(new));
    assert_eq!(reopened.status.projects.len(), 1);
    assert_eq!(reopened.status.projects[0].name, "新项目");
    assert_eq!(query(&reopened, 1, &[]).len(), 2);
    assert!(reopened.status.roots.iter().all(|r| !r.shared));
    drop(reopened);
    indexer::remove_root(&data, third).unwrap();
    assert_eq!(open(&data).status.roots.len(), 1);
    indexer::add_root(&data, &other).unwrap();
    assert_eq!(open(&data).status.roots.len(), 2);
    change(&data, Change::Delete(new)).unwrap();
    let empty = open(&data);
    assert!(empty.status.project_id.is_none());
    assert!(empty.status.roots.is_empty());
    assert!(query(&empty, 1, &[]).is_empty());
    assert!(
        parent.join("a.txt").is_file()
            && child.join("b.txt").is_file()
            && other.join("c.txt").is_file()
    );
    println!("旧索引兼容、批量校验、跨项目隔离、嵌套去重、共享与移除、重开通过，原文件保留=3");
}

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    hide_similar();
    indexed_types();
    format_rules();
    format_counts();
    image_alias();
    #[cfg(target_os = "macos")]
    restricted_subfolder();
    guide_early_search();
    first_run();
    smart_expansion();
    maintenance();
    progress_and_retry();
    external();
    embeddings();
    summaries();
    verify();
    ExitCode::SUCCESS
}

fn summaries() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("db");
    drop(store::Writer::create(&data).unwrap());
    let folders = ["a", "b", "c"].map(|name| temp.path().join(name));
    for dir in &folders {
        fs::create_dir(dir).unwrap();
    }
    indexer::save_project(&data, None, "合成项目".into(), &folders).unwrap();
    let body = "资料甲\n".repeat(600);
    for i in 0..120 {
        fs::write(
            folders[0].join(format!("{i}.txt")),
            format!("{body}编号{i}"),
        )
        .unwrap();
    }
    fs::write(folders[0].join("diff.txt"), "资料乙来自第二份文件").unwrap();
    fs::write(folders[1].join("off.txt"), "资料禁止外发").unwrap();
    fs::write(folders[2].join("outside.txt"), "资料筛选范围外").unwrap();
    indexer::index(&data).unwrap();
    let session = open(&data);
    let mut cfg = egress::load(&data).unwrap();
    let ids = folders.map(|dir| {
        session
            .status
            .roots
            .iter()
            .find(|r| Path::new(&r.path) == dir.canonicalize().unwrap())
            .unwrap()
            .id
    });
    cfg.roots.iter_mut().find(|r| r.id == ids[1]).unwrap().mode = Some(egress::Mode::Off);
    let filter = indexer::FileFilter {
        root_ids: ids[..2].to_vec(),
        ..Default::default()
    };
    assert_eq!(query(&session, 1, &filter.root_ids).len(), 122);
    let started = std::time::Instant::now();
    let old = session
        .retrieve(
            &data,
            rabsou::RetrievalQuery {
                text: "资料",
                filter: &filter,
                name_only: false,
            },
            &cfg,
            |_| panic!("未授权向量"),
        )
        .unwrap();
    assert!(!old.passages.is_empty());
    let elapsed = started.elapsed();
    let summary = || {
        let (result, skipped) = session.summarize(&data, 1, &cfg, || true).unwrap();
        assert_eq!(skipped, 1);
        assert!(!result.semantic);
        assert_eq!(result.passages.len(), 8);
        let mut seen = std::collections::BTreeSet::new();
        result
            .passages
            .into_iter()
            .map(|p| {
                assert_eq!(p.source.root, ids[0]);
                assert!(seen.insert(p.body.clone()));
                (p.source.file, p.start, p.body)
            })
            .collect::<Vec<_>>()
    };
    let started = std::time::Instant::now();
    let first = summary();
    let direct = started.elapsed();
    let coverage = first
        .iter()
        .map(|p| p.0)
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    assert!(coverage >= 2);
    for _ in 1..5 {
        assert_eq!(summary(), first);
    }
    println!(
        "结果总结 文件=122 原检索={}ms 直接选段={}ms 重复5次一致 不重复段落=8 覆盖文件={coverage} 禁止目录已排除",
        elapsed.as_millis(),
        direct.as_millis()
    );
    assert!(session.summarize(&data, 1, &cfg, || false).is_err());
    let pattern = SearchRequest {
        query_id: 2,
        spec: rabsou::SearchSpec {
            text: "资料[乙禁]".into(),
            regex: true,
            filter,
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(session.search(&pattern).unwrap().len(), 2);
    assert!(session.summarize(&data, 1, &cfg, || true).is_err());
    let (direct, blocked) = session.summarize(&data, 2, &cfg, || true).unwrap();
    assert_eq!((direct.passages.len(), blocked), (1, 1));
    assert_eq!(direct.passages[0].body, "资料乙来自第二份文件");
    session.cancel(2);
    assert!(session.summarize(&data, 2, &cfg, || true).is_err());
}

fn external() {
    use indexer::{Control, Monitor, MonitorEvent};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("input");
    let data = tmp.path().join("index");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("scan.png"), b"synthetic").unwrap();
    let id = indexer::add_root(&data, &dir).unwrap();
    let mut monitor = Monitor::start_with_plan(
        &data,
        store::egress::Plan {
            image: Some("baidu-basic".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let mut control = monitor.take_sender().unwrap();
    loop {
        match monitor.next_event().unwrap() {
            MonitorEvent::Recognize(..) => panic!("初次扫描不应外发"),
            MonitorEvent::Snapshot(report, _) => {
                assert!(!report.needs_model && report.ocr_pages == 0);
                assert_eq!(open(&data).status.roots[0].images, 1);
                break;
            }
            _ => {}
        }
    }
    control.send(Control::Deep(vec![id])).unwrap();
    let mut requests = 0;
    for turn in 0..2 {
        if turn == 1 {
            control.send(Control::Rescan(id)).unwrap();
        }
        loop {
            match monitor.next_event().unwrap() {
                MonitorEvent::Recognize(job, _) => {
                    requests += 1;
                    assert_eq!(requests, 1);
                    assert!(indexer::document_path(&data, &job).is_ok());
                    assert_eq!(job.page, Some(0));
                    let rows = serde_json::from_value(
                        serde_json::json!([[{"text":"测试资料","box":[0,0,1,1],"conf":0.75}]]),
                    )
                    .unwrap();
                    control.send(Control::Recognized(Some(rows))).unwrap();
                }
                MonitorEvent::Snapshot(report, _) => {
                    assert_eq!(report.indexed, 1);
                    assert_eq!(report.ocr_pages, 1 - turn);
                    break;
                }
                _ => {}
            }
        }
        assert_eq!(query(&open(&data), 1, &[id]).len(), 1);
    }
    control
        .send(open(&data).maintenance(1, true).unwrap())
        .unwrap();
    let report = monitor.next_report().unwrap();
    assert_eq!((report.indexed, report.ocr_pages), (0, 0));
    assert_eq!(open(&data).status.roots[0].images, 1);
    control
        .send(open(&data).maintenance(1, false).unwrap())
        .unwrap();
    loop {
        match monitor.next_event().unwrap() {
            MonitorEvent::Recognize(..) => control.send(Control::Recognized(None)).unwrap(),
            MonitorEvent::Snapshot(report, _) => {
                assert_eq!(report.ocr_reused, 0);
                assert_eq!(report.indexed, 0);
                break;
            }
            _ => {}
        }
    }
    println!("外部识别模拟应答，真实索引和重扫命中=2，识别请求={requests}");
}

fn embeddings() {
    use egress::api::{Spec, VectorAction, set_embedding};
    use indexer::{Control, Monitor, MonitorEvent};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("input");
    let data = tmp.path().join("index");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("a.txt"), "甲".repeat(9000)).unwrap();
    let root = indexer::add_root(&data, &dir).unwrap();
    let mut monitor = Monitor::start(&data).unwrap();
    let mut sender = monitor.take_sender().unwrap();
    let report = monitor.next_report().unwrap();
    assert_eq!(report.indexed, 1);
    let mut cfg = egress::load(&data).unwrap();
    cfg.policy.embedding = Spec {
        endpoint: "https://api.example.test/v1".into(),
        model: "合成".into(),
    };
    cfg.policy.global = egress::Mode::Auto;
    let cfg = egress::save(&data, cfg).unwrap();
    let identity = &cfg.roots[0].identity;
    let model = cfg.embedding_id.unwrap();
    let mut calls = vec![];
    for action in [VectorAction::Enable, VectorAction::Resume] {
        set_embedding(&data, identity, &model, action).unwrap();
        sender.send(Control::RefreshVectors).unwrap();
        loop {
            match monitor.next_event().unwrap() {
                MonitorEvent::Embed(job) => {
                    assert_eq!(job.source.root, root);
                    calls.push(job.texts.len());
                    if calls.len() == 1 {
                        set_embedding(&data, identity, &model, VectorAction::Pause).unwrap();
                    }
                    sender
                        .send(Control::Embedded(Some(vec![vec![1., 2.]; job.texts.len()])))
                        .unwrap();
                }
                MonitorEvent::VectorProgress(p) if p.stopped || p.done == p.total => {
                    assert_eq!(p.parts, if p.stopped { 16 } else { 20 });
                    break;
                }
                MonitorEvent::VectorError => panic!("向量化失败"),
                _ => {}
            }
        }
    }
    assert_eq!(calls, [16, 4]);
    let session = open(&data);
    let cfg = egress::load(&data).unwrap();
    let filter = Default::default();
    let dense = session
        .retrieve(
            &data,
            rabsou::RetrievalQuery {
                text: "同义词",
                filter: &filter,
                name_only: false,
            },
            &cfg,
            |stamp| {
                assert_eq!(stamp, model);
                Ok(vec![1., 2.])
            },
        )
        .unwrap();
    assert!(dense.semantic && dense.passages.len() == 20);
    let fallback = session
        .retrieve(
            &data,
            rabsou::RetrievalQuery {
                text: "甲",
                filter: &filter,
                name_only: false,
            },
            &cfg,
            |_| Err("模拟限流"),
        )
        .unwrap();
    assert_eq!(fallback.warning, Some("模拟限流"));
    assert!(!fallback.semantic && fallback.passages.len() == 20);
    let excluded = indexer::FileFilter {
        root_ids: vec![root + 1],
        ..Default::default()
    };
    let empty = session
        .retrieve(
            &data,
            rabsou::RetrievalQuery {
                text: "甲",
                filter: &excluded,
                name_only: false,
            },
            &cfg,
            |_| panic!(),
        )
        .unwrap();
    assert!(empty.passages.is_empty());
    println!("仅语义命中=20 向量失败回退关键词命中=20 目录过滤后命中=0");
    println!("真实索引进程分块=20 暂停前=16 恢复后=4 模拟接口调用=2");
}

fn smart_expansion() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("db");
    drop(store::Writer::create(&data).unwrap());
    let folders = ["a", "b", "c"].map(|name| temp.path().join(name));
    for dir in &folders {
        fs::create_dir(dir).unwrap();
    }
    indexer::save_project(&data, None, "合成项目".into(), &folders).unwrap();
    for (i, body) in [
        "动态试验台（DSTH）",
        "动态试验台记录",
        "dsth 周报",
        "battery",
        "电池",
    ]
    .iter()
    .enumerate()
    {
        fs::write(folders[0].join(format!("{i}.txt")), body).unwrap();
    }
    fs::write(folders[1].join("other.txt"), "电子图书馆（DSTH）").unwrap();
    // 这一组里没有任何拉丁字母缩写。相隔的两个三字片段不能被拼成一个新词。
    fs::write(folders[2].join("plain.txt"), "供应商为道生天合股份有限公司").unwrap();
    fs::write(folders[2].join("note.txt"), "东山天蓝，远山天河").unwrap();
    fs::write(folders[2].join("星河材料.txt"), "合成记录").unwrap();
    indexer::index(&data).unwrap();
    let session = open(&data);
    let id = session
        .status
        .roots
        .iter()
        .find(|r| Path::new(&r.path) == folders[0].canonicalize().unwrap())
        .unwrap()
        .id;
    let prompts = egress::Confirmations::default();
    prompts.subscribe(|_| panic!("未配置模型不能请求发送"));
    let search = |query_id, text: &str, roots: Vec<i64>, name_only| {
        session
            .search(&SearchRequest {
                query_id,
                spec: rabsou::SearchSpec {
                    text: text.into(),
                    name_only,
                    filter: indexer::FileFilter {
                        root_ids: roots,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                ..Default::default()
            })
            .unwrap()
            .len()
    };
    let smart = |word| semantic::smart_query(word, "2026-12-01", |_, _| panic!()).unwrap();
    assert_eq!(search(1, &smart("battery").text, vec![id], false), 2);
    let term = smart("dsth").text;
    assert_eq!(search(2, &term, vec![id], false), 2);
    assert!(session.expand_term(&data, &prompts, 2, || false).is_err());
    let aliases = session.expand_term(&data, &prompts, 2, || true).unwrap();
    assert_eq!(aliases, ["动态试验台"]);
    assert_eq!(
        search(3, &format!("{term} OR {}", aliases[0]), vec![id], false),
        3
    );
    assert!(session.expand_term(&data, &prompts, 2, || true).is_err());
    let second = session
        .status
        .roots
        .iter()
        .find(|r| Path::new(&r.path) == folders[1].canonicalize().unwrap())
        .unwrap()
        .id;
    assert_eq!(search(4, &term, vec![id, second], false), 3);
    assert!(
        session
            .expand_term(&data, &prompts, 4, || true)
            .unwrap()
            .is_empty()
    );
    search(5, &term, vec![id], true);
    assert!(
        session
            .expand_term(&data, &prompts, 5, || true)
            .unwrap()
            .is_empty()
    );
    let third = session
        .status
        .roots
        .iter()
        .find(|r| Path::new(&r.path) == folders[2].canonicalize().unwrap())
        .unwrap()
        .id;
    let scope = vec![third];
    assert_eq!(search(6, &term, scope.clone(), false), 0);
    let aliases = session.expand_term(&data, &prompts, 6, || true).unwrap();
    assert_eq!(aliases, ["道生天合"]);
    assert_eq!(
        search(
            7,
            &format!("{term} OR {}", aliases[0]),
            scope.clone(),
            false
        ),
        1
    );
    assert_eq!(search(8, "xhcl", scope.clone(), false), 0);
    assert_eq!(
        session.expand_term(&data, &prompts, 8, || true).unwrap(),
        ["星河材料"]
    );
    assert_eq!(search(9, "dsth -供应商", scope.clone(), false), 0);
    assert!(
        session
            .expand_term(&data, &prompts, 9, || true)
            .unwrap()
            .is_empty()
    );
    assert_eq!(search(10, "DSTH", vec![id, third], false), 2);
    assert_eq!(
        session.expand_term(&data, &prompts, 10, || true).unwrap(),
        ["动态试验台", "道生天合"]
    );
    search(11, "dsth", scope.clone(), true);
    assert!(
        session
            .expand_term(&data, &prompts, 11, || true)
            .unwrap()
            .is_empty()
    );
    search(12, "xhcl", scope, true);
    assert_eq!(
        session.expand_term(&data, &prompts, 12, || true).unwrap(),
        ["星河材料"]
    );
    search(13, "dsth", vec![], false);
    assert_eq!(
        session.expand_term(&data, &prompts, 13, || true).unwrap(),
        ["道生天合"]
    );
    println!("合成项目：dsth 字面命中=0 拼音补搜道生天合=1 文件名 xhcl 补搜星河材料=1 排除后=0");
    println!("合成项目：中英文命中=2 缩写命中=2 补搜全称后=3 跨目录释义冲突补词=0");
}

fn format_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("index");
    let root = tmp.path().join("root");
    fs::create_dir(&root).unwrap();
    drop(store::Writer::create(&data).unwrap());
    indexer::save_project(&data, None, "格式测试".into(), std::slice::from_ref(&root)).unwrap();
    for (name, body) in [
        ("a.NFO", "<p>资料甲</p>"),
        ("b.log", "资料乙"),
        ("c.md", "资料丙"),
        ("d.xyz", "资料丁"),
        ("e.nfo", "<p>资料甲</p>"),
        (".hidden.nfo", "隐藏"),
    ] {
        fs::write(root.join(name), body).unwrap();
    }
    let settings = data.join("settings.json");
    let mut monitor = indexer::Monitor::start(&data).unwrap();
    let mut sender = monitor.take_sender().unwrap();
    let first = monitor.next_report().unwrap();
    let project = open(&data).status.project_id.unwrap();
    assert_eq!(first.indexed, 2);
    let stats = serde_json::to_value(&first.unknown[&project]).unwrap();
    assert_eq!(
        stats,
        serde_json::json!([{"ext":"nfo","count":2},{"ext":"xyz","count":1}])
    );
    let body = || {
        let db = store::Reader::open(&data).unwrap();
        let row = db
            .files()
            .unwrap()
            .into_iter()
            .find(|r| r.meta.relative == "a.NFO")
            .unwrap();
        db.document(row.text_id.unwrap()).unwrap().text
    };
    fs::write(&settings, r#"{"formats":{"nfo":"txt","log":"ignore"}}"#).unwrap();
    sender.send(indexer::Control::FormatsChanged).unwrap();
    let text = monitor.next_report().unwrap();
    assert_eq!(
        (text.indexed, text.removed, text.parsed, text.reused),
        (3, 1, 1, 1)
    );
    assert_eq!(text.unknown[&project].len(), 1);
    assert!(body().contains("<p>"));
    assert_eq!(query(&open(&data), 1, &[]).len(), 3);
    assert_eq!(indexer::temporary_files(&root, &data).unwrap().0.len(), 3);
    fs::write(&settings, r#"{"formats":{"nfo":"html","log":"ignore"}}"#).unwrap();
    sender.send(indexer::Control::FormatsChanged).unwrap();
    let html = monitor.next_report().unwrap();
    assert_eq!((html.parsed, html.reused), (1, 1));
    assert_eq!(body().trim(), "资料甲");
    drop(sender);
    drop(monitor);
    let again = indexer::index(&data).unwrap();
    assert_eq!((again.parsed, again.reused), (0, 0));
    fs::write(&settings, r#"{"formats":{"nfo":"ignore","xyz":"docx"}}"#).unwrap();
    let failed = indexer::index(&data).unwrap();
    assert_eq!((failed.failed, failed.removed), (1, 2));
    assert_eq!(indexer::index(&data).unwrap().parsed, 0);
    fs::write(&settings, r#"{"formats":{"xyz":"txt"}}"#).unwrap();
    let fixed = indexer::index(&data).unwrap();
    assert_eq!((fixed.failed, fixed.indexed, fixed.parsed), (0, 3, 1));
    assert_eq!(fixed.unknown[&project][0].count, 2);
    assert_eq!(query(&open(&data), 1, &[]).len(), 3);
    assert!(root.join("a.NFO").is_file());
    println!(
        "格式映射：初始未识别=3 新增=2 忽略=1 解析=1 复用=1 切换解析器=1 重启重解析=0 失败恢复=1"
    );
}

fn format_counts() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("index");
    let parent = tmp.path().join("parent");
    let child = parent.join("child");
    fs::create_dir_all(&child).unwrap();
    indexer::index(&data).unwrap();
    fs::write(parent.join("a.abc"), "").unwrap();
    fs::write(child.join("b.ABC"), "").unwrap();
    fs::write(child.join("c.bin"), "").unwrap();
    fs::write(child.join("~$tmp.bin"), "").unwrap();
    indexer::save_project(&data, None, "父目录".into(), std::slice::from_ref(&parent)).unwrap();
    let parent_id = open(&data).status.project_id.unwrap();
    indexer::save_project(&data, None, "嵌套".into(), &[parent, child.clone()]).unwrap();
    let both_id = open(&data).status.project_id.unwrap();
    indexer::save_project(&data, None, "子目录".into(), std::slice::from_ref(&child)).unwrap();
    let session = open(&data);
    let child_id = session.status.project_id.unwrap();
    indexer::update_excludes(&data, session.status.roots[0].id, &["*.bin".into()]).unwrap();
    let mut monitor = indexer::Monitor::start(&data).unwrap();
    let first = monitor.next_report().unwrap();
    assert_eq!(first.unknown[&parent_id].len(), 2);
    assert_eq!(first.unknown[&both_id].len(), 1);
    assert_eq!(first.unknown[&both_id][0].count, 2);
    assert_eq!(first.unknown[&child_id][0].count, 1);
    fs::write(child.join("d.abc"), "").unwrap();
    let changed = monitor.next_report().unwrap();
    assert_eq!(changed.unknown[&both_id][0].count, 3);
    assert_eq!(changed.unknown[&child_id][0].count, 2);
    assert_eq!(changed.parsed, 0);
    println!("未识别统计：项目=3 嵌套去重、排除和纯计数更新通过");
}

fn image_alias() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("index");
    let root = tmp.path().join("files");
    fs::create_dir(&root).unwrap();
    let path = root.join("资料.raster");
    // 1 × 1 的 24 位 BMP，最后一行补齐到 4 字节。
    let mut bmp = [0u8; 58];
    bmp[..2].copy_from_slice(b"BM");
    for (offset, value) in [
        (2, 58),
        (10, 54),
        (14, 40),
        (18, 1),
        (22, 1),
        (26, 1),
        (28, 24),
        (34, 4),
    ] {
        bmp[offset] = value;
    }
    fs::write(&path, bmp).unwrap();
    indexer::add_root(&data, &root).unwrap();
    fs::write(
        data.join("settings.json"),
        r#"{"formats":{"raster":"bmp"}}"#,
    )
    .unwrap();
    let mut monitor = indexer::Monitor::start(&data).unwrap();
    let report = monitor.next_report().unwrap();
    assert_eq!(report.parsed, 0);
    let session = open(&data);
    assert_eq!(session.status.roots[0].images, 1);
    let hits = session
        .search(&SearchRequest {
            query_id: 1,
            spec: rabsou::SearchSpec {
                text: "资料".into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].ext, "raster");
    assert_eq!(hits[0].preview_ext.as_deref(), Some("bmp"));
    let kind = session.formats.for_path(&path).unwrap();
    let rendered = indexer::PageRenderer::default()
        .render_as(
            &indexer::PageRequest {
                picture: None,
                target: None,
                path,
                hash: None,
                page: 0,
                scale: 1.,
            },
            kind,
        )
        .unwrap();
    assert_eq!(rendered.count, 1);
    assert!(rendered.webp.starts_with(b"RIFF"));
    println!("图片别名：原扩展名保留=1 首轮待识别=1 子进程渲染=1");
}
