// SPDX-License-Identifier: AGPL-3.0-only
//! 依次传入 PDFium 动态库、合成 PDF 的目录和六种 Office 文件的目录。只输出统计数字。
use extract::{PdfParser, Source};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn member(path: &Path) -> Result<Source<'_>, &'static str> {
    Ok(Source::Bytes {
        name: path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("样本名无效")?,
        data: fs::read(path).map_err(|_| "样本读取失败")?,
    })
}

fn main() -> Result<(), &'static str> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let pdf = PdfParser::load(&args.next().ok_or("缺少动态库")?).map_err(|_| "加载失败")?;
    let pdfs = args.next().ok_or("缺少 PDF 目录")?;
    let docs = args.next().ok_or("缺少 Office 目录")?;
    let mut pages = 0;
    let mut renders = 0;
    for prefix in ["office", "gov", "chrome", "twocol"] {
        for i in 0..30 {
            let path = pdfs.join(format!("{prefix}_{i:02}.pdf"));
            let expected = pdf.extract(&path).map_err(|_| "PDF 路径提取失败")?;
            let actual = member(&path)?
                .extract(None, Some(&pdf))
                .map_err(|_| "PDF 内存提取失败")?;
            if serde_json::to_vec(&expected).unwrap() != serde_json::to_vec(&actual).unwrap() {
                return Err("PDF 正文、位置、页状态或换行统计存在差异");
            }
            pages += actual.pages.len();
            if i == 0 {
                for index in [0, actual.pages.len() as u32 - 1] {
                    let file = fs::File::open(&path).map_err(|_| "打开失败")?;
                    let disk = pdf
                        .render(file, index, 0.5)
                        .map_err(|_| "PDF 文件渲染失败")?;
                    let memory = member(&path)?
                        .render(false, Some(&pdf), index, 0.5)
                        .map_err(|_| "PDF 内存渲染失败")?;
                    if serde_json::to_vec(&disk).unwrap() != serde_json::to_vec(&memory).unwrap() {
                        return Err("PDF 图像或字形位置存在差异");
                    }
                    renders += 1;
                }
            }
        }
    }
    println!("PDF 文件=120 页={pages} 预览={renders} 差异=0");
    for ext in ["docx", "xlsx", "pptx", "doc", "xls", "ppt"] {
        for i in 0..30 {
            let path = docs.join(format!("{i:02}.{ext}"));
            let expected = Source::Path(&path)
                .extract(None, None)
                .map_err(|_| "Office 路径提取失败")?;
            let actual = member(&path)?
                .extract(None, None)
                .map_err(|_| "Office 内存提取失败")?;
            if expected.document != actual.document || actual.document.text.is_empty() {
                return Err("Office 正文或位置存在差异");
            }
        }
        println!("{ext} 文件=30 正文及位置差异=0");
    }
    Ok(())
}
