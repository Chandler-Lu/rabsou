// SPDX-License-Identifier: AGPL-3.0-only
//! 真索引进程、合成工作簿和进程内模拟应答。可指定已安装的高精度模型做五次中断测试。
#[path = "../../../tests/release/personal.rs"]
mod personal;
use indexer::{Control, Monitor, MonitorEvent};
use rust_xlsxwriter::{Image, Workbook};
use std::{
    fs,
    path::Path,
    process::ExitCode,
    time::{Duration, Instant},
};
use store as database;

fn sample(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    sheet.write_string(0, 0, "正文准备完成").unwrap();
    for n in 0..9 {
        let mut pixels = ocr::RgbImage::new(250, 100);
        pixels.fill(255);
        pixels[(1, 1)].0[0] = n.min(7);
        let (png, ..) = ocr::rgb_png(pixels, None).unwrap();
        sheet
            .insert_image(
                2 + u32::from(n) * 8,
                0,
                &Image::new_from_buffer(&png).unwrap(),
            )
            .unwrap();
    }
    book.save(dir.join("sample.xlsx")).unwrap();
}

fn count(data: &Path, term: &str) -> usize {
    let query = search::parse(term, search::Flags::default()).unwrap();
    search::Engine::open(data)
        .unwrap()
        .search(&query)
        .unwrap()
        .len()
}

fn simulated() {
    let base = tempfile::tempdir().unwrap();
    let data = base.path().join("db");
    let root = base.path().join("samples");
    sample(&root);
    let id = indexer::add_root(&data, &root).unwrap();
    indexer::update_root(&data, id, &[], None, Some(true)).unwrap();
    let other = base.path().join("other");
    fs::create_dir(&other).unwrap();
    let next = indexer::add_root(&data, &other).unwrap();
    let mut monitor = Monitor::start_with_plan(
        &data,
        store::egress::Plan {
            embedded: Some("mock".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let mut sender = monitor.take_sender().unwrap();
    let mut visible = false;
    let mut requests = 0;
    let mut stopped = false;
    let mut resumed = false;
    loop {
        match monitor.next_event().unwrap() {
            MonitorEvent::Snapshot(..) if !visible => {
                assert_eq!(count(&data, "正文准备"), 1);
                assert_eq!(count(&data, "识别完成"), 0);
                assert_eq!(
                    store::Reader::open(&data)
                        .unwrap()
                        .recognizing()
                        .unwrap()
                        .len(),
                    1
                );
                visible = true;
            }
            MonitorEvent::Snapshot(..) if stopped && !resumed && count(&data, "新增正文") == 1 =>
            {
                assert_eq!(requests, 1);
                sender.send(Control::RecognitionPause(false)).unwrap();
                resumed = true;
            }
            MonitorEvent::Recognize(job, pixels) => {
                assert!(visible && job.embedded);
                assert_eq!(pixels.unwrap().dimensions(), (250, 100));
                assert_eq!(job.page, Some(requests));
                if requests == 0 {
                    sender.send(Control::RecognitionPause(true)).unwrap();
                } else {
                    assert!(resumed);
                }
                requests += 1;
                sender
                    .send(Control::Recognized(Some(vec![vec![text::OcrLine {
                        text: format!("识别完成{requests}"),
                        rect: [0., 0., 1., 1.],
                        conf: 1.,
                    }]])))
                    .unwrap();
            }
            MonitorEvent::Recognition(_, 9, _, true) if !stopped => {
                stopped = true;
                fs::write(other.join("added.txt"), "新增正文").unwrap();
                sender.send(Control::Rescan(next)).unwrap();
            }
            MonitorEvent::PicturesReady(model, pages, reused) => {
                assert!(!model);
                assert_eq!((pages, reused), (8, 1));
                break;
            }
            _ => {}
        }
    }
    assert!(resumed);
    assert_eq!(requests, 8);
    assert_eq!(count(&data, "识别完成"), 1);
    assert_eq!(count(&data, "正文准备"), 1);
    assert!(
        store::Reader::open(&data)
            .unwrap()
            .recognizing()
            .unwrap()
            .is_empty()
    );
    println!("正文提前可搜=1 暂停期间新正文可搜=1 请求=8 重复图复用=1 图片文字可搜=1");
}

fn interruptions(model_dir: &Path) {
    let base = tempfile::tempdir().unwrap();
    let data = base.path().join("db");
    let root = base.path().join("root");
    sample(&root);
    let folder = indexer::add_root(&data, &root).unwrap();
    indexer::update_root(&data, folder, &[], None, Some(true)).unwrap();
    let assets = ocr::models::directory(&data);
    fs::create_dir_all(&assets).unwrap();
    for asset in ocr::models::Model::Medium.assets() {
        fs::copy(
            ocr::models::directory(model_dir).join(asset.name),
            assets.join(asset.name),
        )
        .unwrap();
    }
    let preserved = personal::seed(&data).unwrap();
    for cut in [1, 2, 3, 4, 5, 0] {
        let mut monitor = Monitor::start(&data).unwrap();
        let _sender = monitor.take_sender().unwrap();
        let started = Instant::now();
        loop {
            assert!(started.elapsed() < Duration::from_secs(120));
            match monitor.next_event().unwrap() {
                MonitorEvent::Recognition(done, 9, _, _) if cut > 0 && done >= cut => {
                    drop(monitor);
                    assert_eq!(personal::snapshot(&data).unwrap(), preserved);
                    assert_eq!(count(&data, "正文准备"), 1);
                    println!("强制中断进度={done} 正文可搜=1");
                    break;
                }
                MonitorEvent::PicturesReady(model, pages, reused) => {
                    assert_eq!(cut, 0);
                    assert_eq!(personal::snapshot(&data).unwrap(), preserved);
                    assert!(!model && reused >= 6 && pages + reused == 9);
                    println!("恢复后识别={pages} 复用={reused} 合计=9");
                    return;
                }
                _ => {}
            }
        }
    }
}

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(180));
        std::process::exit(2);
    });
    simulated();
    if let Some(models) = std::env::var_os("RABSOU_TEST_MODELS") {
        interruptions(Path::new(&models));
    }
    ExitCode::SUCCESS
}
