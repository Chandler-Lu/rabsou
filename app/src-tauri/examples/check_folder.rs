// SPDX-License-Identifier: AGPL-3.0-only
//! 用生成的样本目录和每行一个词的词表验证桌面端读写流程。只输出计数。
use rabsou::{SearchRequest, Session};
use std::{path::PathBuf, process::ExitCode};

fn verify() -> Result<(), &'static str> {
    let mut args = std::env::args_os().skip(1);
    let root = PathBuf::from(args.next().ok_or("缺少生成样本目录")?);
    let words =
        std::fs::read_to_string(args.next().ok_or("缺少词表")?).map_err(|_| "读取词表失败")?;
    let cache = tempfile::tempdir().map_err(|_| "创建测试目录失败")?;
    let session = Session::build(&root, cache.path(), 1)?;
    let mut total = 0;
    let mut matched = 0;
    for word in words.lines().map(str::trim).filter(|word| !word.is_empty()) {
        total += 1;
        let hits = session.search(&SearchRequest {
            query_id: total,
            text: word.to_owned(),
            regex: false,
            word: false,
            name_only: false,
            filter: Default::default(),
            order: Default::default(),
            case_sensitive: false,
        })?;
        if !hits.is_empty()
            && hits
                .iter()
                .all(|hit| hit.count > 0 && session.file(hit.file_id).is_some())
        {
            matched += 1;
        }
    }
    println!(
        "已索引={} 未索引={} 词数={total} 命中={matched}",
        session.status.indexed,
        session.status.failed.len()
    );
    drop(session);
    let second = indexer::index(cache.path()).map_err(|_| "重启失败")?;
    if second.parsed != 0 {
        return Err("重启后重复解析");
    }
    let restored = Session::open(cache.path(), 2, second.offline)?;
    if restored.status.indexed != second.indexed {
        return Err("文件清单不一致");
    }
    println!(
        "重新打开后已索引={} 重复解析={}",
        second.indexed, second.parsed
    );
    if total == 0 || matched != total {
        return Err("词表验证失败");
    }
    Ok(())
}

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    match verify() {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("{reason}");
            ExitCode::FAILURE
        }
    }
}
