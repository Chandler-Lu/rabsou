// SPDX-License-Identifier: AGPL-3.0-only
//! 用公开权重检查分词、补齐、截断和多批返回顺序，只输出统计。
use local_models::{BGE, E5, Embedder, builtin, preset};
use std::{fs, path::PathBuf};

fn main() -> Result<(), &'static str> {
    let data = PathBuf::from(std::env::args_os().nth(1).ok_or("请指定公开模型目录")?);
    for (folder, file, id, dim) in [
        ("bge", "model_int8.onnx", BGE, 512),
        ("e5", "model_int8.onnx", E5, 384),
        ("bge", "model.onnx", BGE, 512),
        ("mini", "model_int8.onnx", E5, 384),
    ] {
        let dir = data.join(folder);
        if folder != "mini" && file == "model_int8.onnx" {
            for a in builtin(&data, id)?.assets {
                assert!(a.valid(&dir.join(a.name)));
            }
        }
        let weights = fs::read(dir.join(file)).map_err(|_| "缺少模型")?;
        let tokenizer = fs::read(dir.join("tokenizer.json")).map_err(|_| "缺少分词器")?;
        let mut options = preset(id)?;
        if folder == "mini" {
            options.query_prefix.clear();
            options.passage_prefix.clear();
        }
        let mut model = Embedder::new(&weights, &tokenizer, options)?;
        assert_eq!(model.trial()?, dim);
        let long = "文档检索".repeat(400);
        let mut texts = vec!["短句"; 17];
        texts[3] = &long;
        texts[15] = "Test document";
        let vectors = model.documents(&texts)?;
        assert_eq!(vectors.len(), 17);
        for (i, v) in vectors.iter().enumerate() {
            let norm = v.iter().map(|x| x * x).sum::<f32>();
            assert_eq!(v.len(), dim);
            assert!((norm - 1.).abs() < 1e-4);
            if texts[i] == "短句" {
                assert_eq!(v, &vectors[0]);
            }
        }
        assert_ne!(vectors[3], vectors[0]);
        assert_ne!(vectors[15], vectors[0]);
        println!(
            "{folder}/{file} 维度={dim} 文档={} 长文本截断、顺序与模长通过",
            vectors.len()
        );
    }
    Ok(())
}
