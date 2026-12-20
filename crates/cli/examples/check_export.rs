// SPDX-License-Identifier: AGPL-3.0-only
//! 合成名称与文档，导出后用 tests/export/check.py 独立读回。
use anyhow::{Result, ensure};
use indexer::{
    FileRecord,
    export::{Export, Format, Row, ZH},
};
use std::{path::PathBuf, time::Instant};
fn main() -> Result<()> {
    let dir = PathBuf::from(std::env::args_os().nth(1).expect("请提供空目录"));
    std::fs::create_dir_all(&dir)?;
    let data = tempfile::tempdir()?;
    let body = "  项目预算    记录 ".repeat(60);
    drop(search::Engine::build(
        data.path(),
        [search::Input::plain(&body)],
    )?);
    let engine = search::Engine::from_snapshot(data.path(), store::Reader::open(data.path())?)?;
    let query = search::parse("预算", Default::default()).unwrap();
    let files: Vec<_> = (1..=100000)
        .map(|id| {
            let name = format!("=合成{id},\"样本\".txt");
            FileRecord {
                member: None,
                id,
                root: 1,
                path: PathBuf::from("synthetic").join(&name),
                relative: name.clone(),
                name,
                ext: "txt".into(),
                size: 1234,
                mtime: 1800000000000 + id as u64,
                external: None,
                text_id: Some(1),
                failure: None,
                partial: false,
            }
        })
        .collect();
    let rows: Vec<_> = files
        .iter()
        .rev()
        .map(|file| Row {
            file,
            hit: search::Hit {
                id: file.id,
                count: 60,
                score: 7.125,
                name_hit: false,
            },
            offline: false,
            approx: false,
        })
        .collect();
    let job = Export {
        rows: &rows,
        text: "预算",
        spec: "{}",
        project: "测试",
        labels: &ZH,
    };
    for (name, format) in [("test.csv", Format::Csv), ("test.xlsx", Format::Xlsx)] {
        let path = dir.join(name);
        ensure!(!path.exists(), "请选择空目录");
        let start = Instant::now();
        let mut completed = 0;
        job.write(
            &path,
            format,
            |row| Ok(engine.snippet(&query, row.file.text_id.unwrap())?.text),
            || false,
            |n| completed = n,
        )?;
        ensure!(completed == 100000);
        println!(
            "格式={name} 行数={completed} 耗时={}ms",
            start.elapsed().as_millis()
        );
        ensure!(
            job.write(&path, format, |_| Ok(String::new()), || true, |_| {})
                .is_err()
        );
    }
    Ok(())
}
