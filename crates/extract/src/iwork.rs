// SPDX-License-Identifier: AGPL-3.0-only
//! iWork 单文件、包目录与内嵌 Index.zip 共用同一条部件读取路径。
mod iwa;

use crate::{Extracted, Failure, Kind, PdfParser, RenderedPage, Source, source::Input};
use Failure::{Corrupt, Limit, Password};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use zip::ZipArchive;

const MAX_PARTS: usize = 10_000;
const MAX_PART: usize = 128 << 20;
const MAX_BYTES: usize = 256 << 20;

/// 只遍历真实目录和普通文件，按名称排序使目录摘要与枚举顺序无关。
pub fn files(path: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut result = Vec::new();
    let mut stack = vec![path.to_owned()];
    let mut count = 0;
    while let Some(dir) = stack.pop() {
        for child in fs::read_dir(dir)? {
            count += 1;
            if count > MAX_PARTS {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            let child = child?;
            let kind = child.file_type()?;
            if kind.is_dir() {
                stack.push(child.path())
            }
            if kind.is_file() {
                result.push(child.path())
            }
        }
    }
    result.sort();
    Ok(result)
}

struct Book {
    parts: Vec<String>,
    source: Storage,
}

enum Storage {
    Zip(ZipArchive<Box<dyn Input>>),
    Directory(Vec<PathBuf>),
}

fn zip_failure(error: zip::result::ZipError) -> Failure {
    match error {
        zip::result::ZipError::UnsupportedArchive(_) => Failure::Unsupported,
        _ => Corrupt,
    }
}

impl Book {
    fn open(source: Source<'_>) -> Result<Self, Failure> {
        if let Source::Path(path) = &source
            && path.symlink_metadata().is_ok_and(|m| m.is_dir())
        {
            let children = files(path).map_err(|_| Failure::Io)?;
            let parts = children
                .iter()
                .map(|p| {
                    p.strip_prefix(path)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/")
                })
                .collect();
            return Ok(Self {
                parts,
                source: Storage::Directory(children),
            });
        }
        let mut zip = ZipArchive::new(source.reader()?).map_err(zip_failure)?;
        if zip.len() > MAX_PARTS {
            return Err(Limit);
        }
        let mut parts = Vec::new();
        for n in 0..zip.len() {
            let part = zip.by_index_raw(n).map_err(zip_failure)?;
            // 旧版 iWork 的两个私有方法编号没有对应的 ZIP 常量。
            #[expect(deprecated, reason = "读取旧版 iWork 私有编号")]
            if part.encrypted()
                || matches!(
                    part.compression(),
                    zip::CompressionMethod::Unsupported(25451 | 25452)
                )
            {
                return Err(Password);
            }
            parts.push(part.name().map_err(|_| Corrupt)?.into_owned());
        }
        Ok(Self {
            parts,
            source: Storage::Zip(zip),
        })
    }

    fn find(&self, suffix: &str) -> Option<usize> {
        self.parts.iter().position(|name| {
            name == suffix || name.strip_suffix(suffix).is_some_and(|s| s.ends_with('/'))
        })
    }

    fn read(&mut self, index: usize, budget: &mut usize) -> Result<Vec<u8>, Failure> {
        let reader: Box<dyn Read + '_> = match &mut self.source {
            Storage::Directory(paths) => {
                let path = &paths[index];
                if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
                    return Err(Failure::Io);
                }
                Box::new(fs::File::open(path).map_err(|_| Failure::Io)?)
            }
            Storage::Zip(zip) => Box::new(zip.by_index(index).map_err(zip_failure)?),
        };
        let mut data = Vec::new();
        let cap = MAX_PART.min(*budget);
        reader
            .take(cap as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|_| Corrupt)?;
        if data.len() > cap {
            return Err(Limit);
        }
        *budget -= data.len();
        Ok(data)
    }

    fn preview(&mut self) -> Result<Source<'static>, Failure> {
        let mut budget = MAX_PART;
        for name in [
            "QuickLook/Preview.pdf",
            "preview.jpg",
            "QuickLook/Preview.jpg",
            "QuickLook/Thumbnail.jpg",
            "QuickLook/Thumbnail.png",
            "preview.png",
        ] {
            if let Some(n) = self.find(name) {
                return Ok(Source::Bytes {
                    name,
                    data: self.read(n, &mut budget)?,
                });
            }
        }
        Err(Failure::Empty)
    }
}

fn slide(name: &str, bare_first: bool) -> Option<u32> {
    let stem = name.rsplit('/').next()?.strip_suffix(".iwa")?;
    if stem == "Slide" {
        return Some(0);
    }
    let n = stem.strip_prefix("Slide-")?.parse::<u32>().ok()?;
    // 含 Slide.iwa 的旧文件从无后缀的首页起算。其他文件把部件号转为零基位置。
    (n < u32::MAX).then_some(if bare_first { n } else { n.saturating_sub(1) })
}

pub(super) fn read(
    source: Source<'_>,
    target: Option<&str>,
    pdf: Option<&PdfParser>,
) -> Result<Extracted, Failure> {
    let pages = target
        .or_else(|| source.name().extension()?.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("pages"));
    let mut outer = Book::open(source)?;
    let mut budget = MAX_BYTES;
    let mut inner;
    let book = if let Some(n) = outer.find("Index.zip") {
        inner = Book::open(Source::Bytes {
            name: "Index.zip",
            data: outer.read(n, &mut budget)?,
        })?;
        &mut inner
    } else {
        &mut outer
    };
    let bare_first = book.find("Slide.iwa").is_some();
    let mut selected = book
        .parts
        .iter()
        .enumerate()
        .filter(|(_, part)| {
            part.ends_with(".iwa")
                && (part.starts_with("Index/") || part.contains("/Index/"))
                && !part
                    .rsplit('/')
                    .next()
                    .is_some_and(|s| s.starts_with("MasterSlide"))
        })
        .map(|(i, name)| (slide(name, bare_first), i))
        .collect::<Vec<_>>();
    selected.sort_by_key(|(s, i)| (*s, book.parts[*i].as_str()));
    if selected.is_empty() {
        return outer.preview()?.extract(None, pdf);
    }
    let mut text = iwa::Text::default();
    text.paragraphs = pages;
    let mut expanded = MAX_BYTES;
    for (page, index) in selected {
        let bytes = book.read(index, &mut budget)?;
        text.part(&bytes, &mut expanded, page)?;
        if text.out.is_partial() {
            break;
        }
    }
    let document = text.out.finish();
    if document.text.trim().is_empty() {
        return Err(Failure::Empty);
    }
    Ok(Extracted {
        document,
        pictures: vec![],
        skipped_pictures: 0,
        pages: vec![],
        joins: 0,
    })
}

pub fn render(
    path: &Path,
    parser: Option<&PdfParser>,
    page: u32,
    scale: f32,
) -> Result<RenderedPage, Failure> {
    let source = Book::open(Source::Path(path))?.preview()?;
    let image = source.kind(None) == Some(Kind::Image);
    source.render(image, parser, page, scale)
}
