// SPDX-License-Identifier: AGPL-3.0-only
//! 临时目录不注册到项目，缓存和解析进程随会话释放。
use crate::{Folder, Session, Status};
use indexer::{Kind, Pool};
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

#[derive(Clone, Default, serde::Serialize)]
pub struct ParseProgress {
    processed: usize,
    unrecognized: usize,
    failed: usize,
    limited: bool,
    finished: bool,
}

pub struct Temporary {
    pub session: Arc<Session>,
    pub skipped: usize,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Temporary {
    pub fn open(
        path: &Path,
        data: &Path,
        generation: u64,
        notify: impl Fn(ParseProgress) + Sync + Send + 'static,
        finished: impl FnOnce() + Send + 'static,
    ) -> Result<Self, &'static str> {
        let formats = indexer::Formats::load(data).map_err(|_| "无法读取格式设置")?;
        let (files, skipped, unreadable) = indexer::temporary_with_formats(path, data, &formats)
            .map_err(|_| "无法读取临时文件夹")?;
        let paths: Vec<_> = files
            .iter()
            .take_while(|f| formats.for_path(&f.path) != Some(Kind::Image))
            .map(|f| f.path.clone())
            .collect();
        let images = files.len() - paths.len();
        let cache = Arc::new(search::Memory::default());
        let stop = Arc::new(AtomicBool::new(false));
        let folder = Folder {
            sample: false,
            archives: false,
            embedded: false,
            id: 1,
            images,
            scans: 0,
            label: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            path: path.to_string_lossy().into_owned(),
            kind: store::catalog::VolumeKind::Internal,
            offline: false,
            unreadable,
            shared: false,
            excludes: vec![],
        };
        let status = Status {
            generation,
            projects: vec![],
            project_id: None,
            indexing: false,
            roots: vec![folder],
            indexed: files.len(),
            offline: 0,
            failed: vec![],
            partial: 0,
        };
        let session = Arc::new(Session {
            recognizing: Default::default(),
            formats: formats.clone(),
            engine: search::Engine::memory(cache.clone()),
            files: indexer::FileTable::from_files(files).map_err(|_| "文件清单已更新")?,
            status,
            active: Default::default(),
            pages: Default::default(),
            vectors: Default::default(),
            #[cfg(test)]
            _directory: None,
        });
        let cancel = stop.clone();
        let worker = std::thread::spawn(move || {
            let stats = Mutex::new(ParseProgress {
                processed: images,
                unrecognized: images,
                ..Default::default()
            });
            let pool = Pool {
                slots: 2,
                ..Default::default()
            };
            let result = pool.run_with_formats(&paths, &formats, &cancel, |outcome| {
                let mut unrecognized = 0;
                let doc = outcome.result.ok().map(|doc| {
                    unrecognized = doc.pages.iter().filter(|p| p.needs_ocr).count();
                    doc.document
                });
                let failed = doc.is_none();
                let stored = cache
                    .push(outcome.id as i64 + 1, doc)
                    .map_err(std::io::Error::other)?;
                let mut s = stats.lock().unwrap();
                if !stored {
                    s.limited = true;
                    cancel.store(true, Ordering::Release);
                    return Ok(());
                }
                s.processed += 1;
                s.unrecognized += unrecognized;
                s.failed += usize::from(failed);
                if s.processed == 1 || s.processed.is_multiple_of(50) {
                    notify(s.clone());
                }
                Ok(())
            });
            cache.finish();
            finished();
            let mut s = stats.into_inner().unwrap();
            s.finished = true;
            if result.is_err() {
                s.failed += paths.len() + images - s.processed;
            }
            notify(s);
        });
        Ok(Self {
            session,
            skipped,
            stop,
            worker: Some(worker),
        })
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        self.session.cancel(u64::MAX);
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}
