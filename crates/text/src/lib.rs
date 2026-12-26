// SPDX-License-Identifier: AGPL-3.0-only
//! 规范文本、位置表和索引规范化。只做纯计算。
mod canonical;
mod index;
mod radicals;

pub use canonical::{CanonicalText, Loc, MAX_TEXT_BYTES, Span, TextBuilder};
pub use index::{
    NORM_VERSION, fold, frequency_trigrams, halfwidth, index_text, is_cjk, is_hspace, simple_fold,
    trigrams,
};

#[cfg(test)]
mod tests;

/// OCR 文字行。坐标相对原页归一化，顺序为左、上、右、下。
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct OcrLine {
    pub text: String,
    #[serde(rename = "box")]
    pub rect: [f32; 4],
    pub conf: f32,
}
