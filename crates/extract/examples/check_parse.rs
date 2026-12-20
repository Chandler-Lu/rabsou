// SPDX-License-Identifier: AGPL-3.0-only
//! 供新旧版本共用。生成语料与公开语料分别计时，校验正文摘要，输出只含统计数据。
use extract::{Kind, PdfParser, read_document};
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    time::Instant,
};

fn markdown(root: &Path, paths: &mut Vec<PathBuf>) -> Result<(), &'static str> {
    for entry in fs::read_dir(root).map_err(|_| "语料目录不可读")? {
        let item = entry.map_err(|_| "无法读取目录条目")?;
        let kind = item.file_type().map_err(|_| "无法读取文件类型")?;
        if kind.is_dir() {
            markdown(&item.path(), paths)?;
        } else if kind.is_file() && item.path().extension().is_some_and(|s| s == "md") {
            paths.push(item.path());
        }
    }
    Ok(())
}

fn measure(pdf: &PdfParser, label: &str, paths: &[PathBuf]) -> Result<(), &'static str> {
    let mut digest = DefaultHasher::new();
    let mut elapsed = std::time::Duration::ZERO;
    let mut bytes = 0;
    for file in paths {
        let start = Instant::now();
        let kind = Kind::for_path(file).ok_or("未识别")?;
        let result = if kind == Kind::Pdf {
            pdf.extract(file)
        } else {
            read_document(file, kind)
        }
        .map_err(|_| "提取失败")?;
        elapsed += start.elapsed();
        bytes += result.document.text.len();
        result.document.text.hash(&mut digest);
    }
    println!(
        "{label} {} {bytes} {} {}",
        paths.len(),
        digest.finish(),
        elapsed.as_micros()
    );
    Ok(())
}

fn main() -> Result<(), &'static str> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let pdf = PdfParser::load(&args.next().ok_or("缺少动态库")?).map_err(|_| "加载失败")?;
    let pdfs = args.next().ok_or("缺少 PDF 目录")?;
    let docs = args.next().ok_or("缺少 Office 目录")?;
    let mut paths = vec![];
    markdown(&args.next().ok_or("缺少公开语料")?, &mut paths)?;
    paths.sort();
    if paths.len() != 9734 {
        return Err("公开文档数量有误");
    }
    measure(&pdf, "md", &paths)?;
    paths.clear();
    for prefix in ["office", "gov", "chrome", "twocol"] {
        paths.extend((0..30).map(|i| pdfs.join(format!("{prefix}_{i:02}.pdf"))));
    }
    measure(&pdf, "pdf", &paths)?;
    paths.clear();
    for ext in ["docx", "xlsx", "pptx", "doc", "xls", "ppt"] {
        paths.extend((0..30).map(|i| docs.join(format!("{i:02}.{ext}"))));
    }
    measure(&pdf, "office", &paths)
}
