// SPDX-License-Identifier: AGPL-3.0-only
//! 参数依次为 v0.7 发行版命令行、合成资料目录、可选的本地模型数据目录。
use indexer::{Failure, PageRequest, PictureReader, RenderedPage};
use ocr::{Recognizer, models::Model};
use std::{
    path::Path,
    process::{Command, ExitCode, Stdio},
    time::{Duration, Instant},
};

fn compare(old: &Path, path: &Path, count: u32, engine: Option<&Recognizer>) {
    let hash = blake3::hash(&std::fs::read(path).unwrap());
    let request = |picture| PageRequest {
        path: path.into(),
        hash: Some(hash.into()),
        page: 0,
        scale: 1.,
        picture,
        target: None,
    };
    let mut child = Command::new(old)
        .arg("--parser")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let input = child.stdin.as_mut().unwrap();
    let output = child.stdout.as_mut().unwrap();
    let mut reader = PictureReader::new(request(None), count as usize);
    let mut old_time = Duration::ZERO;
    let mut new_time = Duration::ZERO;
    let mut chars = 0;
    for ordinal in 0..count {
        let page = request(Some(ordinal));
        let before = Instant::now();
        ipc::send(input, &page).unwrap();
        let digest: Result<Option<[u8; 32]>, Failure> = ipc::receive(output).unwrap();
        ipc::send(input, &(page, true)).unwrap();
        let render: Result<RenderedPage, Failure> = ipc::receive(output).unwrap();
        let old_pixels = ocr::decode_webp(&render.unwrap().webp).unwrap();
        old_time += before.elapsed();
        let start = Instant::now();
        let key = reader.inspect(ordinal).unwrap();
        let new_pixels = reader.pixels().unwrap();
        new_time += start.elapsed();
        assert!(key.is_some() && key == digest.unwrap());
        assert!(new_pixels == old_pixels);
        if let Some(engine) = engine {
            let lines = |pixels| {
                engine
                    .rgb(pixels)
                    .unwrap()
                    .into_iter()
                    .map(|r| r.text)
                    .collect::<Vec<_>>()
            };
            let original = lines(old_pixels);
            chars += original.iter().map(|s| s.chars().count()).sum::<usize>();
            assert!(original == lines(new_pixels));
        }
    }
    drop(child.stdin.take());
    child.wait().unwrap();
    println!(
        "图片={count} 原版={}ms 新版={}ms 比例={:.2}% 摘要差异=0 像素差异=0",
        old_time.as_millis(),
        new_time.as_millis(),
        100. * new_time.as_secs_f64() / old_time.as_secs_f64()
    );
    if engine.is_some() {
        assert!(chars > 0);
        println!("识别字数={chars} 逐行差异=0");
    }
    assert!(new_time * 10 <= old_time);
}

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let old = Path::new(&args[0]);
    let dir = Path::new(&args[1]);
    let engine = args
        .get(2)
        .map(|p| Recognizer::open(Path::new(p), Model::Medium).unwrap());
    compare(old, &dir.join("slides.pptx"), 70, engine.as_ref());
    compare(old, &dir.join("report.docx"), 45, engine.as_ref());
    ExitCode::SUCCESS
}
