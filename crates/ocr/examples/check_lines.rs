// SPDX-License-Identifier: AGPL-3.0-only
//! 对照合成扫描图的四字词，避免输出原文或路径。
use ocr::{Recognizer, models::Model};
use std::{collections::BTreeSet, path::PathBuf};
fn main() -> Result<(), &'static str> {
    let dir = PathBuf::from(std::env::args_os().nth(1).ok_or("请指定合成测试目录")?);
    let expected = std::fs::read_to_string(dir.join("expected.txt")).map_err(|_| "缺少合成词表")?;
    let grams: BTreeSet<_> = expected
        .lines()
        .flat_map(|s| {
            s.chars()
                .collect::<Vec<_>>()
                .windows(4)
                .map(|w| w.iter().collect::<String>())
                .collect::<Vec<_>>()
        })
        .collect();
    let input = std::fs::read(dir.join("sample.webp")).map_err(|_| "缺少合成图")?;
    for model in [Model::Medium, Model::Small] {
        let engine = Recognizer::open(&dir, model)?;
        let rows = engine.page(&input)?;
        let matches = grams
            .iter()
            .filter(|g| rows.iter().any(|r| r.text.contains(*g)))
            .count();
        println!(
            "{model:?} 行数={} 四字词={matches}/{} 命中率={:.2}%",
            rows.len(),
            grams.len(),
            100. * matches as f64 / grams.len() as f64
        );
        assert!(!grams.is_empty() && matches * 100 >= 95 * grams.len());
    }
    Ok(())
}
