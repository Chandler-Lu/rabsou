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
    pub gate: &'a Gate,
}

impl Local<'_> {
    pub(crate) fn pictures(
        &mut self,
        writer: &mut Writer,
        job: Job<'_>,
        doc: &mut Extracted,
        links: &mut Vec<PictureLink>,
        report: &mut Report,
    ) -> anyhow::Result<ControlFlow<(), Result<u32, Failure>>> {
        let mut flags = 0;
        let mut insertions = Vec::new();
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
        for pic in &doc.pictures {
            job.gate.wait();
            if !writer.embedded_enabled(job.root)? {
                return Ok(ControlFlow::Break(()));
            }
            let hash = match reader.inspect(pic.ordinal) {
                Ok(Some(hash)) => hash,
                Ok(None) => {
                    doc.skipped_pictures += 1;
                    continue;
                }
                Err(_) => {
                    doc.document.partial = true;
                    continue;
                }
            };
            let mut engine = external
                .as_ref()
                .map_or_else(|| self.engine().to_owned(), |j| j.engine.clone());
            let mut rows = writer.transaction(|batch| batch.cached_page(&hash, 0, &engine))?;
            if rows.is_some() {
                report.ocr_reused += 1;
            } else {
                let pixels = if external.is_some() || self.ready {
                    match reader.pixels() {
                        Ok(image) => Some(image),
                        Err(_) => {
                            doc.document.partial = true;
                            continue;
                        }
                    }
                } else {
                    None
                };
                if let Some(ref mut task) = external {
                    task.page = Some(pic.ordinal);
                    rows = job
                        .gate
                        .recognize_with(task.clone(), pixels.as_ref())
                        .filter(|p| p.len() == 1)
                        .and_then(|mut p| p.pop());
                    if rows.is_none() {
                        // 一次拒绝即可结束这份文档的外部识别。
                        external = None;
                        engine = self.engine().to_owned();
                        rows = writer.transaction(|b| b.cached_page(&hash, 0, &engine))?;
                    }
                }
                if rows.is_none() && !self.ready {
                    flags |= PENDING;
                    report.needs_model = true;
                    doc.document.partial = true;
                    continue;
                }
                if rows.is_none() {
                    let recognizer = self.recognizer.get_or_insert_with(|| {
                        local_models::recognizer(self.data, &self.engine).map_err(|_| Failure::Io)
                    });
                    rows = recognizer.as_ref().ok().and_then(|r| r.rgb(pixels?).ok());
                }
                let Some(lines) = &rows else {
                    doc.document.partial = true;
                    continue;
                };
                report.ocr_pages += 1;
                writer.transaction(|batch| batch.save_page(&hash, 0, &engine, lines))?;
            }
            let Some(rows) = rows else { continue };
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
