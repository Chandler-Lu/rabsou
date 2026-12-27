// SPDX-License-Identifier: AGPL-3.0-only
//! 完整比对目录元数据，只为变化的文件计算内容哈希。同一解析器下每个哈希最多派发一次解析。
pub(crate) mod queue;
use crate::{
    Failure, Formats, Kind, Pool, formats,
    roots::{online, relative_path},
    watch::{Control, Gate},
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

const EXTERNAL_INTERVAL: Duration = Duration::from_secs(30 * 60);
const QUIET: Duration = Duration::from_secs(2);
type Key = (i64, String);
type Hash = [u8; 32];
type ParseKey = (
    Kind,
    Hash,
    Option<String>,
    bool,
    std::borrow::Cow<'static, str>,
);
type Counts = BTreeMap<i64, (usize, usize)>;

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Report {
    pub indexed: usize,
    pub failed: usize,
    pub parsed: usize,
    pub reused: usize,
    pub removed: usize,
    pub offline: usize,
    pub polling: bool,
    pub needs_model: bool,
    pub ocr_pages: usize,
    pub ocr_reused: usize,
    pub unknown: BTreeMap<i64, Vec<crate::Unknown>>,
}

#[derive(Default)]
pub(crate) struct Scanner {
    pub plan: store::egress::Plan,
    pub defer_new: bool,
    checked: BTreeMap<i64, Instant>,
    model: Option<String>,
    waiting: BTreeMap<Key, (Option<FileMeta>, Instant)>,
    pub roots: Vec<Root>,
    pub offline: BTreeSet<i64>,
    pub unreadable: BTreeMap<i64, usize>,
    boundaries: BTreeMap<i64, BTreeSet<PathBuf>>,
    started: bool,
    formats: Formats,
    applied: BTreeMap<i64, Formats>,
    projects: BTreeMap<i64, BTreeSet<i64>>,
    unknown: BTreeMap<i64, formats::Statistics>,
    inventory: Vec<(Kind, FileMeta)>,
}

fn metadata(root: &Root, path: &Path) -> Result<FileMeta> {
    let m = path.symlink_metadata()?;
    if cfg!(target_os = "macos") && m.is_dir() && Kind::for_path(path) == Some(Kind::Iwork) {
        let mut meta = FileMeta {
            root: root.id,
            relative: relative_path(&root.path().unwrap(), path)?,
            size: 0,
            mtime: 0,
            ctime: 0,
        };
        for child in extract::iwork::files(path)? {
            let part = metadata(root, &child)?;
            meta.size = meta.size.saturating_add(part.size);
            meta.mtime = meta.mtime.max(part.mtime);
            meta.ctime = meta.ctime.max(part.ctime);
        }
        return Ok(meta);
    }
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

/// 逐层检查目录名及文件名。空字符串表示命中内置规则。
pub fn exclusion(relative: &Path, rules: &[String]) -> Option<String> {
    let mut prefix = String::new();
    for part in relative.iter() {
        let name = part.to_str()?;
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(name);
        if excluded(name, &prefix, &[]) {
            return Some(String::new());
        }
        for rule in rules {
            for pattern in std::iter::once(rule.as_str()).chain(rule.strip_suffix("/**")) {
                if let Ok(p) = Pattern::new(&pattern.nfc().collect::<String>())
                    && excluded(name, &prefix, &[p])
                {
                    return Some(rule.clone());
                }
            }
        }
    }
    None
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

type Boundaries = BTreeMap<i64, BTreeSet<PathBuf>>;

fn root_boundaries(
    roots: &[Root],
    projects: &store::projects::Projects,
) -> (BTreeMap<PathBuf, i64>, Boundaries) {
    // 仅当每个包含父目录的项目都单列了该子目录时，才可跳过父目录下的这棵子树。
    let paths: BTreeMap<_, _> = roots
        .iter()
        .filter_map(|r| Some((r.path()?, r.id)))
        .collect();
    let mut boundaries: BTreeMap<_, BTreeSet<_>> =
        roots.iter().map(|r| (r.id, BTreeSet::new())).collect();
    for (path, child) in &paths {
        for parent in path.ancestors().skip(1).filter_map(|path| paths.get(path)) {
            if projects
                .items
                .iter()
                .all(|p| !p.roots.contains(parent) || p.roots.contains(child))
            {
                boundaries.get_mut(parent).unwrap().insert(path.clone());
            }
        }
    }
    (paths, boundaries)
}

pub(crate) fn changes(
    data: &Path,
    db: &store::Reader,
    stop: &std::sync::atomic::AtomicBool,
) -> Result<[u64; 4]> {
    let roots = db.roots()?;
    let (_, bounds) = root_boundaries(&roots, &db.projects()?);
    let formats = Formats::load(data)?;
    let mut old = db.scan_files()?;
    let mut counts = [0; 4];
    for root in roots {
        ensure!(
            !stop.load(std::sync::atomic::Ordering::Relaxed),
            "已停止体检"
        );
        let mut seen = Vec::new();
        let Ok(gaps) = inventory(
            &root,
            &bounds[&root.id],
            data,
            &formats,
            Some(stop),
            |_, _| {},
            |_, meta| seen.push(meta),
        ) else {
            ensure!(
                !stop.load(std::sync::atomic::Ordering::Relaxed),
                "已停止体检"
            );
            counts[3] += 1;
            continue;
        };
        counts[3] += gaps.paths.len() as u64;
        for meta in seen {
            match old.remove(&(root.id, meta.relative)) {
                None => counts[0] += 1,
                Some(row) if row.mtime != meta.mtime || row.size != meta.size => counts[1] += 1,
                _ => {}
            }
        }
        counts[2] += old
            .range((root.id, String::new())..)
            .take_while(|((id, _), _)| *id == root.id)
            .filter(|((_, relative), _)| !gaps.covers(relative))
            .count() as u64;
    }
    Ok(counts)
}

/// 本轮无法核对的相对路径。按路径分量匹配，保护目录本身及其后代。
#[derive(Default)]
struct Gaps {
    paths: BTreeSet<PathBuf>,
}

impl Gaps {
    fn covers(&self, relative: &str) -> bool {
        !self.paths.is_empty()
            && Path::new(relative)
                .ancestors()
                .any(|p| self.paths.contains(p))
    }
}

fn inventory(
    root: &Root,
    boundaries: &BTreeSet<PathBuf>,
    data: &Path,
    formats: &Formats,
    stop: Option<&std::sync::atomic::AtomicBool>,
    mut unknown: impl FnMut(&Path, String),
    mut visit: impl FnMut(Kind, FileMeta),
) -> Result<Gaps> {
    ensure!(online(root), "目录暂时不可读");
    let base = root.path().unwrap();
    let patterns = root
        .excludes
        .iter()
        .flat_map(|pattern| std::iter::once(pattern.as_str()).chain(pattern.strip_suffix("/**")))
        .map(|s| Pattern::new(&s.nfc().collect::<String>()))
        .collect::<Result<Vec<_>, _>>()?;
    let mut gaps = Gaps::default();
    // 本机子目录可能受权限保护或在扫描中变化。根目录和外接卷仍按整轮失败处理。
    let mut skip = |path: &Path, error: anyhow::Error| -> Result<()> {
        if path == base || root.kind != store::catalog::VolumeKind::Internal {
            return Err(error);
        }
        gaps.paths.insert(path.strip_prefix(&base)?.to_owned());
        Ok(())
    };
    let mut stack = vec![base.clone()];
    while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) => {
                skip(&dir, error.into())?;
                continue;
            }
        };
        for entry in entries {
            ensure!(
                !stop.is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed)),
                "已停止体检"
            );
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    // 系统没有返回条目名，整个所在目录都不能据此判定删除。
                    skip(&dir, error.into())?;
                    break;
                }
            };
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if path == data || excluded(name, &relative_path(&base, &path)?, &patterns) {
                continue;
            }
            let kind = match entry_type(&entry) {
                Ok(Some(kind)) => kind,
                Ok(None) => continue,
                Err(error) => {
                    skip(&path, error.into())?;
                    continue;
                }
            };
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
                ) || boundaries.contains(&path)
                {
                    continue;
                }
                if !cfg!(target_os = "macos") || Kind::for_path(&path) != Some(Kind::Iwork) {
                    stack.push(path);
                    continue;
                }
            } else if !kind.is_file() {
                continue;
            }
            if let Some(parser) = formats.for_path(&path) {
                if kind.is_dir() && parser != Kind::Iwork {
                    continue;
                }
                match metadata(root, &path) {
                    Ok(meta) => visit(parser, meta),
                    Err(error) => skip(&path, error)?,
                }
            } else if kind.is_file()
                && let Some(ext) = formats.unknown(&path)
            {
                unknown(&path, ext);
            }
        }
    }
    ensure!(online(root), "目录已离线");
    Ok(gaps)
}

fn entry_type(entry: &fs::DirEntry) -> std::io::Result<Option<fs::FileType>> {
    let kind = entry.file_type()?;
    if kind.is_symlink() {
        return Ok(None);
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        if entry.metadata()?.st_flags() & libc::UF_HIDDEN != 0 {
            return Ok(None);
        }
    }
    Ok(Some(kind))
}

/// 临时会话只保留最新两万条，编号按解析顺序递增，便于命中后按编号查找。
pub fn temporary_files(path: &Path, data: &Path) -> Result<(Vec<crate::FileRecord>, usize)> {
    let (files, skipped, _) = temporary_with_formats(path, data, &Formats::load(data)?)?;
    Ok((files, skipped))
}

pub fn temporary_with_formats(
    path: &Path,
    data: &Path,
    formats: &Formats,
) -> Result<(Vec<crate::FileRecord>, usize, usize)> {
    let location = crate::roots::location(data, path)?;
    let root = Root {
        archives: false,
        embedded: false,
        id: 1,
        volume_id: 1,
        uid: location.uid,
        kind: location.kind,
        label: String::new(),
        mount: Some(location.mount.into()),
        relative: location.relative,
        excludes: vec![],
    };
    let mut recent = BTreeMap::new();
    let mut skipped = 0;
    let gaps = inventory(
        &root,
        &BTreeSet::new(),
        &data.canonicalize()?,
        formats,
        None,
        |_, _| {},
        |kind, meta| {
            recent.insert((meta.mtime, meta.relative), (kind, meta.size));
            if recent.len() > 20_000 {
                recent.pop_first();
                skipped += 1;
            }
        },
    )?;
    let mut items: Vec<_> = recent.into_iter().collect();
    items.sort_by_key(|(_, (kind, size))| {
        (
            match kind {
                Kind::Plain => 0,
                Kind::Pdf => 2,
                Kind::Image => 3,
                _ => 1,
            },
            *size,
        )
    });
    let base = root.path().unwrap();
    let external =
        (root.kind != store::catalog::VolumeKind::Internal).then(|| std::sync::Arc::new(root));
    let files = items
        .into_iter()
        .enumerate()
        .map(|(i, ((mtime, relative), (_, size)))| {
            let id = i as i64 + 1;
            let path = base.join(&relative);
            let name = path.file_name().unwrap().to_string_lossy().nfc().collect();
            let ext = path
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            crate::FileRecord {
                member: None,
                id,
                root: 1,
                relative,
                name,
                ext,
                path,
                external: external.clone(),
                size: size as u64,
                mtime: mtime as u64,
                text_id: Some(id),
                failure: None,
                partial: false,
            }
        })
        .collect();
    Ok((files, skipped, gaps.paths.len()))
}

pub(super) fn fingerprint(path: &Path) -> Result<Hash> {
    let metadata = path.symlink_metadata()?;
    if cfg!(target_os = "macos") && metadata.is_dir() && Kind::for_path(path) == Some(Kind::Iwork) {
        let mut hash = blake3::Hasher::new_derive_key("rabsou iWork package v1");
        for child in extract::iwork::files(path)? {
            let name = relative_path(path, &child)?;
            let info = child.symlink_metadata()?;
            ensure!(info.is_file(), "部件已变更");
            hash.update(&(name.len() as u64).to_le_bytes())
                .update(name.as_bytes())
                .update(&info.len().to_le_bytes());
            hash.update_reader(fs::File::open(child)?)?;
        }
        return Ok(hash.finalize().into());
    }
    ensure!(metadata.is_file(), "文件类型变化");
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(fs::File::open(path)?)?;
    Ok(hasher.finalize().into())
}

#[derive(Clone)]
struct Pending {
    upgrade: bool,
    defer: bool,
    retry: bool,
    engine: Option<String>,
    resume_engine: Option<String>,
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
        // 枚举后掉盘导致的打开失败不能覆盖上一版可检索正文。
        if result.is_err()
            && (self.upgrade
                || !(self.path.is_file()
                    || cfg!(target_os = "macos")
                        && Kind::for_path(&self.path) == Some(Kind::Iwork)
                        && self.path.is_dir()))
        {
            return Ok(());
        }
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
        jobs: &[Control],
        gate: &Gate,
        mut progress: impl FnMut(&Counts) -> Result<()>,
    ) -> Result<Option<Report>> {
        let formats = Formats::load(data)?;
        let changed_formats = formats != self.formats;
        let mut local = crate::recognize::Local::new(data, &formats);
        let mut needs_model = false;
        let mut retries = BTreeSet::new();
        let mut rescan = BTreeSet::new();
        let mut rebuild = BTreeSet::new();
        let mut db = Reader::open(data)?;
        let mut roots = db.roots()?;
        if crate::volumes::refresh(writer, &roots)? {
            db = Reader::open(data)?;
            roots = db.roots()?;
        }
        let projects = db.projects()?;
        let memberships = projects
            .items
            .iter()
            .map(|p| (p.id, p.roots.clone()))
            .collect();
        if !self.started
            && let Some(json) = db.scanned_formats()?
        {
            self.applied = serde_json::from_str(&json)?;
        }
        let mut deep = BTreeSet::new();
        for job in jobs {
            match job {
                Control::Deep(roots) => deep.extend(roots.iter().copied()),
                Control::Rebuild { project, roots } => {
                    if let Some(active) = projects.current().filter(|p| p.id == *project) {
                        rebuild
                            .extend(roots.iter().copied().filter(|id| active.roots.contains(id)));
                    }
                }
                Control::RetryFiles { project, ids } => {
                    if projects.active == Some(*project) {
                        retries.extend(ids.iter().copied());
                    }
                }
                Control::Retry(id) => {
                    retries.insert(*id);
                }
                Control::Rescan(root) => {
                    rescan.insert(*root);
                }
                Control::Plan(plan) => self.plan = plan.clone(),
                Control::RecognitionPause(_)
                | Control::Preview(_)
                | Control::Repair(_)
                | Control::Current
                | Control::FormatsChanged
                | Control::Pause(_)
                | Control::Recognized(_)
                | Control::Embedded(_)
                | Control::ClearVectors(_)
                | Control::RefreshVectors => {}
            }
        }
        rescan.extend(rebuild.iter().copied());
        let (paths, boundaries) = root_boundaries(&roots, &projects);
        let changed_roots =
            roots != self.roots || boundaries != self.boundaries || self.projects != memberships;
        let mut stats_changed = false;
        self.unknown.retain(|id, _| boundaries.contains_key(id));
        let mut offline = BTreeSet::new();
        let mut protected = BTreeMap::new();
        let mut archives = Vec::new();
        let mut reclassified = Vec::new();
        let ocr_disabled = db.ocr_disabled()?;
        let pending_embedded = db.pending_embedded()?;
        let embedded_roots: BTreeSet<_> = roots
            .iter()
            .filter(|r| r.embedded && !ocr_disabled.contains(&r.id))
            .map(|r| r.id)
            .collect();
        let disabled = |id: i64, kind| match kind {
            Kind::Office | Kind::Legacy => !embedded_roots.contains(&id),
            _ => ocr_disabled.contains(&id),
        };
        let mut old = db.scan_files()?;
        // 仅在本轮已核对的范围内判定删除。跨轮次复用清单的容量。
        let mut files = std::mem::take(&mut self.inventory);
        let mut changes = Vec::new();
        let mut removed = Vec::new();
        let mut pending = BTreeSet::new();
        let now = Instant::now();
        let mut skipped = BTreeSet::new();
        let mut checked = BTreeSet::new();
        let model = local.ready.then(|| local.engine().to_owned());
        let model_changed = self.model != model;
        self.model = model;
        self.checked.retain(|id, _| boundaries.contains_key(id));
        for root in &roots {
            gate.wait();
            let external = root.kind != store::catalog::VolumeKind::Internal;
            if root.mount.is_none() {
                offline.insert(root.id);
                self.checked.remove(&root.id);
                continue;
            }
            if external
                && !immediate
                && !changed_roots
                && !changed_formats
                && !model_changed
                && !rescan.contains(&root.id)
                && !deep.contains(&root.id)
                && retries.is_empty()
                && self
                    .checked
                    .get(&root.id)
                    .is_some_and(|t| now.duration_since(*t) < EXTERNAL_INTERVAL)
            {
                skipped.insert(root.id);
                if self.offline.contains(&root.id) {
                    offline.insert(root.id);
                }
                continue;
            }
            if external {
                self.checked.insert(root.id, now);
            }
            files.clear();
            let mut stats = formats::Statistics::new();
            let Ok(gaps) = inventory(
                root,
                &boundaries[&root.id],
                data,
                &formats,
                None,
                |path, ext| {
                    formats::count_unknown(&mut stats, &projects, &paths, root.id, path, ext)
                },
                |parser, meta| files.push((parser, meta)),
            ) else {
                offline.insert(root.id);
                continue;
            };
            if !gaps.paths.is_empty() {
                protected.insert(root.id, gaps);
            }
            if external {
                checked.insert(root.id);
            }
            stats_changed |= self.unknown.get(&root.id) != Some(&stats);
            self.unknown.insert(root.id, stats);
            let prior = self.applied.get(&root.id).cloned().unwrap_or_default();
            let instant = immediate || changed_roots || changed_formats || external;
            for (kind, meta) in files.drain(..) {
                let key = (root.id, meta.relative.clone());
                let previous = old.remove(&key);
                let visual = matches!(kind, Kind::Image | Kind::Pdf)
                    || (kind == Kind::Iwork && !ocr_disabled.contains(&root.id));
                let office = matches!(kind, Kind::Office | Kind::Legacy);
                let images = office && !disabled(root.id, kind);
                let pending_model =
                    (visual || images) && previous.as_ref().is_some_and(|r| r.pending_ocr);

                let change_model = visual
                    && local.ready
                    && previous
                        .as_ref()
                        .and_then(|r| {
                            r.parser
                                .as_deref()?
                                .split_once('@')
                                .map(|(_, engine)| engine)
                        })
                        .is_some_and(|s| {
                            (s.starts_with("ppocrv6-") || s.starts_with("custom-"))
                                && s != local.engine()
                        });
                let requested = previous.as_ref().is_some_and(|row| {
                    (row.failed
                        && retries.contains(&row.id)
                        && projects
                            .current()
                            .is_some_and(|p| p.roots.contains(&root.id)))
                        || (deep.contains(&root.id)
                            && (row.failed || row.partial || row.pending_ocr))
                });
                let retry = requested
                    || change_model
                    || (pending_model && local.ready)
                    || rescan.contains(&root.id);
                let unchanged = previous.as_ref().is_some_and(|row| {
                    (row.size, row.mtime, row.ctime) == (meta.size, meta.mtime, meta.ctime)
                });
                let previous_id = previous.as_ref().map(|r| r.id);
                let was_archive = previous.as_ref().and_then(|row| row.archive);
                if kind == Kind::Archive {
                    let enabled = root.archives;
                    if unchanged
                        && was_archive == Some(enabled)
                        && !retry
                        && !changed_roots
                        && prior == formats
                        && retries.is_empty()
                        && !deep.contains(&root.id)
                    {
                        continue;
                    }
                    if self.ready(&key, Some(&meta), now, instant || retry) {
                        archives.push((
                            root,
                            meta,
                            enabled,
                            retry || deep.contains(&root.id),
                            previous_id.filter(|_| unchanged),
                        ));
                    } else {
                        pending.insert(key);
                    }
                    continue;
                }
                let explicit = rescan.contains(&root.id) || requested;
                let defer = self.defer_new
                    && visual
                    && kind != Kind::Iwork
                    && !requested
                    && (rebuild.contains(&root.id)
                        || !(unchanged && (pending_model || change_model)));
                if !retry
                    && unchanged
                    && previous.as_ref().is_some_and(|row| {
                        let path = Path::new(&meta.relative);
                        let parser = parser_name(&formats, path, kind, disabled(root.id, kind));
                        if images
                            && row.parser.as_deref() == Some("office@deferred")
                            && gate.pictures.contains(&key)
                        {
                            return true;
                        }
                        if row.failed {
                            return !(images && pending_embedded.contains(&root.id))
                                && prior.for_path(path) == Some(kind)
                                && parser_name(&prior, path, kind, disabled(root.id, kind))
                                    == parser;
                        }
                        row.version.is_some_and(|v| v >= kind.version())
                            && row.parser.as_deref().is_some_and(|saved| {
                                saved == parser
                                    || (visual && saved.split('@').next() == Some(kind.parser()))
                            })
                    })
                {
                    needs_model |= pending_model && !local.ready;
                    continue;
                }
                if self.ready(&key, Some(&meta), now, instant || retry) {
                    if let Some(id) = previous_id.filter(|_| was_archive.is_some()) {
                        reclassified.push(id);
                    }
                    changes.push((
                        kind,
                        Pending {
                            upgrade: office
                                && unchanged
                                && !explicit
                                && previous
                                    .as_ref()
                                    .and_then(|r| r.version)
                                    .is_some_and(|v| v < kind.version()),
                            defer,
                            retry: requested,
                            // 切换服务、首次安装本地模型均不回传存量文档。
                            resume_engine: if unchanged
                                && !explicit
                                && previous.as_ref().and_then(|row| row.parser.as_deref())
                                    == Some("office@deferred")
                            {
                                self.plan.embedded.clone()
                            } else {
                                None
                            },
                            engine: if formats.target(Path::new(&meta.relative)).is_some()
                                || (unchanged && !explicit)
                                || (rebuild.contains(&root.id) && !requested)
                            {
                                None
                            } else {
                                match kind {
                                    Kind::Image => self.plan.image.clone(),
                                    Kind::Office | Kind::Legacy if images => {
                                        self.plan.embedded.clone()
                                    }
                                    Kind::Pdf => self.plan.pdf.clone(),
                                    _ => None,
                                }
                            },
                            path: root.path().unwrap().join(&meta.relative),
                            meta,
                        },
                    ));
                } else {
                    pending.insert(key);
                }
            }
        }
        files.clear();
        self.inventory = files;
        for (key, row) in old {
            if skipped.contains(&key.0) {
                needs_model |= row.pending_ocr && !local.ready;
                continue;
            }
            if offline.contains(&key.0)
                || protected
                    .get(&key.0)
                    .is_some_and(|gaps| gaps.covers(&key.1))
            {
                continue;
            }
            if self.ready(
                &key,
                None,
                now,
                immediate || changed_roots || changed_formats || checked.contains(&key.0),
            ) {
                removed.push((key.0, row.id));
            } else {
                pending.insert(key);
            }
        }
        // 路径仅用于本轮删除判定，跨轮次和进程只传递每个根目录的数量。
        let mut unreadable: BTreeMap<_, _> = protected
            .into_iter()
            .map(|(id, gaps)| (id, gaps.paths.len()))
            .collect();
        self.waiting.retain(|key, _| pending.contains(key));
        for id in &offline {
            stats_changed |= self.unknown.remove(id).is_some();
        }
        if self.started
            && !stats_changed
            && !changed_formats
            && !changed_roots
            && self.offline == offline
            && self.unreadable == unreadable
            && jobs.is_empty()
            && archives.is_empty()
            && changes.is_empty()
            && removed.is_empty()
        {
            return Ok(None);
        }
        let mut report = Report {
            offline: offline.len(),
            removed: 0,
            needs_model,
            ..Default::default()
        };
        let mut counts = Counts::new();
        for (_, file) in &changes {
            counts.entry(file.meta.root).or_default().1 += 1;
        }
        for (root, _, _, _, _) in &archives {
            counts.entry(root.id).or_default().1 += 1;
        }
        let total = changes.len() + archives.len();
        if total > 0 {
            progress(&counts)?;
        }
        let mut sent = Instant::now();
        let mut done = 0;
        let mut advance = |root: i64| -> Result<()> {
            gate.wait();
            counts.get_mut(&root).unwrap().0 += 1;
            done += 1;
            if done == total || done == 1 || sent.elapsed() >= Duration::from_millis(100) {
                progress(&counts)?;
                sent = Instant::now();
            }
            Ok(())
        };
        let guide = self.defer_new && !changes.is_empty() && crate::guide::active(data);
        let publish_names = || {
            ipc::send(
                &mut std::io::stdout().lock(),
                &crate::MonitorEvent::GuideIndex,
            )
        };
        if guide {
            writer.transaction(|batch| {
                for (_, item) in &changes {
                    batch.stage_name(&item.meta)?;
                }
                Ok(())
            })?;
            publish_names()?;
        }
        let mut groups = BTreeMap::<ParseKey, Vec<Pending>>::new();
        let mut errors = Vec::new();
        for (kind, item) in changes {
            gate.wait();
            let _current = gate.processing(&item.meta);
            match fingerprint(&item.path) {
                Ok(hash) => groups
                    .entry((
                        kind,
                        hash,
                        item.engine.clone(),
                        item.defer,
                        parser_name(&formats, &item.path, kind, disabled(item.meta.root, kind)),
                    ))
                    .or_default()
                    .push(item),
                Err(_) => errors.push(item),
            }
        }
        let mut deferred_images = Vec::new();
        let mut cached = Vec::new();
        let mut fresh = Vec::new();
        rebuild.retain(|root| !offline.contains(root));
        let mut reset = BTreeSet::new();
        let mut retry_pages = BTreeSet::new();
        for ((kind, hash, engine, defer, parser), files) in groups {
            let whole = kind == Kind::Pdf && engine.is_some() && self.plan.whole;
            let rebuilding = files.iter().any(|f| rebuild.contains(&f.meta.root));
            if rebuilding {
                reset.insert(hash);
            } else if files.iter().any(|f| f.retry)
                && matches!(kind, Kind::Image | Kind::Pdf | Kind::Iwork)
            {
                retry_pages.insert(hash);
            }
            let mut found = if whole || rebuilding {
                None
            } else {
                db.cached(&hash, &parser, kind.version())?
            };
            if !rebuilding
                && !parser.ends_with("@noocr")
                && found.is_none()
                && matches!(kind, Kind::Image | Kind::Pdf | Kind::Iwork)
            {
                let parser = engine.as_ref().map_or_else(
                    || local.parser(kind),
                    |e| format!("{}@{}", kind.parser(), e),
                );
                found = db.cached(&hash, &parser, kind.version())?;
            }
            if let Some(found) = found.filter(|(_, partial)| {
                !*partial || !files.iter().any(|f| deep.contains(&f.meta.root))
            }) {
                cached.push((found, files));
            } else if kind == Kind::Image && defer {
                deferred_images.extend(files);
            } else {
                fresh.push(((kind, hash, engine, defer, parser), files));
            }
        }
        drop(db);
        // 用户新建或修改的文件优先。后台升级失败时保留旧正文。
        let upgrading = |files: &[Pending]| files.iter().all(|f| f.upgrade);
        fresh.sort_by_key(|(_, files)| upgrading(files));
        let mut scans = Vec::new();
        writer.transaction(|batch| {
            for id in reclassified {
                batch.forget_archive(id)?;
            }
            for hash in reset {
                batch.reset_content(&hash, &rebuild)?;
            }
            for hash in retry_pages {
                batch.clear_empty_pages(&hash)?;
            }
            for item in deferred_images {
                let _current = gate.processing(&item.meta);
                item.save(batch, Err(Failure::Deferred), 0)?;
                advance(item.meta.root)?;
            }
            for item in errors {
                let _current = gate.processing(&item.meta);
                item.save(batch, Err(Failure::Io), 0)?;
                advance(item.meta.root)?;
            }
            for (found, files) in cached {
                report.reused += files.len();
                for item in files {
                    let _current = gate.processing(&item.meta);
                    item.save(batch, Ok(found), 0)?;
                    advance(item.meta.root)?;
                }
            }
            Ok(())
        })?;
        // 引导期间分批发布正文，批次逐步放大，避免长目录频繁重开快照。
        let mut start = 0;
        let mut size = if guide { 16 } else { fresh.len() };
        while start < fresh.len() {
            let end = (start + size).min(fresh.len());
            let previous = scans.len();
            writer.transaction(|batch| {
                parse_groups(
                    &fresh[start..end],
                    batch,
                    &mut report,
                    &mut advance,
                    &mut scans,
                    ParseOptions {
                        background: self.defer_new,
                        whole: self.plan.whole,
                        formats: &formats,
                        gate,
                    },
                )
            })?;
            for (index, ..) in &mut scans[previous..] {
                *index += start;
            }
            start = end;
            if guide && end < fresh.len() {
                search::synchronize(data)?;
                publish_names()?;
                size = size.saturating_mul(4).min(4096);
            }
        }
        for (root, meta, enabled, retry, unchanged) in archives {
            gate.wait();
            let _current = gate.processing(&meta);
            let path = root.path().unwrap().join(&meta.relative);
            let scan = crate::archive::Scan {
                root,
                formats: &formats,
                gate,
                enabled,
                retry,
                retry_ids: &retries,
                unchanged,
            };
            if metadata(root, &path).ok().as_ref() == Some(&meta) {
                let outcome = writer.transaction(|batch| {
                    if !batch.root_matches(&roots, root.id)? {
                        return Ok(());
                    }
                    scan.apply(&path, &meta, batch, &mut report)?;
                    ensure!(
                        metadata(root, &path).ok().as_ref() == Some(&meta),
                        "压缩包已发生变化"
                    );
                    Ok(())
                });
                if metadata(root, &path).ok().as_ref() == Some(&meta) {
                    outcome?;
                }
            }
            advance(root.id)?;
        }
        // 慢速识别不能占用写事务。每页缓存可独立恢复，正文和文件关联同时提交。
        scans.sort_by_key(|(index, _, _, _)| upgrading(&fresh[*index].1));
        for (index, mut doc, attempts, deferred) in scans {
            gate.wait();
            let ((kind, hash, engine, _, base_parser), files) = &fresh[index];
            let _current = gate.processing(&files[0].meta);
            let mut picture_links = Vec::new();
            let mut picture_job = None;
            let mut external = None;
            if let Some(engine) = engine {
                let rules = store::egress::load(data)?.roots;
                // 同一内容同时出现在多个目录时，以更严格的那份为准。
                let source = files
                    .iter()
                    .filter_map(|file| Some((file, rules.iter().find(|r| r.id == file.meta.root)?)))
                    .max_by_key(|(_, rule)| match rule.mode.as_str() {
                        "off" => 2,
                        "manual" => 1,
                        _ => 0,
                    });
                if let Some((file, rule)) = source {
                    let job = store::egress::Document {
                        embedded: !doc.pictures.is_empty(),
                        root: rule.id,
                        identity: rule.identity.clone(),
                        engine: engine.clone(),
                        hash: *hash,
                        relative: file.meta.relative.clone(),
                        pages: doc.pages.len().max(doc.pictures.len()) as u32,
                        page: (!(*kind == Kind::Pdf && self.plan.whole)).then_some(0),
                    };
                    if doc.pictures.is_empty() {
                        external =
                            crate::external::apply(gate, writer, job, &mut doc, &mut report)?
                                .map(|flags| (flags, format!("{}@{}", kind.parser(), engine)));
                    } else {
                        picture_job = Some(job);
                    }
                }
            }
            if let Some(id) = deferred {
                let work = queue::Work {
                    id,
                    files: files.clone(),
                    roots: roots
                        .iter()
                        .filter(|r| files.iter().any(|file| file.meta.root == r.id))
                        .cloned()
                        .collect(),
                    kind: *kind,
                    hash: *hash,
                    parser: base_parser.to_string(),
                    attempts,
                    formats: formats.clone(),
                    partial: doc.document.partial,
                    pictures: doc.pictures,
                    external: picture_job,
                };
                gate.pictures.push(work);
                continue;
            }
            let (flags, parser) = if !doc.pictures.is_empty() {
                let job = crate::recognize::embedded::Job {
                    root: files[0].meta.root,
                    path: &files[0].path,
                    hash: *hash,
                    external: picture_job,
                    resume_engine: None,
                    gate,
                };
                let std::ops::ControlFlow::Continue(flags) = local.pictures(
                    crate::recognize::embedded::Storage::Inline(writer),
                    job,
                    &mut doc,
                    &mut picture_links,
                    &mut report,
                )?
                else {
                    // 中途关闭时，下一轮按新设置解析，不能缓存只识别了部分图片的正文。
                    for file in files {
                        advance(file.meta.root)?;
                    }
                    continue;
                };
                (flags, base_parser.to_string())
            } else if let Some((flags, parser)) = external {
                (Ok(flags), parser)
            } else {
                let mut parser = local.parser(*kind);
                if !doc.pages.iter().any(|page| page.needs_ocr) {
                    parser = kind.parser().to_owned();
                }
                (
                    local.apply(writer, &files[0].path, *hash, &mut doc, &mut report)?,
                    parser,
                )
            };
            let mut changed = Vec::new();
            for item in files {
                changed.push(fingerprint(&item.path).ok() != Some(*hash));
            }
            writer.transaction(|batch| {
                let waiting = matches!(flags, Err(Failure::Unsupported)) && !local.ready;
                let result = match flags {
                    Err(reason) => Err(reason),
                    Ok(flags) => {
                        let partial = doc.document.partial;
                        let id = batch.put_with_flags(
                            Input {
                                hash: *hash,
                                parser: &parser,
                                version: kind.version(),
                                document: doc.document,
                            },
                            flags,
                        )?;
                        if !doc.pictures.is_empty() {
                            batch.picture_links(id, &picture_links)?;
                        }
                        report.reused += files.len() - 1;
                        Ok((id, partial))
                    }
                };
                for (file, stale) in files.iter().zip(changed) {
                    if stale || !batch.root_matches(&roots, file.meta.root)? {
                        continue;
                    }
                    file.save(batch, result, if waiting { 0 } else { attempts })?;
                }
                Ok(())
            })?;
            for file in files {
                advance(file.meta.root)?;
            }
        }
        // 解析期间卷可能已断开或同名挂载点已被别的卷占用。删除前再核对一次。
        let touched: BTreeSet<_> = removed
            .iter()
            .map(|(root, _)| *root)
            .chain(checked)
            .collect();
        for root in roots.iter().filter(|r| touched.contains(&r.id)) {
            if !online(root) {
                offline.insert(root.id);
                self.checked.remove(&root.id);
            }
        }
        report.offline = offline.len();
        unreadable.retain(|root, _| !offline.contains(root));
        self.unknown.retain(|root, _| !offline.contains(root));
        report.unknown = formats::summarize(&self.unknown);
        let mut applied = self.applied.clone();
        applied.retain(|id, _| boundaries.contains_key(id));
        for root in &roots {
            if !offline.contains(&root.id) && !skipped.contains(&root.id) {
                if formats == Formats::default() {
                    applied.remove(&root.id);
                } else {
                    applied.insert(root.id, formats.clone());
                }
            }
        }
        writer.transaction(|batch| {
            for id in pending_embedded {
                if !offline.contains(&id)
                    && !skipped.contains(&id)
                    && batch.root_matches(&roots, id)?
                {
                    batch.finish_embedded(id)?;
                }
            }
            if applied != self.applied {
                batch.save_scanned_formats(&serde_json::to_string(&applied)?)?;
            }
            for (root, id) in removed {
                if !offline.contains(&root) && batch.root_matches(&roots, root)? {
                    report.removed += batch.unlink_disk_file(id)?;
                }
            }
            batch.prune_archive_states()?;
            for kind in Kind::ALL {
                batch.collect_unreferenced(kind.parser())?;
            }
            Ok(())
        })?;
        search::synchronize(data)?;
        (report.indexed, report.failed) = Reader::open(data)?.index_counts()?;
        self.applied = applied;
        self.formats = formats;
        self.projects = memberships;
        self.boundaries = boundaries;
        self.roots = roots;
        self.offline = offline;
        self.unreadable = unreadable;
        self.started = true;
        Ok(Some(report))
    }
}

fn parser_name(
    formats: &Formats,
    path: &Path,
    kind: Kind,
    disabled: bool,
) -> std::borrow::Cow<'static, str> {
    let name = formats.parser(path, kind);
    if disabled && matches!(kind, Kind::Office | Kind::Legacy | Kind::Iwork) {
        format!("{name}@noocr").into()
    } else {
        name
    }
}

struct ParseOptions<'a> {
    background: bool,
    whole: bool,
    formats: &'a Formats,
    gate: &'a Gate,
}

fn parse_groups(
    groups: &[(ParseKey, Vec<Pending>)],
    batch: &mut Batch<'_>,
    report: &mut Report,
    advance: &mut impl FnMut(i64) -> Result<()>,
    scans: &mut Vec<(usize, crate::Extracted, u8, Option<i64>)>,
    ParseOptions {
        background,
        whole,
        formats,
        gate,
    }: ParseOptions<'_>,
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
            Pool::default().run_tracked(
                &paths,
                formats,
                &std::sync::atomic::AtomicBool::new(false),
                |id| {
                    let ((_, _, _, _, parser), _) = &groups[id];
                    !parser.ends_with("@noocr")
                },
                |id| gate.processing(&groups[id].1[0].meta),
                |row| {
                    tx.send(row)
                        .map_err(|_| std::io::ErrorKind::BrokenPipe.into())
                },
            )
        });
        for row in rx {
            let ((kind, hash, engine, defer, parser), files) = &groups[row.id];
            let _current = gate.processing(&files[0].meta);
            report.parsed += 1;
            // 正文必须来自计算哈希时的那一版，避免把改写中的文件错挂到旧哈希。
            let result = match row.result {
                Ok(_) if fingerprint(&files[0].path).ok() != Some(*hash) => Err(Failure::Io),
                Ok(mut doc) if *defer && doc.pages.iter().any(|page| page.needs_ocr) => {
                    // 混合 PDF 先提供可直接检索的正文。单独缓存，不能覆盖已识别的版本。
                    if doc.document.text.trim().is_empty() {
                        Err(Failure::Deferred)
                    } else {
                        doc.document.partial = true;
                        let id = batch.put(Input {
                            hash: *hash,
                            parser: "pdf@deferred",
                            version: kind.version(),
                            document: doc.document,
                        })?;
                        Ok((id, true))
                    }
                }
                Ok(doc)
                    if *kind == Kind::Iwork
                        && parser.ends_with("@noocr")
                        && doc.pages.iter().any(|p| p.needs_ocr)
                        && doc.document.text.is_empty() =>
                {
                    Err(Failure::Deferred)
                }
                Ok(mut doc) if !doc.pictures.is_empty() && !parser.ends_with("@noocr") => {
                    let deferred = if background {
                        let partial = doc.document.partial;
                        let mut document = std::mem::take(&mut doc.document);
                        document.partial = true;
                        let id = batch.put(Input {
                            hash: *hash,
                            parser: "office@deferred",
                            version: kind.version(),
                            document,
                        })?;
                        doc.document.partial = partial;
                        for (n, file) in files.iter().enumerate() {
                            file.save(
                                batch,
                                Ok((id, true)),
                                if n == 0 { row.attempts } else { 0 },
                            )?;
                            advance(file.meta.root)?;
                        }
                        Some(id)
                    } else {
                        None
                    };
                    scans.push((row.id, doc, row.attempts, deferred));
                    continue;
                }
                Ok(doc)
                    if (whole && *kind == Kind::Pdf && engine.is_some())
                        || doc.pages.iter().any(|page| page.needs_ocr) =>
                {
                    scans.push((row.id, doc, row.attempts, None));
                    continue;
                }
                Ok(doc) if doc.document.text.trim().is_empty() => Err(Failure::Empty),
                Ok(doc) => {
                    let partial = doc.document.partial;
                    let id = batch.put(Input {
                        hash: *hash,
                        parser,
                        version: kind.version(),
                        document: doc.document,
                    })?;
                    report.reused += files.len() - 1;
                    Ok((id, partial))
                }
                Err(reason) => Err(reason),
            };
            for (n, file) in files.iter().enumerate() {
                file.save(batch, result, if n == 0 { row.attempts } else { 0 })?;
                advance(file.meta.root)?;
            }
        }
        producer.join().map_err(|_| anyhow::anyhow!("调度失败"))??;
        Ok(())
    })
}
