// SPDX-License-Identifier: AGPL-3.0-only
//! 只遍历 ONNX 里可能包含张量的字段。跳过原始权重，检查和加载使用同一份内存。
use crate::models::Result;
use prost::encoding::{DecodeContext, WireType, decode_key, decode_varint, skip_field};

const BAD: &str = "ONNX 模型格式无效";
const EXTERNAL: &str = "模型引用了外部数据文件，请使用单文件 ONNX 模型";

#[derive(Clone, Copy)]
enum Message {
    Model,
    Graph,
    Training,
    Function,
    Node,
    Attribute,
    Sparse,
    Tensor,
}

// 字段号取自 onnx/onnx.proto，覆盖嵌套子图、函数、稀疏权重和训练图。
fn inspect(mut bytes: &[u8], parent: Message, depth: usize) -> Result<()> {
    use Message::*;
    if depth > 64 {
        return Err(BAD);
    }
    while !bytes.is_empty() {
        let (tag, wire) = decode_key(&mut bytes).map_err(|_| BAD)?;
        let child = match (parent, tag) {
            (Model, 7) | (Training, 1 | 2) | (Attribute, 6 | 11) => Graph,
            (Model, 20) => Training,
            (Model, 25) => Function,
            (Graph, 1) | (Function, 7) => Node,
            (Node, 5) | (Function, 11) => Attribute,
            (Graph, 15) | (Attribute, 22 | 23) => Sparse,
            (Graph, 5) | (Sparse, 1 | 2) | (Attribute, 5 | 10) => Tensor,
            (Tensor, 13) => return Err(EXTERNAL),
            (Tensor, 14) => {
                if wire != WireType::Varint || decode_varint(&mut bytes).map_err(|_| BAD)? != 0 {
                    return Err(EXTERNAL);
                }
                continue;
            }
            _ => {
                skip_field(wire, tag, &mut bytes, DecodeContext::default()).map_err(|_| BAD)?;
                continue;
            }
        };
        if wire != WireType::LengthDelimited {
            return Err(BAD);
        }
        let size = decode_varint(&mut bytes).map_err(|_| BAD)?;
        let (nested, rest) = bytes.split_at_checked(size as usize).ok_or(BAD)?;
        inspect(nested, child, depth + 1)?;
        bytes = rest;
    }
    Ok(())
}

pub fn check(bytes: &[u8]) -> Result<()> {
    if bytes.is_empty() {
        return Err(BAD);
    }
    inspect(bytes, Message::Model, 0)
}

pub fn session(bytes: &[u8]) -> Result<ort::session::Session> {
    check(bytes)?;
    if !crate::runtime() {
        return Err("未能加载本地识别运行库");
    }
    let env = oar_ocr::core::inference::initialize_ort_environment().map_err(|_| BAD)?;
    ort::session::Session::builder(&env)
        .map_err(|_| BAD)?
        .with_intra_threads(2)
        .map_err(|_| BAD)?
        .commit_from_memory(bytes)
        .map_err(|_| BAD)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_references_before_runtime_even_in_nested_graphs() {
        for tags in [
            &[7, 5][..],
            &[7, 15, 2],
            &[7, 1, 5, 6, 5],
            &[25, 11, 10],
            &[20, 2, 1, 5, 22, 1],
        ] {
            for (value, expected) in [
                (vec![112, 1], Err(EXTERNAL)),
                (vec![106, 0], Err(EXTERNAL)),
                (vec![74, 2, 112, 1], Ok(())),
            ] {
                let bytes = tags.iter().rev().fold(value, |data, tag| {
                    let mut buf = Vec::new();
                    prost::encoding::encode_key(*tag, WireType::LengthDelimited, &mut buf);
                    buf.push(data.len() as u8);
                    buf.extend(data);
                    buf
                });
                assert_eq!(check(&bytes), expected);
            }
        }
        assert_eq!(check(&[58, 8, 1]), Err(BAD));
    }
}
