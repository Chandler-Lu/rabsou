// SPDX-License-Identifier: AGPL-3.0-only
//! 解析子进程内的 PDF 提取入口。每个进程持有一个 PDFium 实例。
mod layout;
mod pdf;

pub use pdf::PdfParser;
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
    Password,
    Corrupt,
    Timeout,
    Crashed,
    Unsupported,
    Empty,
    Io,
}
