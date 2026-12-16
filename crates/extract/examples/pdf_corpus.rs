// SPDX-License-Identifier: AGPL-3.0-only
//! 仅供公开合成语料比对。接收动态库和合成语料目录，输出到测试程序的管道。
use extract::PdfParser;
use std::{
    io::{self, Write},
    path::PathBuf,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let library = args.next().ok_or("缺少动态库")?;
    let root = args.next().ok_or("缺少语料目录")?;
    let parser = PdfParser::load(&library).map_err(|_| "无法加载 PDFium")?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    for prefix in ["office", "gov", "chrome", "twocol"] {
        for id in 0..30 {
            let path = root.join("pdf").join(format!("{prefix}_{id:02}.pdf"));
            let data = parser
                .extract(&path)
                .map_err(|e| format!("编号 {id} 解析失败 {e:?}"))?;
            serde_json::to_writer(&mut out, &data)?;
            writeln!(out)?;
        }
    }
    Ok(())
}
