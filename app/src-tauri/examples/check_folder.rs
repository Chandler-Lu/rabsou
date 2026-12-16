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
    let mut previews = std::collections::BTreeMap::<String, usize>::new();
    let mut positions = 0;
    let mut spaced = 0;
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
        // 每个命中文件都检查标记和位置。只输出汇总，不记录文件名或正文。
        for hit in &hits {
            let page = session
                .preview(total, hit.file_id, Default::default())?
                .ok_or("缺少文本预览")?;
            let units: Vec<_> = page.text.encode_utf16().collect();
            if page.marks.is_empty()
                || page.marks.len() != page.ordinals.len()
                || (!page.more && page.offset == 0 && page.marks.len() != hit.count)
            {
                return Err("命中计数不一致");
            }
            let kind = match hit.ext.as_str() {
                "pdf" => "page",
                "docx" => "paragraph",
                "xlsx" => "cell",
                "pptx" => "slide",
                _ => "line",
            };
            if !page.locs.iter().any(|loc| loc.kind == kind) {
                return Err("文档位置类型不符");
            }
            for &(a, b) in &page.marks {
                let slice = units.get(a..b).ok_or("标记超出预览")?;
                let text = String::from_utf16(slice).map_err(|_| "标记切断字符")?;
                if !page.locs.iter().any(|loc| loc.start <= a && loc.end > a) {
                    return Err("预览缺少对应位置");
                }
                // 本组样本查询是连续汉字。文本模式允许相邻汉字间含行内空白。
                if text != word {
                    let matches_cjk = word.chars().all(|c| ('一'..='鿿').contains(&c))
                        && !text.contains('\n')
                        && text.trim() == text
                        && text.chars().filter(|c| !c.is_whitespace()).eq(word.chars());
                    if !matches_cjk {
                        return Err("预览标记内容不符");
                    }
                    spaced += 1;
                }
                positions += 1;
            }
            *previews.entry(hit.ext.clone()).or_default() += 1;
        }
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
    println!("预览次数={previews:?} 核对标记={positions} 字间有空白={spaced}");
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
