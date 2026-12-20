// SPDX-License-Identifier: AGPL-3.0-only
use rabsou::{SearchEvent, SearchRequest, SearchSpec, Temporary};
use std::{
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant},
};

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let path = args.next().unwrap();
    let data = args.next().unwrap();
    let mut req = SearchRequest {
        query_id: 1,
        spec: SearchSpec {
            text: "adhocTest".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let start = Instant::now();
    let temp = Temporary::open(&path, &data, 1, |_| {}, || {}).unwrap();
    assert_eq!(temp.session.status.indexed, 10000);
    let mut first = None;
    temp.session.stream(&req, |event| {
        if let SearchEvent::Batch { hits, .. } = event
            && !hits.is_empty()
        {
            first = Some(start.elapsed());
            return false;
        }
        true
    });
    let elapsed = first.unwrap();
    let cancel = Instant::now();
    drop(temp);
    let stopped = cancel.elapsed();
    println!(
        "文档=10000 首批={}ms 取消并回收子进程={}ms",
        elapsed.as_millis(),
        stopped.as_millis()
    );
    assert!(elapsed < Duration::from_secs(3) && stopped < Duration::from_secs(1));
    let temp = Temporary::open(&path, &data, 2, |_| {}, || {}).unwrap();
    let hits = temp.session.search(&req).unwrap();
    assert_eq!(hits.len(), 10000);
    for ext in ["txt", "md", "html", "rtf", "docx"] {
        assert_eq!(hits.iter().filter(|h| h.ext == ext).count(), 2000);
    }
    req.query_id += 1;
    req.spec.text = "CacheReuse".into();
    let again = temp.session.search(&req).unwrap();
    assert_eq!(hits.len(), again.len());
    assert!(
        temp.session
            .preview(2, again[0].file_id, Default::default())
            .unwrap()
            .unwrap()
            .text
            .contains("CacheReuse")
    );
    println!("换词复用={} 预览通过", again.len());
    ExitCode::SUCCESS
}
