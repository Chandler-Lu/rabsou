// SPDX-License-Identifier: AGPL-3.0-only
//! 解析子进程内的文件提取入口。每个进程按需加载一个 PDFium 实例。
mod layout;
mod pdf;
mod picture;
pub use layout::recognized;
pub use picture::render_image;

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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Failure {
    Deferred,
    Password,
    Corrupt,
    ImageLimit,
    Ocr,
    Timeout,
    Crashed,
    Unsupported,
    Empty,
    Io,
}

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
    Plain,
}

impl Kind {
    pub const ALL: [Self; 10] = [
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
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "bmp" | "webp" | "tif" | "tiff" => Some(Self::Image),
            "pdf" => Some(Self::Pdf),
            "html" | "htm" | "xhtml" => Some(Self::Html),
            "rtf" => Some(Self::Rtf),
            "eml" => Some(Self::Eml),
            "epub" => Some(Self::Epub),
            "ofd" => Some(Self::Ofd),
            "doc" | "xls" | "ppt" | "wps" | "et" | "dps" => Some(Self::Legacy),
            "docx" | "xlsx" | "pptx" => Some(Self::Office),
            "txt" | "md" | "markdown" | "rst" | "csv" | "tsv" | "json" | "jsonc" | "jsonl"
            | "xml" | "log" | "yaml" | "yml" | "toml" | "ini" | "cfg" | "conf" | "properties"
            | "sql" | "tex" | "vue" | "svelte" | "css" | "scss" | "less" | "js" | "mjs" | "cjs"
            | "jsx" | "ts" | "tsx" | "py" | "pyi" | "rs" | "java" | "kt" | "kts" | "swift"
            | "go" | "c" | "cc" | "h" | "hh" | "cxx" | "cpp" | "hpp" | "cs" | "m" | "mm"
            | "php" | "rb" | "pl" | "lua" | "scala" | "r" | "dart" | "sh" | "bash" | "zsh"
            | "fish" | "ps1" | "bat" | "cmd" | "asm" | "proto" | "gradle" | "cmake" | "ex"
            | "exs" | "jl" | "hs" | "f90" => Some(Self::Plain),
            _ => None,
        }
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
            Self::Office => "office",
            Self::Legacy => "legacy",
            Self::Plain => "plain",
        }
    }

    pub fn version(self) -> u32 {
        if self == Self::Pdf { 2 } else { 1 }
    }
}

pub fn read_document(path: &std::path::Path, kind: Kind) -> Result<Extracted, Failure> {
    let document = match kind {
        Kind::Image => {
            return Ok(Extracted {
                document: CanonicalText::default(),
                pages: vec![PageStats {
                    no_text: true,
                    needs_ocr: true,
                    garbled: false,
                }],
                joins: 0,
            });
        }
        Kind::Office | Kind::Legacy => office::read(path)?,
        Kind::Plain => plain::read(path)?,
        Kind::Html | Kind::Eml | Kind::Rtf | Kind::Epub | Kind::Ofd => rich::read(path, kind)?,
        Kind::Pdf => return Err(Failure::Unsupported),
    };
    if document.text.trim().is_empty() {
        return Err(Failure::Empty);
    }
    Ok(Extracted {
        document,
        pages: Vec::new(),
        joins: 0,
    })
}
