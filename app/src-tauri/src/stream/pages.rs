// SPDX-License-Identifier: AGPL-3.0-only
use super::{Active, Session};
use indexer::{FileRecord, GlyphBox, PageRenderer, PageRequest, RenderedPage};
use serde::Serialize;
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::UNIX_EPOCH,
};

const LIMIT: usize = 100_000_000;
const UPDATED: &str = "原文件已更新，请等待索引完成后重新搜索";
const OFFLINE: &str = "原文件不可用，可以切回文本预览";
const STALE: &str = "预览已更新";

#[derive(Clone, Copy, PartialEq)]
struct Key {
    file: i64,
    page: u32,
    scale: f32,
}

#[derive(Default)]
struct Cache {
    entries: VecDeque<(Key, Arc<RenderedPage>)>,
    bytes: usize,
}

fn cost(page: &RenderedPage) -> usize {
    size_of::<RenderedPage>()
        + size_of::<(Key, Arc<RenderedPage>)>()
        + page.webp.capacity()
        + page.glyphs.capacity() * size_of::<Option<GlyphBox>>()
}

impl Cache {
    fn get(&mut self, key: Key) -> Option<Arc<RenderedPage>> {
        let i = self.entries.iter().position(|(k, _)| *k == key)?;
        let entry = self.entries.remove(i)?;
        let result = entry.1.clone();
        self.entries.push_front(entry);
        Some(result)
    }

    fn insert(&mut self, key: Key, page: Arc<RenderedPage>, limit: usize) {
        let size = cost(&page);
        if size > limit {
            return;
        }
        while self.bytes + size > limit {
            let (_, old) = self.entries.pop_back().unwrap();
            self.bytes -= cost(&old);
        }
        self.entries.push_front((key, page));
        self.bytes += size;
    }
}

#[derive(Default)]
pub(crate) struct Pages {
    cache: Mutex<Cache>,
    renderer: Mutex<PageRenderer>,
    focus: AtomicU64,
}

fn check_file(file: &FileRecord) -> Result<(), &'static str> {
    if !file.available() {
        return Err(OFFLINE);
    }
    let meta = file.disk_path().symlink_metadata().map_err(|_| OFFLINE)?;
    if !meta.is_file() {
        return Err(OFFLINE);
    }
    let modified = meta
        .modified()
        .map_err(|_| OFFLINE)?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let (size, mtime) = file
        .member
        .as_ref()
        .map_or((file.size, file.mtime), |m| (m.size, m.mtime));
    if size != meta.len() || mtime != modified {
        return Err(UPDATED);
    }
    Ok(())
}

impl Session {
    /// 隐藏窗口后保留检索上下文，释放可重新渲染的页面和 PDFium 进程。
    pub fn release_pages(&self) {
        self.pages.focus.fetch_add(1, Ordering::Relaxed);
        let mut renderer = self.pages.renderer.lock().unwrap();
        *self.pages.cache.lock().unwrap() = Cache::default();
        *renderer = PageRenderer::default();
    }

    fn page_data(
        &self,
        active: &Active,
        key: Key,
        ticket: Option<u64>,
    ) -> Result<Arc<RenderedPage>, &'static str> {
        let valid = || {
            !active.cancelled()
                && ticket.is_none_or(|t| t == self.pages.focus.load(Ordering::Relaxed))
        };
        if !valid() {
            return Err(STALE);
        }
        if !(0.25..=4.0).contains(&key.scale) {
            return Err("无效的缩放比例");
        }
        if !active.sent.lock().unwrap().contains_key(&key.file) {
            return Err("该文件不在结果中");
        }
        let file = indexer::find_file(&self.files, key.file).ok_or("文件清单已更新")?;
        let kind = self
            .formats
            .for_path(&file.path)
            .filter(|k| {
                matches!(
                    k,
                    indexer::Kind::Image
                        | indexer::Kind::Pdf
                        | indexer::Kind::Office
                        | indexer::Kind::Legacy
                )
            })
            .ok_or("仅支持 PDF、图片和 Office 内嵌图片")?;
        if self.offline(file) {
            return Err(OFFLINE);
        }
        check_file(file)?;
        let cached = || self.pages.cache.lock().unwrap().get(key);
        if let Some(page) = cached() {
            return Ok(page);
        }

        // 同一时刻只向解析器发送一个请求，等待期间其他请求可能已经填好缓存。
        let mut renderer = self.pages.renderer.lock().unwrap();
        if !valid() {
            return Err(STALE);
        }
        if let Some(page) = cached() {
            return Ok(page);
        }
        let hash = file
            .text_id
            .filter(|_| !self.engine.temporary())
            .map(|id| self.engine.content_hash(id))
            .transpose()
            .map_err(|_| UPDATED)?;
        let page = if let Some(member) = &file.member {
            member.render(
                hash.or(member.hash).ok_or(UPDATED)?,
                kind == indexer::Kind::Image,
                key.page,
                key.scale,
            )
        } else {
            renderer.render_as(
                &PageRequest {
                    picture: matches!(kind, indexer::Kind::Office | indexer::Kind::Legacy)
                        .then_some(key.page),
                    target: self.formats.alias(&file.ext).map(str::to_owned),
                    path: file.path.clone(),
                    hash,
                    page: key.page,
                    scale: key.scale,
                },
                kind,
            )
        }
        .map_err(|e| match e {
            indexer::Failure::Io => UPDATED,
            indexer::Failure::Password => "文件已加密，无法显示页面",
            _ => "无法渲染页面",
        })?;
        check_file(file)?;
        let page = Arc::new(page);
        if valid() {
            self.pages
                .cache
                .lock()
                .unwrap()
                .insert(key, page.clone(), LIMIT);
        }
        Ok(page)
    }

    pub fn page_image(
        self: &Arc<Self>,
        query_id: Option<u64>,
        file: i64,
        page: u32,
        scale: f32,
    ) -> Result<Arc<RenderedPage>, &'static str> {
        let active = self
            .active
            .lock()
            .unwrap()
            .clone()
            .filter(|q| query_id.is_none_or(|id| q.id == id) && !q.cancelled())
            .ok_or(STALE)?;
        let key = Key { file, page, scale };
        let ticket = self.pages.focus.fetch_add(1, Ordering::Relaxed) + 1;
        let data = self.page_data(&active, key, Some(ticket))?;
        if active.cancelled() || ticket != self.pages.focus.load(Ordering::Relaxed) {
            return Err(STALE);
        }
        if data.count <= 1 {
            return Ok(data);
        }
        let session = Arc::downgrade(self);
        let count = data.count;
        // 不占用当前页返回的时间。快速翻页时跳过已经过期的预读。
        std::thread::spawn(move || {
            for page in [page.checked_sub(1), page.checked_add(1)]
                .into_iter()
                .flatten()
                .filter(|&p| p < count)
            {
                let Some(session) = session.upgrade() else {
                    return;
                };
                let _ = session.page_data(&active, Key { page, ..key }, Some(ticket));
            }
        });
        Ok(data)
    }

    pub fn page_marks(
        &self,
        query_id: u64,
        file: i64,
        page: u32,
        scale: f32,
    ) -> Result<Vec<PageMark>, &'static str> {
        let active = self.current(query_id)?;
        let data = self.page_data(&active, Key { file, page, scale }, None)?;
        if !active.sent.lock().unwrap()[&file] {
            return Ok(Vec::new());
        }
        let query = active.for_file(file).ok_or(STALE)?;
        let id = indexer::find_file(&self.files, file)
            .and_then(|f| f.text_id)
            .ok_or(UPDATED)?;
        let runs = self
            .engine
            .pdf_runs(query, id, page, &active.stop)
            .map_err(|_| "无法定位命中")?;
        let mut marks = rectangles(&data.glyphs, runs);
        let boxes = self
            .engine
            .ocr_boxes(query, id, page, &active.stop)
            .map_err(|_| "无法读取识别框")?;
        marks.extend(
            boxes
                .into_iter()
                .map(|(ordinal, [x, y, right, bottom])| PageMark {
                    ordinal,
                    x,
                    y,
                    w: right - x,
                    h: bottom - y,
                }),
        );
        if active.cancelled() {
            return Err(STALE);
        }
        Ok(marks)
    }
}

#[derive(Debug, Serialize)]
pub struct PageMark {
    pub ordinal: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

fn rectangles(glyphs: &[Option<GlyphBox>], runs: Vec<search::PdfRun>) -> Vec<PageMark> {
    let mut output = Vec::new();
    for run in runs {
        let Some(slice) = glyphs.get(run.chars) else {
            continue;
        };
        let mut line: Option<GlyphBox> = None;
        let mut push = |b: GlyphBox| {
            output.push(PageMark {
                ordinal: run.ordinal,
                x: b.left,
                y: b.top,
                w: b.right - b.left,
                h: b.bottom - b.top,
            })
        };
        for &b in slice.iter().flatten() {
            if let Some(a) = &mut line {
                // 连续字符也可能换行，不能用包住整个命中的一个大框。
                if (a.baseline - b.baseline).abs() <= a.em.max(b.em) * 0.45 {
                    a.left = a.left.min(b.left);
                    a.top = a.top.min(b.top);
                    a.right = a.right.max(b.right);
                    a.bottom = a.bottom.max(b.bottom);
                    continue;
                }
                push(*a);
            }
            line = Some(b);
        }
        if let Some(b) = line {
            push(b);
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_least_recent_page_and_skips_oversized_entry() {
        let mut cache = Cache::default();
        let page = Arc::new(RenderedPage {
            count: 3,
            webp: vec![0; 100],
            glyphs: vec![None; 10],
        });
        let limit = cost(&page) * 2;
        let key = |page| Key {
            file: 1,
            page,
            scale: 2.,
        };
        cache.insert(key(0), page.clone(), limit);
        cache.insert(key(1), page.clone(), limit);
        assert!(cache.get(key(0)).is_some());
        cache.insert(key(2), page, limit);
        assert!(cache.get(key(1)).is_none());
        cache.insert(
            key(3),
            Arc::new(RenderedPage {
                count: 4,
                webp: vec![0; limit],
                glyphs: vec![],
            }),
            limit,
        );
        assert!(cache.get(key(3)).is_none());
        assert_eq!(cache.bytes, limit);
    }

    #[test]
    fn line_breaks_and_missing_glyphs_do_not_create_large_boxes() {
        let glyph = |left: f32, top: f32| {
            Some(GlyphBox {
                left,
                top,
                right: left + 0.02,
                bottom: top + 0.03,
                baseline: top * 1000.,
                em: 12.,
            })
        };
        let glyphs = [glyph(0.7, 0.2), None, glyph(0.76, 0.2), glyph(0.1, 0.3)];
        let boxes = rectangles(
            &glyphs,
            vec![search::PdfRun {
                ordinal: 5,
                chars: 0..4,
            }],
        );
        assert_eq!(boxes.len(), 2);
        assert!((boxes[0].w - 0.08).abs() < 0.00001);
        assert_eq!((boxes[1].x, boxes[1].ordinal), (0.1, 5));
    }
}
