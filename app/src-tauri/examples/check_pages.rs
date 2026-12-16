// SPDX-License-Identifier: AGPL-3.0-only
//! 三页合成样本走实际索引和解析子进程。可选参数是供浏览器测试使用的空目录名。
use rabsou::{SearchRequest, Session};
use std::{fmt::Write, fs, path::PathBuf, process::ExitCode, sync::Arc};

fn sample() -> String {
    let mut pdf = "%PDF-1.4\n".to_owned();
    let mut offsets = Vec::new();
    let mut object = |body: &str| {
        offsets.push(pdf.len());
        writeln!(pdf, "{} 0 obj\n{body}\nendobj", offsets.len()).unwrap();
    };
    object("<< /Type /Catalog /Pages 2 0 R >>");
    object("<< /Type /Pages /Kids [4 0 R 6 0 R 8 0 R] /Count 3 >>");
    object("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    for (i, text) in [
        "(Alpha) Tj 0 -60 Td (Bravo) Tj",
        "(Charlie) Tj",
        "(Delta) Tj",
    ]
    .iter()
    .enumerate()
    {
        let rotation = if i == 2 { 90 } else { 0 };
        let content = 5 + 2 * i;
        object(&format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 600] /CropBox [20 20 380 580] /Rotate {rotation} /Resources << /Font << /F1 3 0 R >> >> /Contents {content} 0 R >>"
        ));
        let stream = format!("BT /F1 24 Tf 60 480 Td {text} ET\n");
        object(&format!(
            "<< /Length {} >>\nstream\n{stream}endstream",
            stream.len()
        ));
    }
    let start = pdf.len();
    let size = offsets.len() + 1;
    writeln!(pdf, "xref\n0 {size}\n0000000000 65535 f ").unwrap();
    for offset in offsets {
        writeln!(pdf, "{offset:010} 00000 n ").unwrap();
    }
    writeln!(
        pdf,
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF"
    )
    .unwrap();
    pdf
}

fn verify() -> Result<(), &'static str> {
    let output = std::env::args_os().nth(1).map(PathBuf::from);
    if let Some(dir) = &output {
        fs::create_dir(dir).map_err(|_| "请使用新目录")?;
    }
    let root = tempfile::tempdir().map_err(|_| "无法创建样本目录")?;
    let db = tempfile::tempdir().map_err(|_| "无法创建索引目录")?;
    let path = root.path().join("sample.pdf");
    fs::write(&path, sample()).unwrap();
    let session = Arc::new(Session::build(root.path(), db.path(), 1)?);
    let mut request = SearchRequest {
        query_id: 1,
        regex: true,
        text: "(?s)Alpha.*Charlie|Delta".into(),
        case_sensitive: false,
        word: false,
        name_only: false,
        filter: Default::default(),
        order: Default::default(),
    };
    let hits = session.search(&request)?;
    let hit = hits
        .first()
        .ok_or("样本未命中，请检查示例程序旁的 PDFium")?;
    let id = hit.file_id;
    assert_eq!(hit.count, 2);
    assert!(session.page_image(Some(1), id + 1, 0, 2.).is_err());
    for i in [1, 0, 2] {
        let image = session.page_image(Some(1), id, i, 2.)?;
        assert_eq!(image.count, 3);
        assert_eq!(&image.webp[..4], b"RIFF");
        assert_eq!(&image.webp[8..12], b"WEBP");
        let marks = session.page_marks(1, id, i, 2.)?;
        println!(
            "page={} boxes={} webp={} marks={marks:?}",
            i + 1,
            marks.len(),
            image.webp.len()
        );
        assert_eq!(marks.len(), if i == 0 { 2 } else { 1 });
        for (line, b) in marks.iter().enumerate() {
            assert_eq!(b.ordinal, usize::from(i == 2));
            assert!(b.x >= 0. && b.y >= 0. && b.x + b.w <= 1. && b.y + b.h <= 1.);
            if i == 2 {
                assert!((0.81..0.83).contains(&b.x) && (0.11..0.13).contains(&b.y) && b.h > b.w);
            } else {
                assert!((0.11..0.13).contains(&b.x) && b.w > b.h);
                assert!((b.y - (82. + line as f32 * 60.) / 560.).abs() < 0.005);
            }
        }
        if let Some(dir) = &output {
            fs::write(dir.join(format!("{i}.webp")), &image.webp).unwrap();
            fs::write(
                dir.join(format!("{i}.json")),
                serde_json::to_vec(&marks).unwrap(),
            )
            .unwrap();
        }
    }
    session.release_pages();
    let normal = session.page_marks(1, id, 0, 2.)?;
    let zoom = session.page_marks(1, id, 0, 3.)?;
    assert_eq!(zoom.len(), normal.len());
    assert!((normal[0].x - zoom[0].x).abs() < 0.002);
    request.query_id = 2;
    request.text = "sample".into();
    request.name_only = true;
    assert_eq!(session.search(&request)?.len(), 1);
    assert!(session.page_marks(1, id, 0, 2.).is_err());
    assert!(session.page_marks(2, id, 0, 2.)?.is_empty());
    fs::write(&path, "changed").unwrap();
    assert!(session.page_image(Some(2), id, 0, 2.).is_err());
    fs::remove_file(&path).unwrap();
    assert!(session.page_image(Some(2), id, 0, 2.).is_err());
    assert!(session.preview(2, id, Default::default())?.is_some());
    session.cancel(2);
    assert!(session.page_marks(2, id, 1, 2.).is_err());
    println!("跨行、跨页、旋转、缩放、查询切换、文件变化、离线与取消检查通过");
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
