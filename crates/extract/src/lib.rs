// SPDX-License-Identifier: AGPL-3.0-only
//! 解析子进程内的文件提取入口。每个进程按需加载一个 PDFium 实例。
pub mod archive;
mod embedded;
pub mod heif;
pub use embedded::{Picture, Pictures, picture_bytes, useful_picture};
mod layout;
mod pdf;
mod picture;
mod source;
pub use layout::recognized;
pub use picture::{picture_rgb, render_image};
pub use source::Source;

pub use pdf::{GlyphBox, PdfParser, RenderedPage};
use serde::{Deserialize, Serialize};
use text::CanonicalText;

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct PageStats {
    pub no_text: bool,
    pub garbled: bool,
    pub needs_ocr: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Extracted {
    pub document: CanonicalText,
    pub pages: Vec<PageStats>,
    pub joins: usize,
    pub pictures: Vec<Picture>,
    pub skipped_pictures: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Failure {
    Deferred,
    Password,
    Corrupt,
    ImageLimit,
    Codec,
    Limit,
    Ocr,
    Timeout,
    Crashed,
    Unsupported,
    Empty,
    Io,
}

pub mod iwork;
mod office;
mod plain;
mod rich;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
pub enum Kind {
    Image,
    Pdf,
    Office,
    Legacy,
    Html,
    Rtf,
    Eml,
    Epub,
    Ofd,
    Odf,
    Ipynb,
    Xmind,
    Mobi,
    Chm,
    Iwork,
    Archive,
    Plain,
}

/// 已接入的解析器及其扩展名。无扩展名的特殊文件名由 for_path 处理。
pub const BUILTINS: &[(Kind, &[&str])] = &[
    (
        Kind::Image,
        &[
            "png", "jpg", "jpeg", "bmp", "webp", "tif", "tiff", "heic", "heif", "hif",
        ],
    ),
    (Kind::Pdf, &["pdf"]),
    (Kind::Archive, &["zip", "7z"]),
    (Kind::Html, &["html", "htm", "xhtml"]),
    (Kind::Rtf, &["rtf"]),
    (Kind::Eml, &["eml"]),
    (Kind::Epub, &["epub"]),
    (Kind::Ipynb, &["ipynb"]),
    (Kind::Xmind, &["xmind"]),
    (Kind::Mobi, &["mobi", "azw", "azw3"]),
    (Kind::Chm, &["chm"]),
    (Kind::Iwork, &["pages", "numbers", "key"]),
    (Kind::Ofd, &["ofd"]),
    (Kind::Odf, &["odt", "ott", "ods", "ots", "odp", "otp"]),
    (
        Kind::Legacy,
        &["doc", "xls", "ppt", "wps", "et", "dps", "wpt", "ett", "dpt"],
    ),
    (
        Kind::Office,
        &[
            "docx", "docm", "dotx", "dotm", "xlsx", "xlsm", "xltx", "xltm", "xlsb", "pptx", "pptm",
            "potx", "potm", "ppsx", "ppsm",
        ],
    ),
    (
        Kind::Plain,
        &[
            "txt",
            "md",
            "markdown",
            "rst",
            "csv",
            "tsv",
            "json",
            "jsonc",
            "jsonl",
            "xml",
            "log",
            "yaml",
            "yml",
            "toml",
            "ini",
            "cfg",
            "conf",
            "properties",
            "sql",
            "tex",
            "vue",
            "svelte",
            "css",
            "scss",
            "less",
            "js",
            "mjs",
            "cjs",
            "jsx",
            "ts",
            "tsx",
            "py",
            "pyi",
            "rs",
            "java",
            "kt",
            "kts",
            "swift",
            "go",
            "c",
            "cc",
            "h",
            "hh",
            "cxx",
            "cpp",
            "hpp",
            "cs",
            "m",
            "mm",
            "php",
            "rb",
            "pl",
            "lua",
            "scala",
            "r",
            "dart",
            "sh",
            "bash",
            "zsh",
            "fish",
            "ps1",
            "bat",
            "cmd",
            "asm",
            "proto",
            "gradle",
            "cmake",
            "ex",
            "exs",
            "jl",
            "hs",
            "f90",
        ],
    ),
];

impl Kind {
    pub const ALL: [Self; 17] = [
        Self::Image,
        Self::Pdf,
        Self::Office,
        Self::Plain,
        Self::Legacy,
        Self::Html,
        Self::Rtf,
        Self::Eml,
        Self::Epub,
        Self::Ofd,
        Self::Odf,
        Self::Ipynb,
        Self::Xmind,
        Self::Mobi,
        Self::Chm,
        Self::Iwork,
        Self::Archive,
    ];

    pub fn for_path(path: &std::path::Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        if [
            "Makefile",
            "Dockerfile",
            "CMakeLists.txt",
            "Jenkinsfile",
            "Rakefile",
            "Gemfile",
        ]
        .iter()
        .any(|s| name.eq_ignore_ascii_case(s))
        {
            return Some(Self::Plain);
        }
        Self::for_extension(&path.extension()?.to_str()?.to_ascii_lowercase())
    }

    /// 目标扩展名始终从内置表解析，别名之间不递归引用。
    pub fn for_extension(ext: &str) -> Option<Self> {
        BUILTINS
            .iter()
            .find(|(_, names)| names.contains(&ext))
            .map(|(kind, _)| *kind)
    }

    pub fn parser(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Pdf => "pdf",
            Self::Html => "html",
            Self::Rtf => "rtf",
            Self::Eml => "eml",
            Self::Epub => "epub",
            Self::Ofd => "ofd",
            Self::Ipynb => "ipynb",
            Self::Xmind => "xmind",
            Self::Mobi => "mobi",
            Self::Chm => "chm",
            Self::Iwork => "iwork",
            Self::Odf => "odf",
            Self::Archive => "archive",
            Self::Office => "office",
            Self::Legacy => "legacy",
            Self::Plain => "plain",
        }
    }

    pub fn version(self) -> u32 {
        if self == Self::Archive {
            3
        } else if matches!(self, Self::Pdf | Self::Office | Self::Legacy) {
            2
        } else {
            1
        }
    }
}

pub fn read_document(path: &std::path::Path, kind: Kind) -> Result<Extracted, Failure> {
    read_as(path, kind, None)
}

pub fn read_as(
    path: &std::path::Path,
    kind: Kind,
    target: Option<&str>,
) -> Result<Extracted, Failure> {
    read_source(Source::Path(path), kind, target, true)
}

fn read_source(
    source: Source<'_>,
    kind: Kind,
    target: Option<&str>,
    collect_pictures: bool,
) -> Result<Extracted, Failure> {
    let mut pictures = Vec::new();
    let mut skipped_pictures = 0;
    let document = match kind {
        Kind::Image => {
            if target
                .or_else(|| source.name().extension()?.to_str())
                .is_some_and(heif::matches)
            {
                heif::probe(source)?
            }
            return Ok(Extracted {
                document: CanonicalText::default(),
                pages: vec![PageStats {
                    no_text: true,
                    needs_ocr: true,
                    garbled: false,
                }],
                joins: 0,
                pictures,
                skipped_pictures,
            });
        }
        Kind::Office | Kind::Legacy => office::read(
            source,
            target,
            collect_pictures,
            &mut pictures,
            &mut skipped_pictures,
        )?,
        Kind::Plain => plain::read(source)?,
        Kind::Ipynb
        | Kind::Xmind
        | Kind::Mobi
        | Kind::Chm
        | Kind::Html
        | Kind::Eml
        | Kind::Rtf
        | Kind::Epub
        | Kind::Ofd
        | Kind::Odf => rich::read(source, kind)?,
        Kind::Iwork => return iwork::read(source, target, None),
        Kind::Pdf | Kind::Archive => return Err(Failure::Unsupported),
    };
    if pictures.is_empty() && document.text.trim().is_empty() {
        return Err(Failure::Empty);
    }
    Ok(Extracted {
        document,
        pictures,
        skipped_pictures,
        pages: Vec::new(),
        joins: 0,
    })
}
