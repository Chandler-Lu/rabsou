// SPDX-License-Identifier: AGPL-3.0-only
use super::{
    Extracted, Failure, LOW_CONFIDENCE, Local, PENDING, PageRequest, Report, Writer, confidence,
};
use crate::watch::Gate;
use std::{ops::ControlFlow, path::Path};
use store::{egress::Document, ocr::PictureLink};
use text::{CanonicalText, Loc, OcrLine, TextBuilder};

pub(crate) struct Job<'a> {
    pub root: i64,
    pub path: &'a Path,
    pub hash: [u8; 32],
    pub external: Option<Document>,
    pub resume_engine: Option<&'a str>,
    pub gate: &'a Gate,
}

pub(crate) enum Storage<'a> {
    Inline(&'a mut Writer),
    Queued(
        &'a std::sync::Mutex<Option<Writer>>,
        &'a mut super::lanes::Lanes,
    ),
}

impl Storage<'_> {
    fn with<T>(&mut self, f: impl FnOnce(&mut Writer) -> anyhow::Result<T>) -> anyhow::Result<T> {
        match self {
            Self::Inline(writer) => f(writer),
            Self::Queued(lock, _) => f(lock
                .lock()
                .unwrap()
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("索引维护中"))?),
        }
    }
}

type Rows = ([u8; 32], String, Vec<OcrLine>);

struct Batch<'a> {
    store: Storage<'a>,
    gate: &'a Gate,
    waiting: std::collections::HashMap<[u8; 32], Vec<usize>>,
    results: Vec<Option<Rows>>,
    failed: bool,
    report: &'a mut Report,
}

impl Batch<'_> {
    fn progress(&self, count: usize) {
        if matches!(self.store, Storage::Queued(..)) {
            self.gate.pictures.advance(count);
        }
    }

    fn cached(&mut self, hash: &[u8; 32], engine: &str) -> anyhow::Result<Option<Vec<OcrLine>>> {
        self.store
            .with(|w| w.transaction(|b| b.cached_page(hash, 0, engine)))
    }

    fn save(&mut self, hash: &[u8; 32], engine: &str, lines: &[OcrLine]) -> anyhow::Result<()> {
        self.store
            .with(|w| w.transaction(|b| b.save_page(hash, 0, engine, lines)))?;
        self.report.ocr_pages += 1;
        Ok(())
    }

    fn complete(&mut self, engine: &str) -> anyhow::Result<()> {
        let Storage::Queued(_, lanes) = &mut self.store else {
            unreachable!()
        };
        let result = lanes.receive()?;
        let indices = self.waiting.remove(&result.hash).unwrap();
        let count = indices.len();
        if let Some(lines) = result.lines {
            self.save(&result.hash, engine, &lines)?;
            self.report.ocr_reused += count - 1;
            for index in indices {
                self.results[index] = Some((result.hash, engine.to_owned(), lines.clone()));
            }
        } else {
            self.failed = true;
        }
        self.progress(count);
        Ok(())
    }

    fn drain(&mut self, engine: &str) -> anyhow::Result<()> {
        while !self.waiting.is_empty() {
            self.complete(engine)?;
        }
        Ok(())
    }
}

impl Local<'_> {
    pub(crate) fn pictures(
        &mut self,
        store: Storage<'_>,
        job: Job<'_>,
        doc: &mut Extracted,
        links: &mut Vec<PictureLink>,
        report: &mut Report,
    ) -> anyhow::Result<ControlFlow<(), Result<u32, Failure>>> {
        let mut flags = 0;
        let mut external = job.external;
        let mut reader = crate::PictureReader::new(
            PageRequest {
                path: job.path.to_owned(),
                hash: Some(job.hash),
                page: 0,
                scale: 1.,
                picture: None,
                target: self.formats.target(job.path).map(str::to_owned),
            },
            doc.pictures.len(),
        );
        let mut batch = Batch {
            store,
            gate: job.gate,
            waiting: Default::default(),
            results: vec![None; doc.pictures.len()],
            failed: false,
            report,
        };
        for (index, pic) in doc.pictures.iter().enumerate() {
            if let Storage::Queued(_, lanes) = &batch.store {
                if lanes.full() {
                    batch.complete(self.engine())?;
                }
                if job.gate.pictures.paused() {
                    batch.drain(self.engine())?;
                    job.gate.pictures.wait();
                }
            }
            job.gate.wait();
            if !batch.store.with(|w| w.embedded_enabled(job.root))? {
                batch.drain(self.engine())?;
                return Ok(ControlFlow::Break(()));
            }
            let hash = match reader.inspect(pic.ordinal) {
                Ok(Some(hash)) => hash,
                Ok(None) => {
                    doc.skipped_pictures += 1;
                    batch.progress(1);
                    continue;
                }
                Err(_) => {
                    doc.document.partial = true;
                    batch.progress(1);
                    continue;
                }
            };
            if let Some(indices) = batch.waiting.get_mut(&hash) {
                indices.push(index);
                continue;
            }
            let mut engine = external
                .as_ref()
                .map_or_else(|| self.engine().to_owned(), |j| j.engine.clone());
            let mut rows = batch.cached(&hash, &engine)?;
            // 续作可复用先前获准的结果，剩余图片沿用存量文档的本地识别规则。
            if rows.is_none()
                && external.is_none()
                && let Some(previous) = job.resume_engine
                && let Some(saved) = batch.cached(&hash, previous)?
            {
                engine = previous.to_owned();
                rows = Some(saved);
            }
            if rows.is_none() && (external.is_some() || self.ready) {
                let Ok(pixels) = reader.pixels() else {
                    doc.document.partial = true;
                    batch.progress(1);
                    continue;
                };
                if let Some(ref mut task) = external {
                    task.page = Some(pic.ordinal);
                    rows = job
                        .gate
                        .recognize_with(task.clone(), Some(&pixels))
                        .filter(|p| p.len() == 1)
                        .and_then(|mut p| p.pop());
                    if let Some(lines) = &rows {
                        batch.save(&hash, &engine, lines)?;
                    } else {
                        // 一次拒绝即可结束这份文档的外部识别。
                        external = None;
                        engine = self.engine().to_owned();
                        rows = batch.cached(&hash, &engine)?;
                        batch.report.ocr_reused += usize::from(rows.is_some());
                    }
                }
                if rows.is_none() && self.ready {
                    if let Storage::Queued(_, lanes) = &mut batch.store {
                        lanes.submit(hash, engine, pixels)?;
                        batch.waiting.insert(hash, vec![index]);
                        continue;
                    }
                    let recognizer = self.recognizer.get_or_insert_with(|| {
                        local_models::recognizer(self.data, &self.engine).map_err(|_| Failure::Io)
                    });
                    rows = recognizer.as_ref().ok().and_then(|r| r.rgb(pixels).ok());
                    if let Some(lines) = &rows {
                        batch.save(&hash, &engine, lines)?;
                    }
                }
            } else if rows.is_some() {
                batch.report.ocr_reused += 1;
            }
            if let Some(lines) = rows {
                batch.results[index] = Some((hash, engine, lines));
            } else {
                if !self.ready {
                    flags |= PENDING;
                    batch.report.needs_model = true;
                }
                doc.document.partial = true;
            }
            batch.progress(1);
        }
        batch.drain(self.engine())?;
        doc.document.partial |= batch.failed;
        let mut insertions = Vec::new();
        for (pic, result) in doc.pictures.iter().zip(batch.results) {
            let Some((hash, engine, rows)) = result else {
                continue;
            };
            if confidence(&rows).is_some_and(|c| c < 0.8) {
                flags |= LOW_CONFIDENCE;
            }
            links.push(PictureLink {
                ordinal: pic.ordinal,
                hash,
                engine,
                anchor: pic.anchor,
            });
            insertions.push((pic, rows));
        }
        insert(&mut doc.document, insertions);
        if doc.document.text.trim().is_empty() {
            return Ok(ControlFlow::Continue(Err(if flags & PENDING != 0 {
                Failure::Unsupported
            } else {
                Failure::Empty
            })));
        }
        Ok(ControlFlow::Continue(Ok(flags)))
    }
}

fn after(doc: &CanonicalText, anchor: Loc) -> usize {
    if anchor == Loc::Whole {
        return doc.spans.len();
    }
    let mut nearest = 0;
    for (i, span) in doc.spans.iter().enumerate() {
        let before = match (span.loc, anchor) {
            (Loc::Para { index, .. }, Loc::Para { index: n, .. }) => index <= n,
            (
                Loc::Cell { sheet, row, col },
                Loc::Cell {
                    sheet: s,
                    row: r,
                    col: c,
                },
            ) => (sheet, row, col) <= (s, r, c),
            (
                Loc::Slide {
                    slide,
                    shape,
                    notes,
                },
                Loc::Slide {
                    slide: s, shape: n, ..
                },
            ) => slide < s || (slide == s && !notes && shape <= n),
            _ => false,
        };
        if before {
            nearest = i + 1;
        }
    }
    nearest
}

fn insert(doc: &mut CanonicalText, rows: Vec<(&extract::Picture, Vec<OcrLine>)>) {
    if rows.is_empty() {
        return;
    }
    let mut pending = rows
        .into_iter()
        .map(|(pic, lines)| (after(doc, pic.anchor), pic.ordinal, lines))
        .collect::<Vec<_>>();
    pending.sort_by_key(|x| x.0);
    let mut pending = pending.into_iter().peekable();
    let mut out = TextBuilder::with_sheets(std::mem::take(&mut doc.sheet_names));
    for i in 0..=doc.spans.len() {
        while pending.peek().is_some_and(|x| x.0 == i) {
            let (_, ordinal, lines) = pending.next().unwrap();
            for (n, line) in lines.iter().enumerate() {
                out.boundary();
                out.push(
                    Loc::Embedded {
                        ordinal,
                        box_index: n as u32,
                    },
                    &line.text,
                );
            }
            out.boundary();
        }
        if let Some(span) = doc.spans.get(i) {
            let end = doc
                .spans
                .get(i + 1)
                .map_or(doc.text.len(), |s| s.start as usize);
            let value = &doc.text[span.start as usize..end];
            if span.loc == Loc::Whole && value.starts_with('\n') {
                out.boundary();
            }
            out.push(span.loc, value);
        }
        if out.is_partial() {
            break;
        }
    }
    let partial = doc.partial;
    *doc = out.finish();
    doc.partial |= partial;
}
