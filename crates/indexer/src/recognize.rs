// SPDX-License-Identifier: AGPL-3.0-only
//! 工作进程只在当前扫描有未缓存的页面时加载模型，扫描结束即释放。
pub(super) mod embedded;
use crate::{Extracted, Failure, Kind, PageRenderer, PageRequest, Report};
use ocr::{
    Recognizer,
    models::{Model, Preferences, directory},
};
use std::path::Path;
use store::{
    Writer,
    ocr::{GARBLED, LOW_CONFIDENCE, PENDING, confidence},
};
use text::OcrLine;

pub(super) struct Local<'a> {
    data: &'a Path,
    formats: &'a crate::Formats,
    model: Model,
    pub ready: bool,
    recognizer: Option<Result<Recognizer, Failure>>,
    renderer: PageRenderer,
}

impl<'a> Local<'a> {
    pub fn new(data: &'a Path, formats: &'a crate::Formats) -> Self {
        let model = Preferences::load(data).model;
        let dir = directory(data);
        let ready = model.assets().iter().all(|a| {
            dir.join(a.name)
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() == a.size)
        });
        Self {
            data,
            formats,
            model,
            ready,
            recognizer: None,
            renderer: PageRenderer::default(),
        }
    }

    pub fn engine(&self) -> &str {
        self.model.engine()
    }

    pub fn parser(&self, kind: Kind) -> String {
        format!("{}@{}", kind.parser(), self.engine())
    }

    fn page(&mut self, path: &Path, hash: [u8; 32], page: u32) -> Result<Vec<OcrLine>, Failure> {
        self.recognize(&PageRequest {
            path: path.to_path_buf(),
            hash: Some(hash),
            page,
            scale: 200. / 72.,
            picture: None,
            target: self.formats.target(path).map(str::to_owned),
        })
    }

    fn recognize(&mut self, request: &PageRequest) -> Result<Vec<OcrLine>, Failure> {
        if !self.ready {
            return Err(Failure::Unsupported);
        }
        let engine = self.recognizer.get_or_insert_with(|| {
            Recognizer::open(self.data, self.model).map_err(|_| Failure::Io)
        });
        let engine = engine.as_ref().map_err(|reason| *reason)?;
        let image = self.renderer.render_as(
            request,
            self.formats
                .for_path(&request.path)
                .ok_or(Failure::Unsupported)?,
        )?;
        engine.page(&image.webp).map_err(|_| Failure::Ocr)
    }

    pub fn apply(
        &mut self,
        writer: &mut Writer,
        path: &Path,
        hash: [u8; 32],
        document: &mut Extracted,
        report: &mut Report,
    ) -> anyhow::Result<Result<u32, Failure>> {
        let mut pages = vec![Vec::new(); document.pages.len()];
        let mut replace = vec![false; pages.len()];
        let mut flags = 0;
        let mut failure = None;
        for (index, stats) in document
            .pages
            .iter()
            .enumerate()
            .filter(|(_, s)| s.needs_ocr)
        {
            let page = index as u32;
            if stats.garbled {
                flags |= GARBLED;
            }
            let lines = if let Some(lines) =
                writer.transaction(|batch| batch.cached_page(&hash, page, self.engine()))?
            {
                report.ocr_reused += 1;
                lines
            } else {
                match self.page(path, hash, page) {
                    Ok(lines) => {
                        report.ocr_pages += 1;
                        writer.transaction(|batch| {
                            batch.save_page(&hash, page, self.engine(), &lines)
                        })?;
                        lines
                    }
                    Err(reason) => {
                        if reason == Failure::Unsupported && !self.ready {
                            flags |= PENDING;
                            report.needs_model = true;
                        }
                        failure = Some(reason);
                        document.document.partial = true;
                        continue;
                    }
                }
            };
            if confidence(&lines).is_some_and(|c| c < 0.8) {
                flags |= LOW_CONFIDENCE;
            }
            replace[index] = stats.garbled && !lines.is_empty();
            pages[index] = lines;
        }
        let recognized = extract::recognized(&pages);
        ocr::merge(&mut document.document, recognized, &replace);
        if document.document.text.trim().is_empty() {
            return Ok(Err(failure.unwrap_or(Failure::Empty)));
        }
        Ok(Ok(flags))
    }
}
