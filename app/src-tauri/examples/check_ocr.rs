// SPDX-License-Identifier: AGPL-3.0-only
//! 只用 tests/ocr/generate.py 生成的样本，核对真实索引、位置、切换引擎和改名复用。
use ocr::models::{Model, directory};
use rabsou::{SearchRequest, Session};
use std::{collections::BTreeSet, fs, path::PathBuf, process::ExitCode, sync::Arc};

fn verify() -> Result<(), &'static str> {
    let mut args = std::env::args_os().skip(1);
    let source = PathBuf::from(args.next().ok_or("缺少合成样本目录")?);
    let models = PathBuf::from(args.next().ok_or("缺少公开模型目录")?);
    let root = tempfile::tempdir().unwrap();
    let db = tempfile::tempdir().unwrap();
    let folder = root.path();
    let data = db.path();
    let expected = fs::read_to_string(source.join("expected.txt")).unwrap();
    let grams: BTreeSet<_> = expected
        .lines()
        .flat_map(|s| {
            s.chars()
                .collect::<Vec<_>>()
                .windows(4)
                .map(|v| v.iter().collect::<String>())
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(!grams.is_empty());
    for file in ["sample.pdf", "sample.png"] {
        fs::copy(source.join(file), folder.join(file)).unwrap();
    }
    indexer::add_root(data, folder).unwrap();
    let missing = indexer::index(data).unwrap();
    assert!(missing.needs_model && missing.indexed == 0 && missing.failed == 2);
    let mut query_id = 0;
    for model in [Model::Medium, Model::Small, Model::Medium] {
        fs::create_dir_all(directory(data)).unwrap();
        for asset in model.assets() {
            fs::copy(models.join(asset.name), directory(data).join(asset.name)).unwrap();
        }
        assert!(model.verified(data).is_some());
        local_models::select_installed(
            data,
            local_models::Kind::Ocr,
            Some(local_models::ocr_id(model)),
        )?;
        let report = indexer::index(data).unwrap();
        println!(
            "{model:?} 索引={} 失败={} 新识别={} 复用页={}",
            report.indexed, report.failed, report.ocr_pages, report.ocr_reused
        );
        assert_eq!(report.indexed, 2);
        if query_id > grams.len() {
            assert_eq!(report.ocr_reused, 2);
            break;
        }
        let session = Arc::new(Session::open(data, 1, 0)?);
        let mut found = [0usize; 2];
        let mut boxes = 0;
        for term in &grams {
            query_id += 1;
            let request = SearchRequest {
                query_id: query_id as u64,
                spec: rabsou::SearchSpec {
                    text: term.clone(),
                    ..Default::default()
                },
                ..Default::default()
            };
            for hit in session.search(&request)? {
                assert!(hit.count > 0);
                found[usize::from(hit.ext == "pdf")] += 1;
                if term == "高温电解" {
                    let preview = session
                        .preview(request.query_id, hit.file_id, Default::default())?
                        .unwrap();
                    assert!(preview.text.contains(term));
                    assert!(preview.locs.iter().any(|loc| loc.page == Some(0)));
                    let page = session.page_image(Some(request.query_id), hit.file_id, 0, 2.)?;
                    assert_eq!(page.count, 1);
                    let marks = session.page_marks(request.query_id, hit.file_id, 0, 2.)?;
                    assert_eq!(marks.len(), 1);
                    let b = &marks[0];
                    assert!(b.x < 0.10 && b.y < 0.10 && b.w > 0.60 && b.h < 0.10 && b.h > 0.01);
                    boxes += 1;
                }
            }
        }
        println!(
            "四字词={} 图片命中={} 扫描 PDF 命中={} 原图高亮={boxes}",
            grams.len(),
            found[0],
            found[1]
        );
        assert_eq!(boxes, 2);
        assert!(found.iter().all(|v| v * 100 >= grams.len() * 95));
    }
    fs::rename(folder.join("sample.png"), folder.join("renamed.png")).unwrap();
    let report = indexer::index(data).unwrap();
    assert_eq!((report.parsed, report.ocr_pages), (0, 0));
    println!("改名后重新解析=0 重新识别=0");
    // 同一套内置权重使用自定义路径后，必须以新的引擎名独立缓存。
    let [det, rec, dict] = Model::Small.assets().map(|a| models.join(a.name));
    let custom = local_models::add(
        data,
        local_models::CustomModel::Ocr {
            name: "自定义识别".into(),
            det,
            rec,
            dict,
            copy: false,
        },
    )?;
    for (id, new, reused) in [
        (custom.as_str(), 2, 0),
        ("medium", 0, 2),
        (custom.as_str(), 0, 2),
    ] {
        local_models::select_installed(data, local_models::Kind::Ocr, Some(id))?;
        let report = indexer::index(data).unwrap();
        assert_eq!((report.ocr_pages, report.ocr_reused), (new, reused));
        assert_eq!(report.failed, 0);
    }
    println!("自定义引擎首次识别=2 切回内置复用=2 切回自定义复用=2");
    let external_db = tempfile::tempdir().unwrap();
    external(external_db.path(), folder)?;
    Ok(())
}

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    match verify() {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("{reason}");
            ExitCode::FAILURE
        }
    }
}

/// 用真实扫描件和位图走一遍外部识别协议。识别服务的响应由本例构造。
fn external(data: &std::path::Path, folder: &std::path::Path) -> Result<(), &'static str> {
    use indexer::{Control, Monitor, MonitorEvent};
    let id = indexer::add_root(data, folder).unwrap();
    let mut monitor = Monitor::start_with_plan(
        data,
        store::egress::Plan {
            embedded: None,
            image: Some("baidu-basic".into()),
            pdf: Some("mineru-vlm".into()),
            whole: true,
        },
    )
    .unwrap();
    let mut control = monitor.take_sender().unwrap();
    loop {
        match monitor.next_event().unwrap() {
            MonitorEvent::Recognize(..) => panic!("首轮扫描不应请求外部识别"),
            MonitorEvent::Snapshot(report, _) => {
                assert_eq!(report.ocr_pages, 0);
                assert!(!report.needs_model);
                assert_eq!(
                    store::Reader::open(data).unwrap().deferred().unwrap()[&id],
                    (1, 1)
                );
                println!("首轮待深度解析图片=1 扫描件=1 外发请求=0 模型提示=0");
                break;
            }
            _ => {}
        }
    }
    control.send(Control::Deep(vec![id])).unwrap();
    let mut jobs = vec![];
    loop {
        match monitor.next_event().unwrap() {
            MonitorEvent::Recognize(job, _) => {
                let path = indexer::document_path(data, &job).unwrap();
                if let Some(page) = job.page {
                    assert_eq!(job.engine, "baidu-basic");
                    let img = indexer::PageRenderer::default()
                        .render(&indexer::PageRequest {
                            picture: None,
                            target: None,
                            path,
                            page,
                            hash: Some(job.hash),
                            scale: 200. / 72.,
                        })
                        .unwrap();
                    let (png, w, h) = ocr::page_png(&img.webp, egress::Image::Baidu.png_limit(""))?;
                    assert!(w > 15 && h > 15 && w.max(h) <= 4000 && png.starts_with(b"\x89PNG"));
                } else {
                    assert_eq!(job.engine, "mineru-vlm");
                }
                jobs.push(job.engine);
                let rows = serde_json::from_value(
                    serde_json::json!([[{"text":"模拟识别内容","box":[0,0,1,1],"conf":0.95}]]),
                )
                .unwrap();
                control.send(Control::Recognized(Some(rows))).unwrap();
            }
            MonitorEvent::Snapshot(report, _) => {
                assert_eq!(report.ocr_pages, 2);
                break;
            }
            _ => {}
        }
    }
    let session = Arc::new(Session::open(data, 1, 0)?);
    let hits = session.search(&SearchRequest {
        query_id: 1,
        spec: rabsou::SearchSpec {
            text: "模拟识别".into(),
            ..Default::default()
        },
        ..Default::default()
    })?;
    assert_eq!(hits.len(), 2);
    for hit in hits {
        let boxes = session.page_marks(1, hit.file_id, 0, 2.)?;
        assert!(boxes.len() == 1 && boxes[0].w > 0.99 && boxes[0].h > 0.99);
    }
    println!(
        "外部识别模拟，整份 PDF + 图片，真实渲染、索引、整页高亮=2 请求={}",
        jobs.len()
    );
    Ok(())
}
