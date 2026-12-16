// SPDX-License-Identifier: AGPL-3.0-only
//! 离线对比两组向量服务输出。标准输入只包含数字标注和向量，不需要问题或正文。
use semantic::{
    quantize,
    recall::{dot, fuse},
};
use serde::Deserialize;
use std::{cmp::Reverse, io::Read};

#[derive(Deserialize)]
struct Case {
    target: usize,
    words: Vec<usize>,
}
#[derive(Deserialize)]
struct Output {
    docs: Vec<Vec<f32>>,
    questions: Vec<Vec<f32>>,
}
#[derive(Deserialize)]
struct Set {
    cases: Vec<Case>,
    outputs: [Output; 2],
}

fn compare(set: Set) -> Option<()> {
    let count = set.cases.len();
    let size = set.outputs[0].docs.len();
    if !(50..=100).contains(&count) || size < 8 {
        return None;
    }
    for (label, output) in ["A", "B"].into_iter().zip(set.outputs) {
        let dim = output.docs.first()?.len();
        if output.docs.len() != size
            || output.questions.len() != count
            || output
                .docs
                .iter()
                .chain(&output.questions)
                .any(|row| row.len() != dim)
        {
            return None;
        }
        let docs = output
            .docs
            .iter()
            .map(|v| quantize(v).map(|row| row.into_iter().map(|x| x as u8).collect::<Vec<_>>()))
            .collect::<Option<Vec<_>>>()?;
        let mut dense = 0;
        let mut combined = 0;
        let mut mrr = 0.;
        for (case, q) in set.cases.iter().zip(output.questions) {
            if case.target >= size || case.words.iter().any(|&w| w >= size) {
                return None;
            }
            let q = quantize(&q)?;
            let mut ranking = docs
                .iter()
                .enumerate()
                .map(|(i, v)| Some((Reverse(dot(&q, v)?), i as i64)))
                .collect::<Option<Vec<_>>>()?;
            ranking.sort_unstable();
            let top = ranking
                .iter()
                .take(50)
                .map(|&(_, i)| (i, 0))
                .collect::<Vec<_>>();
            let words = case
                .words
                .iter()
                .map(|&i| (i as i64, 0))
                .collect::<Vec<_>>();
            let target = (case.target as i64, 0);
            dense += usize::from(top.iter().take(8).any(|&key| key == target));
            if let Some(rank) = fuse(&words, &top)
                .iter()
                .take(8)
                .position(|&key| key == target)
            {
                combined += 1;
                mrr += 1. / (1 + rank) as f64;
            }
        }
        println!(
            "{label} 维度={dim} 问题={count} 纯向量命中@8={dense} 融合命中@8={combined} 融合MRR@8={:.4} 向量字节={}",
            mrr / count as f64,
            size * dim
        );
    }
    Some(())
}

fn main() -> std::process::ExitCode {
    if serde_json::from_reader::<_, Set>(std::io::stdin().take(256 * 1024 * 1024))
        .ok()
        .and_then(compare)
        .is_some()
    {
        std::process::ExitCode::SUCCESS
    } else {
        eprintln!("请检查样本数量、编号、向量和维度");
        std::process::ExitCode::FAILURE
    }
}
