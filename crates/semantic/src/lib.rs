// SPDX-License-Identifier: AGPL-3.0-only
//! 问题转换只接收问题和本地日历日期。调用方注入对话服务，模型不能指定目录、工具或正则表达式。
mod rewrite;
pub use rewrite::{Plan, interpret};
mod chunks;
pub use chunks::{quantize, split};
pub mod build;
pub mod recall;
