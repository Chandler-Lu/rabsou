// SPDX-License-Identifier: AGPL-3.0-only
use super::{EmbeddingOptions, Pooling};
use ocr::models::{self, Asset, Model, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const BGE: &str = "bge-small-zh-v1.5";
pub const E5: &str = "multilingual-e5-small";
pub const BUILTINS: [&str; 4] = ["medium", "small", BGE, E5];
pub const UNKNOWN: &str = "未找到指定的本地模型";
const WEIGHTS: &str = "model_int8.onnx";
const TOKENIZER: &str = "tokenizer.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Ocr,
    Embedding,
}

pub fn ocr_model(id: &str) -> Option<Model> {
    match id {
        "medium" => Some(Model::Medium),
        "small" => Some(Model::Small),
        _ => None,
    }
}

pub fn ocr_id(model: Model) -> &'static str {
    match model {
        Model::Medium => "medium",
        Model::Small => "small",
    }
}

pub fn preset(id: &str) -> Result<EmbeddingOptions> {
    let (pooling, query, passage) = match id {
        BGE => (Pooling::Cls, "为这个句子生成表示以用于检索相关文章：", ""),
        E5 => (Pooling::Mean, "query: ", "passage: "),
        _ => return Err(UNKNOWN),
    };
    Ok(EmbeddingOptions {
        pooling,
        query_prefix: query.into(),
        passage_prefix: passage.into(),
        max_tokens: 512,
    })
}

pub struct Builtin {
    pub kind: Kind,
    pub dir: PathBuf,
    pub assets: Vec<Asset>,
}

pub fn builtin(data: &Path, id: &str) -> Result<Builtin> {
    if let Some(model) = ocr_model(id) {
        return Ok(Builtin {
            kind: Kind::Ocr,
            dir: models::directory(data),
            assets: model.assets().to_vec(),
        });
    }
    let assets = match id {
        BGE => vec![
            Asset {
                name: WEIGHTS,
                size: 23_903_394,
                hash: "b9837c19ce154ff0726d398ee77abbc03a7faf0476c6f93016c84e531be7ebb5",
            },
            Asset {
                name: TOKENIZER,
                size: 439_125,
                hash: "48cea5d44424912a6fd1ea647bf4fe50b55ab8b1e5879c3275f80e339e8fae26",
            },
        ],
        E5 => vec![
            Asset {
                name: WEIGHTS,
                size: 118_054_593,
                hash: "4d24e2bc01a447951524466ef533e52944bf48509e6552810bcee1a2711cb02c",
            },
            Asset {
                name: TOKENIZER,
                size: 17_082_730,
                hash: "0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39",
            },
        ],
        _ => return Err(UNKNOWN),
    };
    Ok(Builtin {
        kind: Kind::Embedding,
        dir: data.join("models/embedding").join(id),
        assets,
    })
}
