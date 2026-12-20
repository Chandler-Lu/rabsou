// SPDX-License-Identifier: AGPL-3.0-only
use super::{Extracted, Failure, Pool, Request, run_job};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// 对外只传编号、计数和封闭的原因码。类型中没有可携带路径或正文的字段。
#[derive(Debug, Serialize, Deserialize)]
pub struct Sample {
    pub id: usize,
    pub pages: usize,
    pub no_text: usize,
    pub garbled: usize,
    pub joins: usize,
    pub failure: Option<Failure>,
}

impl Sample {
    fn new(id: usize, result: Result<Extracted, Failure>) -> Self {
        let (pages, joins, failure) = match result {
            Ok(doc) => (doc.pages, doc.joins, None),
            Err(reason) => (Vec::new(), 0, Some(reason)),
        };
        Self {
            id,
            pages: pages.len(),
            no_text: pages.iter().filter(|p| p.no_text).count(),
            garbled: pages.iter().filter(|p| p.garbled).count(),
            joins,
            failure,
        }
    }
}

pub fn samples(root: &Path) -> io::Result<Vec<Sample>> {
    run_job(Request::Samples(root.to_path_buf()))
}

pub(crate) fn pdf_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    if !root.symlink_metadata()?.is_dir() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut folders = vec![root.to_path_buf()];
    let mut files = Vec::new();
    while let Some(dir) = folders.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file()
                && path
                    .extension()
                    .is_some_and(|v| v.eq_ignore_ascii_case("pdf"))
            {
                files.push(path);
            }
        }
    }
    files.sort_unstable();
    Ok(files)
}

pub(crate) fn collect(root: &Path) -> io::Result<Vec<Sample>> {
    let paths = pdf_files(root)?;
    let rows = Mutex::new(Vec::with_capacity(paths.len()));
    Pool::default().run(&paths, |outcome| {
        let row = Sample::new(outcome.id + 1, outcome.result);
        rows.lock().unwrap().push(row);
        Ok(())
    })?;
    let mut rows = rows.into_inner().unwrap();
    rows.sort_unstable_by_key(|row| row.id);
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use extract::PageStats;

    #[test]
    fn separates_page_flags_and_file_failures() {
        let sample = Sample::new(
            1,
            Ok(Extracted {
                pictures: Vec::new(),
                skipped_pictures: 0,
                document: text::CanonicalText::from_lines("测试"),
                pages: vec![
                    PageStats {
                        no_text: true,
                        ..Default::default()
                    },
                    PageStats {
                        garbled: true,
                        ..Default::default()
                    },
                    PageStats::default(),
                ],
                joins: 7,
            }),
        );
        assert_eq!(
            (sample.pages, sample.no_text, sample.garbled, sample.joins),
            (3, 1, 1, 7)
        );
        assert_eq!(sample.failure, None);
        let failed = Sample::new(2, Err(Failure::Password));
        assert_eq!(failed.pages, 0);
        assert_eq!(failed.failure, Some(Failure::Password));
    }
}
