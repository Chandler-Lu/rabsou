// SPDX-License-Identifier: AGPL-3.0-only
//! 规范文本、位置表和索引规范化。只做纯计算。
mod canonical;
mod index;
mod radicals;

pub use canonical::{CanonicalText, Loc, MAX_TEXT_BYTES, Span, TextBuilder};
pub use index::{
    NORM_VERSION, fold, halfwidth, index_text, is_cjk, is_hspace, simple_fold, trigrams,
};

#[cfg(test)]
mod tests;
