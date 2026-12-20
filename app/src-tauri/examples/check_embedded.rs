// SPDX-License-Identifier: AGPL-3.0-only
//! 读取 check_embedded.py 的临时索引，逐图核对桌面端预览和命中框。
use rabsou::{SearchRequest, Session};
use std::{path::PathBuf, process::ExitCode, sync::Arc};

fn verify() -> Result<(), &'static str> {
    let data = PathBuf::from(std::env::args_os().nth(1).ok_or("缺少测试库")?);
    let session = Arc::new(Session::open(&data, 1, 0)?);
    let hits = session.search(&SearchRequest {
        query_id: 1,
        spec: rabsou::SearchSpec {
            text: "测试资料".into(),
            ..Default::default()
        },
        ..Default::default()
    })?;
    assert_eq!(hits.len(), 10);
    let mut checked = 0;
    for hit in hits {
        let preview = session
            .preview(1, hit.file_id, Default::default())?
            .unwrap();
        let positions: Vec<_> = preview
            .locs
            .iter()
            .filter(|l| l.kind == "embedded")
            .map(|l| l.page.unwrap())
            .collect();
        assert_eq!(positions, [0, 1, 2, 3, 4]);
        for page in positions {
            let image = session.page_image(Some(1), hit.file_id, page, 1.)?;
            assert_eq!(image.count, 1);
            assert_eq!(image.webp.get(8..12), Some(&b"WEBP"[..]));
            let marks = session.page_marks(1, hit.file_id, page, 1.)?;
            assert_eq!(marks.len(), 1);
            let b = &marks[0];
            assert_eq!(b.ordinal, page as usize);
            assert!(
                b.w > 0.
                    && b.h > 0.
                    && b.x >= 0.
                    && b.y >= 0.
                    && b.x + b.w <= 1.001
                    && b.y + b.h <= 1.001
            );
            checked += 1;
        }
    }
    println!("桌面预览文档=10 原图渲染={checked} 命中框={checked}");
    Ok(())
}

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    match verify() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
