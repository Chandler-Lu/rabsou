// SPDX-License-Identifier: AGPL-3.0-only
//! M0 只构建本次打开的文件夹。原文和位置表从解析器直接交给索引进程。
use super::{Failure, Pool, Request, run_job, samples::pdf_files};
use search::Input;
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
    if data.join("main.db").try_exists()? {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let start = |resume| {
        run_job(Request::Build {
            root: root.to_owned(),
            data: data.to_owned(),
            resume,
        })
    };
    match start(false) {
        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => start(true),
        result => result,
    }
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

pub(crate) fn build(root: &Path, data: &Path, resume: bool) -> io::Result<Vec<FileRecord>> {
    let paths = pdf_files(root)?;
    let mut writer = if resume && data.join("main.db").try_exists()? {
        super::restore(data)?.0
    } else {
        store::Writer::create(data).map_err(io::Error::other)?
    };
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
        let mut unused = std::collections::BTreeSet::new();
        if resume {
            // 只清理这次临时建库在异常退出前写入、重试时已不再使用的原文。
            let previous = store::Reader::open(data).map_err(io::Error::other)?;
            unused.extend(
                previous
                    .lengths()
                    .map_err(io::Error::other)?
                    .into_iter()
                    .map(|(id, _)| id),
            );
        }
        writer
            .transaction(|batch| {
                for row in rx {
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
                    match input {
                        Ok(document) => {
                            let id = batch.put(document)?;
                            file.text_id = Some(id);
                            unused.remove(&id);
                        }
                        Err(reason) => file.failure = Some(reason),
                    }
                    rows.push((row.id, file));
                }
                reader
                    .join()
                    .map_err(|_| io::Error::other("解析进程调度失败"))??;
                for id in unused {
                    batch.delete(id)?;
                }
                Ok(())
            })
            .map_err(io::Error::other)
    })?;
    search::synchronize(data).map_err(io::Error::other)?;
    rows.sort_unstable_by_key(|row| row.0);
    Ok(rows.into_iter().map(|(_, file)| file).collect())
}
