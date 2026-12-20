// SPDX-License-Identifier: AGPL-3.0-only
//! 索引进程只收成员清单和解析结果。每个外层包独占一个可重启的解析子进程。
use crate::{Failure, Formats, Kind, PdfParser, Pool, Process, Report, watch::Gate};
use anyhow::Result;
use extract::{
    Source,
    archive::{Archive, Entry, Listing},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use store::{
    Batch, Input,
    archives::State,
    catalog::{FileMeta, Root},
};

#[derive(Serialize, Deserialize)]
pub(crate) struct Job {
    path: PathBuf,
    chain: Vec<Entry>,
    // 子进程中断后从尚未返回的成员恢复。
    resume: Option<Vec<Choice>>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Choice {
    entry: Entry,
    target: Option<String>,
    nested: bool,
}

#[derive(Serialize, Deserialize)]
enum Reply {
    List(Listing),
    Document([u8; 32], crate::Extracted),
    Empty,
}

type Response = Result<Reply, Failure>;

fn open(job: &Job) -> Result<Archive, Failure> {
    if job.chain.len() > 2 {
        return Err(Failure::Limit);
    }
    let mut archive = Archive::open(Source::Path(&job.path))?;
    for entry in &job.chain {
        archive = Archive::open(Source::Bytes {
            name: &entry.name,
            data: archive.bytes(entry)?,
        })?;
    }
    Ok(archive)
}

pub(crate) fn handle<'a>(
    job: Job,
    input: &mut impl std::io::Read,
    output: &mut impl std::io::Write,
    mut pdf: impl FnMut() -> Option<&'a PdfParser>,
) -> std::io::Result<()> {
    serve(
        open(&job),
        job.chain.len(),
        job.resume,
        input,
        output,
        &mut pdf,
    )
}

// 先返回目录，索引进程只下发一次所需成员清单。每个结果单独成帧，嵌套包递归使用同一管道。
fn serve<'a>(
    archive: Result<Archive, Failure>,
    depth: usize,
    resume: Option<Vec<Choice>>,
    input: &mut impl std::io::Read,
    output: &mut impl std::io::Write,
    pdf: &mut impl FnMut() -> Option<&'a PdfParser>,
) -> std::io::Result<()> {
    let mut archive = match archive {
        Ok(a) => a,
        Err(code) => {
            for _ in 0..resume.as_ref().map_or(1, |v| v.len().max(1)) {
                ipc::send(output, &Response::Err(code))?;
            }
            return Ok(());
        }
    };
    let plan = if let Some(choices) = resume {
        choices
    } else {
        let listing = archive.list().map(Reply::List);
        ipc::send(output, &listing)?;
        if listing.is_err() {
            return Ok(());
        }
        ipc::receive::<Vec<Choice>>(input)?
    };
    if plan.is_empty() {
        return ipc::send(output, &Response::Ok(Reply::Empty));
    }
    let entries = plan.iter().map(|c| c.entry.clone()).collect::<Vec<_>>();
    let mut choices = plan.into_iter();
    archive.selected(&entries, |result| {
        let Some(choice) = choices.next() else {
            return Err(std::io::ErrorKind::InvalidData.into());
        };
        let data = match result {
            Ok(data) => data,
            Err(code) => return ipc::send(output, &Response::Err(code)),
        };
        let hash = blake3::hash(&data).into();
        let source = Source::Bytes {
            name: &choice.entry.name,
            data,
        };
        if choice.nested {
            if depth >= 2 {
                return ipc::send(output, &Response::Err(Failure::Limit));
            }
            return serve(Archive::open(source), depth + 1, None, input, output, pdf);
        }
        let target = choice.target.as_deref();
        let parser = if matches!(source.kind(target), Some(Kind::Pdf | Kind::Iwork)) {
            pdf()
        } else {
            None
        };
        let reply = source
            .extract(target, parser)
            .map(|doc| Reply::Document(hash, doc));
        ipc::send(output, &reply)
    })
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Stamp {
    size: u64,
    crc: u32,
    mtime: i64,
    parser: String,
    version: u32,
    failure: Option<Failure>,
}

#[derive(Default, Serialize, Deserialize)]
struct Snapshot {
    #[serde(default)]
    hashes: BTreeMap<i64, [u8; 32]>,
    #[serde(default)]
    limits: BTreeMap<i64, String>,
    excludes: Vec<String>,
    formats: Formats,
    versions: Vec<u32>,
    entries: BTreeMap<i64, Stamp>,
}

struct Walk<'a, 'db> {
    path: &'a Path,
    root: &'a Root,
    formats: &'a Formats,
    batch: &'a mut Batch<'db>,
    gate: &'a Gate,
    report: &'a mut Report,
    child: Option<Process>,
    generation: u64,
    chain: Vec<Entry>,
    retry_ids: &'a BTreeSet<i64>,
    old: Snapshot,
    next: Snapshot,
}

fn failed(
    batch: &Batch<'_>,
    meta: &FileMeta,
    parent: Option<i64>,
    failure: Failure,
) -> Result<i64> {
    let code = serde_json::to_value(failure)?;
    batch.archive_file(meta, parent, State::Failure(code.as_str().unwrap()))
}

impl Walk<'_, '_> {
    fn request(
        &mut self,
        plan: Option<&[Choice]>,
        mut stream: Option<u64>,
        send: bool,
    ) -> Response {
        let pool = Pool::default();
        let stop = AtomicBool::new(false);
        for attempt in 0..2 {
            let reply = if let Some(child) = self.child.as_mut()
                && stream == Some(self.generation)
            {
                pool.exchange_stream(child, plan.filter(|_| send), &stop)
            } else {
                let mut child = Process::start("--parser").map_err(|_| Failure::Io)?;
                self.generation += 1;
                let job = Job {
                    path: self.path.to_owned(),
                    chain: self.chain.clone(),
                    resume: plan.map(|choices| choices.to_vec()),
                };
                let reply = pool.exchange(&mut child, &job, &stop);
                self.child = Some(child);
                reply
            };
            if matches!(reply, Err(Failure::Timeout | Failure::Crashed)) {
                self.child = None;
                if attempt == 0 {
                    stream = None;
                    continue;
                }
            }
            return reply;
        }
        unreachable!()
    }

    fn document(
        &mut self,
        meta: &FileMeta,
        parent: i64,
        reply: Response,
        kind: Kind,
        parser: &str,
    ) -> Result<i64> {
        self.report.parsed += 1;
        let doc = match reply {
            Ok(Reply::Document(hash, mut doc)) => {
                if !doc.pictures.is_empty() || doc.pages.iter().any(|p| p.needs_ocr) {
                    if doc.document.text.trim().is_empty() {
                        return failed(self.batch, meta, Some(parent), Failure::Deferred);
                    }
                    doc.document.partial = true;
                }
                if doc.document.text.trim().is_empty() {
                    return failed(self.batch, meta, Some(parent), Failure::Empty);
                }
                let partial = doc.document.partial;
                let deferred;
                let parser = if !doc.pictures.is_empty() {
                    deferred = format!("{parser}@deferred");
                    &deferred
                } else if doc.pages.iter().any(|p| p.needs_ocr) {
                    "pdf@deferred"
                } else {
                    parser
                };
                let id = self.batch.put(Input {
                    hash,
                    parser,
                    version: kind.version(),
                    document: doc.document,
                })?;
                State::Text(id, partial)
            }
            Err(code) => return failed(self.batch, meta, Some(parent), code),
            _ => anyhow::bail!("成员解析结果无效"),
        };
        self.batch.archive_file(meta, Some(parent), doc)
    }

    fn list(
        &mut self,
        meta: &FileMeta,
        parent: Option<i64>,
        id: i64,
        response: Response,
    ) -> Result<()> {
        let listing = match response {
            Ok(Reply::List(list)) => list,
            Err(code) => {
                failed(self.batch, meta, parent, code)?;
                self.report.removed += self.batch.clear_children(id)?;
                return Ok(());
            }
            _ => anyhow::bail!("压缩包清单无效"),
        };
        if listing.partial {
            self.batch
                .archive_file(meta, parent, State::Container(true))?;
        }
        let mut old = self.batch.archive_children(id)?;
        let mut choices = Vec::new();
        let mut selected = Vec::new();
        for entry in listing.entries {
            self.gate.wait();
            let relative = format!("{}/{}", meta.relative, entry.name);
            let path = Path::new(&relative);
            if crate::exclusion(path, &self.root.excludes).is_some()
                || self.formats.target(path) == Some("ignore")
            {
                continue;
            }
            let kind = self.formats.for_path(path);
            let stamp = Stamp {
                size: entry.size,
                mtime: entry.mtime,
                crc: entry.crc,
                failure: entry.failure,
                parser: kind
                    .map(|k| self.formats.parser(path, k).into_owned())
                    .unwrap_or_default(),
                version: kind.map(Kind::version).unwrap_or_default(),
            };
            let previous = old.remove(&relative);
            let file = FileMeta {
                root: meta.root,
                relative,
                size: entry.size.min(i64::MAX as u64) as i64,
                mtime: entry.mtime,
                ctime: meta.ctime,
            };
            let nested =
                kind == Some(Kind::Archive) && self.chain.len() < 2 && entry.failure.is_none();
            if !nested
                && let Some(child) = previous
                && !self.retry_ids.contains(&child)
                && self.old.entries.get(&child) == Some(&stamp)
            {
                self.batch.keep_member(child, file.ctime)?;
                if let Some(hash) = self.old.hashes.get(&child) {
                    self.next.hashes.insert(child, *hash);
                }
                if let Some(reason) = entry.limit_code() {
                    self.next.limits.insert(child, reason.into());
                }
                self.report.reused += 1;
                self.next.entries.insert(child, stamp);
                continue;
            }
            if !nested && let Some(child) = previous {
                self.report.removed += self.batch.clear_children(child)?;
            }
            let child = match (entry.failure, kind) {
                (Some(code), _) => failed(self.batch, &file, Some(id), code)?,
                (None, None) | (None, Some(Kind::Archive)) if !nested => {
                    self.batch
                        .archive_file(&file, Some(id), State::Container(false))?
                }
                (None, Some(kind)) => {
                    let target = self
                        .formats
                        .target(Path::new(&entry.name))
                        .map(str::to_owned);
                    choices.push(Choice {
                        entry,
                        target,
                        nested,
                    });
                    selected.push((file, kind, stamp));
                    continue;
                }
                _ => unreachable!(),
            };
            if let Some(reason) = entry.limit_code() {
                self.next.limits.insert(child, reason.into());
            }
            self.next.entries.insert(child, stamp);
        }
        let mut stream = self.generation;
        if choices.is_empty() {
            anyhow::ensure!(
                matches!(
                    self.request(Some(&[]), Some(stream), true),
                    Ok(Reply::Empty)
                ),
                "压缩包结束帧无效"
            );
        }
        for (n, (file, kind, stamp)) in selected.into_iter().enumerate() {
            self.gate.wait();
            let _current = self.gate.processing(&file);
            let reply = self.request(Some(&choices[n..]), Some(stream), n == 0);
            stream = self.generation;
            let child = if choices[n].nested {
                let child = self
                    .batch
                    .archive_file(&file, Some(id), State::Container(false))?;
                self.chain.push(choices[n].entry.clone());
                self.list(&file, Some(id), child, reply)?;
                self.chain.pop();
                child
            } else {
                let digest = match &reply {
                    Ok(Reply::Document(hash, doc)) if doc.document.text.trim().is_empty() => {
                        Some(*hash)
                    }
                    _ => None,
                };
                let child = self.document(&file, id, reply, kind, &stamp.parser)?;
                if let Some(hash) = digest {
                    self.next.hashes.insert(child, hash);
                }
                child
            };
            self.next.entries.insert(child, stamp);
        }
        for stale in old.into_values() {
            self.batch.unlink_file(stale)?;
            self.report.removed += 1;
        }
        Ok(())
    }
}

pub(super) struct Scan<'a> {
    pub root: &'a Root,
    pub formats: &'a Formats,
    pub gate: &'a Gate,
    pub enabled: bool,
    pub retry: bool,
    pub retry_ids: &'a BTreeSet<i64>,
    pub unchanged: Option<i64>,
}

impl Scan<'_> {
    pub fn apply(
        &self,
        path: &Path,
        meta: &FileMeta,
        batch: &mut Batch<'_>,
        report: &mut Report,
    ) -> Result<()> {
        let versions = Kind::ALL.map(|k| k.version()).to_vec();
        // 重启后仍沿用上一轮快照；规则、排除项或解析器版本改变时重新列目录。
        if let Some(id) = self.unchanged
            && !self.retry
            && self.retry_ids.is_empty()
            && let Some(saved) = batch.archive_state(id)?
        {
            if !self.enabled && saved.is_empty() {
                return Ok(());
            }
            if self.enabled
                && let Ok(snapshot) = serde_json::from_str::<Snapshot>(&saved)
                && snapshot.excludes == self.root.excludes
                && snapshot.formats == *self.formats
                && snapshot.versions == versions
            {
                return Ok(());
            }
        }
        let id = batch.archive_file(meta, None, State::Container(false))?;
        if !self.enabled {
            report.removed += batch.clear_children(id)?;
            return batch.set_archive_state(id, "");
        }
        let old = if self.retry {
            Snapshot::default()
        } else {
            batch
                .archive_state(id)?
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default()
        };
        let mut walk = Walk {
            path,
            root: self.root,
            formats: self.formats,
            batch,
            gate: self.gate,
            report,
            child: None,
            generation: 0,
            chain: Vec::new(),
            old,
            retry_ids: self.retry_ids,
            next: Snapshot {
                excludes: self.root.excludes.clone(),
                formats: self.formats.clone(),
                versions,
                ..Default::default()
            },
        };
        let response = walk.request(None, None, true);
        walk.list(meta, None, id, response)?;
        let state = serde_json::to_string(&walk.next)?;
        batch.set_archive_state(id, &state)
    }
}
