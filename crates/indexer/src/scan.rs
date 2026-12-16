// SPDX-License-Identifier: AGPL-3.0-only
//! 完整比对目录元数据，只为变化的文件计算内容哈希。每个哈希最多派发一次解析。
use crate::{
    Failure, Pool,
    roots::{online, relative_path},
};
use anyhow::{Result, ensure};
use glob::{MatchOptions, Pattern};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant, UNIX_EPOCH},
};
use store::{
    Batch, Input, Reader, Writer,
    catalog::{FileMeta, Root},
};
use unicode_normalization::UnicodeNormalization;

const PDF_VERSION: u32 = 1;
const QUIET: Duration = Duration::from_secs(2);
type Key = (i64, String);
type Hash = [u8; 32];

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Report {
    pub indexed: usize,
    pub failed: usize,
    pub parsed: usize,
    pub reused: usize,
    pub removed: usize,
    pub offline: usize,
    pub polling: bool,
}

#[derive(Default)]
pub(crate) struct Scanner {
    waiting: BTreeMap<Key, (Option<FileMeta>, Instant)>,
    pub roots: Vec<Root>,
    offline: BTreeSet<i64>,
    started: bool,
}

fn metadata(root: &Root, path: &Path) -> Result<FileMeta> {
    let m = path.symlink_metadata()?;
    ensure!(m.is_file(), "路径不是普通文件");
    let modified = m.modified()?.duration_since(UNIX_EPOCH).unwrap_or_default();
    #[cfg(unix)]
    let ctime = {
        use std::os::unix::fs::MetadataExt;
        m.ctime() * 1000 + m.ctime_nsec() / 1_000_000
    };
    #[cfg(not(unix))]
    let ctime = m
        .created()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    Ok(FileMeta {
        root: root.id,
        relative: relative_path(&root.path().unwrap(), path)?,
        size: i64::try_from(m.len())?,
        mtime: modified.as_millis() as i64,
        ctime,
    })
}

fn excluded(name: &str, relative: &str, patterns: &[Pattern]) -> bool {
    if name.starts_with('.')
        || name.starts_with("~$")
        || ["node_modules", "$RECYCLE.BIN", "System Volume Information"]
            .iter()
            .any(|blocked| name.eq_ignore_ascii_case(blocked))
    {
        return true;
    }
    if patterns.is_empty() {
        return false;
    }
    let name: String = name.nfc().collect();
    let relative: String = relative.nfc().collect();
    let options = MatchOptions {
        case_sensitive: false,
        require_literal_separator: true,
        require_literal_leading_dot: false,
    };
    patterns
        .iter()
        .any(|p| p.matches_with(&relative, options) || p.matches_with(&name, options))
}

fn inventory(root: &Root, roots: &[Root], data: &Path) -> Result<Vec<FileMeta>> {
    ensure!(online(root), "目录暂时不可读");
    let base = root.path().unwrap();
    let patterns = root
        .excludes
        .iter()
        .flat_map(|pattern| std::iter::once(pattern.as_str()).chain(pattern.strip_suffix("/**")))
        .map(|s| Pattern::new(&s.nfc().collect::<String>()))
        .collect::<Result<Vec<_>, _>>()?;
    let mut stack = vec![base.clone()];
    let mut files = Vec::new();
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if excluded(name, &relative_path(&base, &path)?, &patterns) || path == data {
                continue;
            }
            #[cfg(target_os = "macos")]
            {
                use std::os::macos::fs::MetadataExt;
                if entry.metadata()?.st_flags() & libc::UF_HIDDEN != 0 {
                    continue;
                }
            }
            if kind.is_dir() {
                if matches!(
                    path.to_str(),
                    Some(
                        "/System"
                            | "/Library"
                            | "/dev"
                            | "/private/var"
                            | "/private/etc"
                            | "/bin"
                            | "/sbin"
                            | "/usr"
                            | "/Volumes"
                    )
                ) || roots
                    .iter()
                    .any(|r| r.id != root.id && r.path().as_ref() == Some(&path))
                {
                    continue;
                }
                stack.push(path);
            } else if kind.is_file()
                && path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("pdf"))
            {
                files.push(metadata(root, &path)?);
            }
        }
    }
    ensure!(online(root), "目录已离线");
    Ok(files)
}

fn fingerprint(path: &Path) -> Result<Hash> {
    ensure!(path.symlink_metadata()?.is_file(), "文件类型变化");
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(fs::File::open(path)?)?;
    Ok(hasher.finalize().into())
}

struct Pending {
    meta: FileMeta,
    path: PathBuf,
}

impl Pending {
    fn save(
        &self,
        batch: &Batch<'_>,
        result: Result<(i64, bool), Failure>,
        attempts: u8,
    ) -> Result<()> {
        let name = self
            .path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .nfc()
            .collect::<String>();
        match result {
            Ok(found) => batch.save_file(&self.meta, &name, Ok(found), attempts),
            Err(code) => {
                let reason = serde_json::to_value(code)?;
                batch.save_file(&self.meta, &name, Err(reason.as_str().unwrap()), attempts)
            }
        }
    }
}

impl Scanner {
    pub fn deadline(&self) -> Option<Instant> {
        self.waiting.values().map(|(_, t)| *t + QUIET).min()
    }

    fn ready(&mut self, key: &Key, meta: Option<&FileMeta>, now: Instant, instant: bool) -> bool {
        if instant {
            return true;
        }
        let pending = self
            .waiting
            .entry(key.clone())
            .or_insert_with(|| (meta.cloned(), now));
        if pending.0.as_ref() != meta {
            *pending = (meta.cloned(), now);
        }
        now.duration_since(pending.1) >= QUIET
    }

    pub fn scan(
        &mut self,
        data: &Path,
        writer: &mut Writer,
        immediate: bool,
    ) -> Result<Option<Report>> {
        let db = Reader::open(data)?;
        let roots = db.roots()?;
        let changed_roots = roots != self.roots;
        let mut offline = BTreeSet::new();
        let mut old: BTreeMap<_, _> = db
            .files()?
            .into_iter()
            .map(|row| ((row.meta.root, row.meta.relative.clone()), row))
            .collect();
        let mut changes = Vec::new();
        let mut removed = Vec::new();
        let mut pending = BTreeSet::new();
        let now = Instant::now();
        for root in &roots {
            let Ok(files) = inventory(root, &roots, data) else {
                offline.insert(root.id);
                continue;
            };
            let instant = immediate || !self.roots.contains(root);
            for meta in files {
                let key = (root.id, meta.relative.clone());
                let previous = old.remove(&key);
                if previous.is_some_and(|row| {
                    row.meta == meta
                        && (row.version.is_some_and(|v| v >= PDF_VERSION) || row.status == "failed")
                }) {
                    continue;
                }
                if self.ready(&key, Some(&meta), now, instant) {
                    changes.push(Pending {
                        path: root.path().unwrap().join(&meta.relative),
                        meta,
                    });
                } else {
                    pending.insert(key);
                }
            }
        }
        for (key, row) in old {
            if offline.contains(&row.meta.root) {
                continue;
            }
            if self.ready(&key, None, now, immediate || changed_roots) {
                removed.push(row.id);
            } else {
                pending.insert(key);
            }
        }
        self.waiting.retain(|key, _| pending.contains(key));
        if self.started
            && !changed_roots
            && self.offline == offline
            && changes.is_empty()
            && removed.is_empty()
        {
            return Ok(None);
        }
        let mut report = Report {
            offline: offline.len(),
            removed: removed.len(),
            ..Default::default()
        };
        let mut groups = BTreeMap::<Hash, Vec<Pending>>::new();
        let mut errors = Vec::new();
        for item in changes {
            match fingerprint(&item.path) {
                Ok(hash) => groups.entry(hash).or_default().push(item),
                Err(_) => errors.push(item),
            }
        }
        let mut cached = Vec::new();
        let mut fresh = Vec::new();
        for (hash, files) in groups {
            if let Some(found) = db.cached(&hash, "pdf", PDF_VERSION)? {
                cached.push((found, files));
            } else {
                fresh.push((hash, files));
            }
        }
        drop(db);
        writer.transaction(|batch| {
            for item in errors {
                item.save(batch, Err(Failure::Io), 0)?;
            }
            for (found, files) in cached {
                report.reused += files.len();
                for item in files {
                    item.save(batch, Ok(found), 0)?;
                }
            }
            parse_groups(&fresh, batch, &mut report)?;
            for id in removed {
                batch.unlink_file(id)?;
            }
            batch.collect_unreferenced("pdf")?;
            Ok(())
        })?;
        search::synchronize(data)?;
        for file in Reader::open(data)?.files()? {
            if file.text_id.is_some() {
                report.indexed += 1;
            } else {
                report.failed += 1;
            }
        }
        self.roots = roots;
        self.offline = offline;
        self.started = true;
        Ok(Some(report))
    }
}

fn parse_groups(
    groups: &[(Hash, Vec<Pending>)],
    batch: &mut Batch<'_>,
    report: &mut Report,
) -> Result<()> {
    if groups.is_empty() {
        return Ok(());
    }
    let paths = groups
        .iter()
        .map(|(_, files)| files[0].path.clone())
        .collect::<Vec<_>>();
    thread::scope(|scope| {
        let (tx, rx) = mpsc::sync_channel(1);
        let producer = scope.spawn(move || {
            Pool::default().run(&paths, |row| {
                tx.send(row)
                    .map_err(|_| std::io::ErrorKind::BrokenPipe.into())
            })
        });
        for row in rx {
            let (hash, files) = &groups[row.id];
            report.parsed += 1;
            // 正文必须来自计算哈希时的那一版，避免把改写中的文件错挂到旧哈希。
            let result = match row.result {
                Ok(_) if fingerprint(&files[0].path).ok() != Some(*hash) => Err(Failure::Io),
                Ok(doc) if doc.document.text.trim().is_empty() => Err(Failure::Empty),
                Ok(doc) => {
                    let partial = doc.document.partial;
                    let id = batch.put(Input {
                        hash: *hash,
                        parser: "pdf",
                        version: PDF_VERSION,
                        document: doc.document,
                    })?;
                    report.reused += files.len() - 1;
                    Ok((id, partial))
                }
                Err(reason) => Err(reason),
            };
            for (n, file) in files.iter().enumerate() {
                file.save(batch, result, if n == 0 { row.attempts } else { 0 })?;
            }
        }
        producer.join().map_err(|_| anyhow::anyhow!("调度失败"))??;
        Ok(())
    })
}
