// SPDX-License-Identifier: AGPL-3.0-only
//! 问题转换与检索词扩展。调用方注入对话服务，模型不能指定目录、工具或正则表达式。
mod rewrite;
pub use rewrite::{Plan, interpret, smart_query};
mod chunks;
pub mod expansion;
pub use chunks::{quantize, split};
pub mod build;
pub mod recall;
