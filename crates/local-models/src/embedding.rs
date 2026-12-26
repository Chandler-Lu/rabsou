// SPDX-License-Identifier: AGPL-3.0-only
//! 两种分词器共用的 CPU 推理，按实际字元数补齐，返回已归一化的向量。
use ocr::{models::Result, onnx};
use ort::{
    session::{Session, SessionInputValue},
    value::{Tensor, TensorElementType},
};
use serde::{Deserialize, Serialize};
use tokenizers::{Encoding, PostProcessor, Tokenizer, TruncationParams};

const TOKENIZER: &str = "分词器加载或编码失败，请检查 tokenizer.json";
const INPUT: &str = "向量模型的输入名称或类型不兼容";
const OUTPUT: &str = "向量输出与取向量方式不匹配，维度须在 64 到 4096 之间";
const VALUE: &str = "试算得到零向量或非有限数";
const LIMIT: &str = "最大长度须大于特殊字元数且不超过 1024";
const RUN: &str = "向量推理失败，请检查模型和分词器";

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Pooling {
    Cls,
    Mean,
    Sentence,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingOptions {
    pub pooling: Pooling,
    pub query_prefix: String,
    pub passage_prefix: String,
    pub max_tokens: usize,
}

pub struct Embedder {
    session: Session,
    tokenizer: Tokenizer,
    options: EmbeddingOptions,
    pad: u32,
}

impl Embedder {
    pub fn new(model: &[u8], tokenizer: &[u8], options: EmbeddingOptions) -> Result<Self> {
        let session = onnx::session(model)?;
        let names = session
            .inputs()
            .iter()
            .map(|i| i.name())
            .collect::<Vec<_>>();
        if !names.contains(&"input_ids") {
            return Err("缺少 input_ids 输入");
        }
        if !names.contains(&"attention_mask") {
            return Err("缺少 attention_mask 输入");
        }
        if names
            .iter()
            .any(|s| !matches!(*s, "input_ids" | "attention_mask" | "token_type_ids"))
        {
            return Err(INPUT);
        }
        let mut tokenizer = Tokenizer::from_bytes(tokenizer).map_err(|_| TOKENIZER)?;
        let specials = tokenizer
            .get_post_processor()
            .map_or(0, |p| p.added_tokens(false));
        if options.max_tokens <= specials || options.max_tokens > 1024 {
            return Err(LIMIT);
        }
        let pad = tokenizer
            .get_padding()
            .map(|p| p.pad_id)
            .or_else(|| tokenizer.token_to_id("[PAD]"))
            .or_else(|| tokenizer.token_to_id("<pad>"))
            .unwrap_or(0);
        tokenizer
            .with_padding(None)
            .with_truncation(Some(TruncationParams {
                max_length: options.max_tokens,
                ..Default::default()
            }))
            .map_err(|_| TOKENIZER)?;
        Ok(Self {
            session,
            tokenizer,
            options,
            pad,
        })
    }

    pub fn trial(&mut self) -> Result<usize> {
        let passages = self.documents(&["兔搜本地检索", "Find a document on this computer."])?;
        let query = self.query("如何检索？")?;
        if passages.iter().any(|v| v.len() != query.len()) {
            return Err(OUTPUT);
        }
        Ok(query.len())
    }

    pub fn query(&mut self, text: &str) -> Result<Vec<f32>> {
        self.encode(&[text], true)?.pop().ok_or(RUN)
    }

    pub fn documents(&mut self, texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        self.encode(texts, false)
    }

    fn encode(&mut self, texts: &[&str], query: bool) -> Result<Vec<Vec<f32>>> {
        let prefix = if query {
            &self.options.query_prefix
        } else {
            &self.options.passage_prefix
        };
        let mut encoded = texts
            .iter()
            .enumerate()
            .map(|(i, text)| {
                let mut row = self
                    .tokenizer
                    .encode(format!("{prefix}{text}"), true)
                    .map_err(|_| TOKENIZER)?;
                row.take_overflowing();
                if row.is_empty() || row.len() > self.options.max_tokens {
                    return Err(TOKENIZER);
                }
                Ok((i, row))
            })
            .collect::<Result<Vec<_>>>()?;
        encoded.sort_unstable_by_key(|(_, row)| row.len());
        let mut results = vec![Vec::new(); texts.len()];
        for batch in encoded.chunks(16) {
            self.run(batch, &mut results)?;
        }
        Ok(results)
    }

    fn run(&mut self, batch: &[(usize, Encoding)], results: &mut [Vec<f32>]) -> Result<()> {
        let width = batch.last().ok_or(RUN)?.1.len();
        let shape = [batch.len(), width];
        let mut inputs = Vec::new();
        for input in self.session.inputs() {
            let mut data = Vec::with_capacity(batch.len() * width);
            let pad = if input.name() == "input_ids" {
                self.pad
            } else {
                0
            };
            for (_, row) in batch {
                let ids = match input.name() {
                    "input_ids" => row.get_ids(),
                    "attention_mask" => row.get_attention_mask(),
                    "token_type_ids" => row.get_type_ids(),
                    _ => return Err(INPUT),
                };
                data.extend_from_slice(ids);
                data.resize(data.len() + width - row.len(), pad);
            }
            let tensor: SessionInputValue = match input.dtype().tensor_type() {
                Some(TensorElementType::Int64) => {
                    Tensor::from_array((shape, data.into_iter().map(i64::from).collect::<Vec<_>>()))
                        .map_err(|_| INPUT)?
                        .into()
                }
                Some(TensorElementType::Int32) => Tensor::from_array((
                    shape,
                    data.into_iter().map(|id| id as i32).collect::<Vec<_>>(),
                ))
                .map_err(|_| INPUT)?
                .into(),
                _ => return Err(INPUT),
            };
            inputs.push((input.name().to_owned(), tensor));
        }
        let output = self.session.run(inputs).map_err(|_| RUN)?;
        let pooling = self.options.pooling;
        let positions = if pooling == Pooling::Sentence {
            1
        } else {
            width
        };
        let (shape, data) = (0..output.len())
            .filter_map(|i| output[i].try_extract_tensor::<f32>().ok())
            .find(|(s, _)| {
                s.first() == Some(&(batch.len() as i64))
                    && matches!(s.last(), Some(64..=4096))
                    && if pooling == Pooling::Sentence {
                        s.len() == 2
                    } else {
                        s.len() == 3 && s[1] == width as i64
                    }
            })
            .ok_or(OUTPUT)?;
        let dim = *shape.last().ok_or(OUTPUT)? as usize;
        for ((index, row), vectors) in batch.iter().zip(data.chunks_exact(dim * positions)) {
            // 分词时关闭了补齐，只有前 row.len() 个位置参与均值计算。
            let count = if pooling == Pooling::Mean {
                row.len()
            } else {
                1
            };
            results[*index] = normalized(&vectors[..dim * count], dim)?;
        }
        Ok(())
    }
}

// 均值的除数在 L2 归一化时约去。用双精度累加，避免平方溢出。
fn normalized(data: &[f32], dim: usize) -> Result<Vec<f32>> {
    let mut sum = vec![0f64; dim];
    for row in data.chunks_exact(dim) {
        for (s, &v) in sum.iter_mut().zip(row) {
            *s += v as f64;
        }
    }
    let norm = sum.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !norm.is_finite() || norm == 0. {
        return Err(VALUE);
    }
    Ok(sum.into_iter().map(|v| (v / norm) as f32).collect())
}

#[test]
fn mean_before_normalization_and_invalid_outputs() {
    assert_eq!(normalized(&[3., 1., 0., 3.], 2).unwrap(), vec![0.6, 0.8]);
    for v in [f32::NAN, f32::INFINITY, 0.] {
        assert_eq!(normalized(&[v], 1), Err(VALUE));
    }
}
