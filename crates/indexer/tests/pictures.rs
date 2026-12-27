// SPDX-License-Identifier: AGPL-3.0-only
//! 从合成工作簿验证顺序取图、缓存跳过、尺寸过滤、源文件变更和单图兼容性。
use indexer::{Failure, PageRenderer, PageRequest, PictureReader};
use rust_xlsxwriter::{Image, Workbook};
use std::process::ExitCode;

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.xlsx");
    let mut workbook = Workbook::new();
    let sheet = workbook.add_worksheet();
    let mut image = ocr::RgbImage::new(200, 100);
    for row in 0..4 {
        if row == 3 {
            image.fill(255);
        }
        let (png, ..) = ocr::rgb_png(image.clone(), None).unwrap();
        let mut pic = Image::new_from_buffer(&png).unwrap();
        if row == 2 {
            pic = pic.set_scale_height(0.1);
        }
        sheet.insert_image(row * 10, 0, &pic).unwrap();
    }
    workbook.save(&path).unwrap();
    let hash = blake3::hash(&std::fs::read(&path).unwrap());
    let request = |picture| PageRequest {
        path: path.clone(),
        hash: Some(hash.into()),
        page: 0,
        scale: 1.,
        picture,
        target: None,
    };
    let doc = indexer::extract_file(path.clone()).unwrap();
    assert_eq!(doc.pictures.len(), 4);
    let mut reader = PictureReader::new(request(None), 4);
    let mut legacy = PageRenderer::default();
    for ordinal in 0..4 {
        let key = reader.inspect(ordinal).unwrap();
        if ordinal == 2 {
            assert!(key.is_none());
            assert!(matches!(reader.pixels(), Err(Failure::Empty)));
            continue;
        }
        let page = request(Some(ordinal));
        assert!(key.is_some() && key == legacy.inspect(&page).unwrap());
        if ordinal == 1 {
            continue;
        }
        let old = legacy.render(&page).unwrap();
        assert!(reader.pixels().unwrap() == ocr::decode_webp(&old.webp).unwrap());
    }
    std::fs::write(&path, b"").unwrap();
    assert!(!indexer::document_unchanged(&path, hash.into()));
    assert_eq!(reader.inspect(0), Err(Failure::Io));
    println!("XLSX 图片=4 缓存跳过=1 装饰图跳过=1 像素差异=0 源文件变化已拒绝");
    ExitCode::SUCCESS
}
