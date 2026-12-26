// SPDX-License-Identifier: AGPL-3.0-only
//! 用指定目录中的公开 Markdown 测试分词、两线程推理、量化。只输出计数和耗时。
use anyhow::{Result, ensure};
use local_models::{BGE, E5, Embedder, preset};
use std::{fs, path::Path, time::Instant};

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [dir, root, count] = args.as_slice() else {
        anyhow::bail!("参数无效")
    };
    let count = count.to_str().unwrap_or_default().parse::<usize>()?;
    let mut files = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    files.sort_by_key(|e| e.file_name());
    let mut texts = Vec::new();
    for file in files {
        let path = file.path();
        if path.extension().is_some_and(|ext| ext == "md") && file.file_type()?.is_file() {
            let doc = text::CanonicalText::from_lines(&fs::read_to_string(path)?);
            for c in semantic::split(&doc) {
                texts.push(c.content(&doc.text).unwrap())
            }
        }
    }
    ensure!(count > 0 && !texts.is_empty());
    let batch = texts
        .iter()
        .map(String::as_str)
        .cycle()
        .take(count)
        .collect::<Vec<_>>();
    for (name, id) in [("bge", BGE), ("e5", E5)] {
        let path = Path::new(root).join(name);
        let weights = fs::read(path.join("model_int8.onnx"))?;
        let tokens = fs::read(path.join("tokenizer.json"))?;
        for limit in [512, 384, 256] {
            let mut options = preset(id).map_err(anyhow::Error::msg)?;
            options.max_tokens = limit;
            let mut model =
                Embedder::new(&weights, &tokens, options).map_err(anyhow::Error::msg)?;
            let dim = model.trial().map_err(anyhow::Error::msg)?;
            let start = Instant::now();
            for group in batch.chunks(16) {
                let vectors = model.documents(group).map_err(anyhow::Error::msg)?;
                ensure!(
                    vectors.len() == group.len()
                        && vectors.iter().all(|v| semantic::quantize(v).is_some())
                );
            }
            let elapsed = start.elapsed().as_secs_f64();
            let estimate = elapsed * 100000. / count as f64;
            println!(
                "维度={dim} 截断={limit} 来源块={} 处理块={count} 秒={elapsed:.2} 每秒={:.2} 十万块秒={estimate:.2}",
                texts.len(),
                count as f64 / elapsed
            );
            if estimate <= 3600. {
                break;
            }
        }
    }
    Ok(())
}
fn main() -> std::process::ExitCode {
    if run().is_ok() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
