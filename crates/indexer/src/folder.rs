// SPDX-License-Identifier: AGPL-3.0-only
//! M0 只构建本次打开的文件夹。原文和位置表从解析器直接交给索引进程。
use super::{Failure, Pool, Request, run_job, samples::pdf_files};
use search::{Engine, Input};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::UNIX_EPOCH,
};

#[derive(Serialize, Deserialize)]
pub struct FileRecord {
    pub path: PathBuf,
    pub size: u64,
    pub mtime: u64,
    pub text_id: Option<i64>,
    pub failure: Option<Failure>,
    pub partial: bool,
}

pub fn build_folder(root: &Path, data: &Path) -> io::Result<Vec<FileRecord>> {
    run_job(Request::Build {
        root: root.to_owned(),
        data: data.to_owned(),
    })
}

fn identify(file: &mut FileRecord) -> io::Result<[u8; 32]> {
    let input = File::open(&file.path)?;
    let meta = input.metadata()?;
    file.size = meta.len();
    file.mtime = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let mut hash = blake3::Hasher::new();
    hash.update_reader(input)?;
    Ok(hash.finalize().into())
}

pub(crate) fn build(root: &Path, data: &Path) -> io::Result<Vec<FileRecord>> {
    let paths = pdf_files(root)?;
    let mut rows = Vec::with_capacity(paths.len());
    // 最多暂存一个解析结果，慢写盘时由管道反压，不在内存里累积整个目录的正文。
    thread::scope(|scope| {
        let (tx, rx) = mpsc::sync_channel(1);
        let files = &paths;
        let reader = scope.spawn(move || {
            Pool::default().run(files, |row| {
                tx.send(row).map_err(|_| io::ErrorKind::BrokenPipe.into())
            })
        });
        let inputs = rx.into_iter().filter_map(|row| {
            let mut file = FileRecord {
                path: paths[row.id].clone(),
                size: 0,
                mtime: 0,
                text_id: None,
                failure: None,
                partial: false,
            };
            let input = row.result.and_then(|doc| {
                if doc.document.text.trim().is_empty() {
                    return Err(Failure::Empty);
                }
                file.partial = doc.document.partial;
                Ok(Input {
                    hash: identify(&mut file).map_err(|_| Failure::Io)?,
                    parser: "pdf",
                    version: 1,
                    document: doc.document,
                })
            });
            file.failure = input.as_ref().err().copied();
            rows.push((row.id, file, input.as_ref().ok().map(|i| i.hash)));
            input.ok()
        });
        Engine::build(data, inputs).map_err(|_| io::Error::other("建立索引失败"))?;
        reader
            .join()
            .map_err(|_| io::Error::other("解析进程调度失败"))?
    })?;
    let db = store::Reader::open(data).map_err(|_| io::Error::other("打开索引失败"))?;
    rows.sort_unstable_by_key(|row| row.0);
    rows.into_iter()
        .map(|(_, mut file, hash)| {
            if let Some(hash) = hash {
                file.text_id = Some(
                    db.text_id(&hash, "pdf")
                        .map_err(|_| io::Error::other("找不到原文"))?,
                );
            }
            Ok(file)
        })
        .collect()
}
