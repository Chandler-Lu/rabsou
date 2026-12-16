// SPDX-License-Identifier: AGPL-3.0-only
//! 在主进程处理授权和网络请求。这里仅消费按页结果，成功后使用独立引擎名写入缓存。
use crate::{Extracted, Report, watch::Gate};
use store::{
    Writer,
    egress::Document,
    ocr::{GARBLED, LOW_CONFIDENCE, confidence},
};

pub(super) fn apply(
    gate: &Gate,
    writer: &mut Writer,
    mut job: Document,
    doc: &mut Extracted,
    report: &mut Report,
) -> anyhow::Result<Option<u32>> {
    let count = doc.pages.len();
    let whole = job.page.is_none();
    let mut rows = vec![vec![]; count];
    let mut missing = Vec::new();
    writer.transaction(|batch| {
        for (index, page) in doc.pages.iter().enumerate() {
            if !whole && !page.needs_ocr {
                continue;
            }
            if let Some(lines) = batch.cached_page(&job.hash, index as u32, &job.engine)? {
                rows[index] = lines;
                report.ocr_reused += 1;
            } else {
                missing.push(index)
            }
        }
        Ok(())
    })?;
    let hash = job.hash;
    let engine = job.engine.clone();
    if whole && !missing.is_empty() {
        let Some(pages) = gate.recognize(job).filter(|p| p.len() == count) else {
            return Ok(None);
        };
        report.ocr_pages += count;
        rows = pages;
        writer.transaction(|batch| {
            for (i, lines) in rows.iter().enumerate() {
                batch.save_page(&hash, i as u32, &engine, lines)?;
            }
            Ok(())
        })?;
    } else {
        for i in missing {
            gate.wait();
            job.page = Some(i as u32);
            let Some(mut response) = gate.recognize(job.clone()).filter(|p| p.len() == 1) else {
                return Ok(None);
            };
            rows[i] = response.remove(0);
            report.ocr_pages += 1;
            writer.transaction(|batch| batch.save_page(&hash, i as u32, &engine, &rows[i]))?;
        }
    }
    let mut flags = 0;
    let mut replace = vec![false; count];
    for (i, page) in doc.pages.iter().enumerate() {
        if page.garbled {
            flags |= GARBLED
        }
        if confidence(&rows[i]).is_some_and(|c| c < 0.8) {
            flags |= LOW_CONFIDENCE
        }
        replace[i] = (whole || page.garbled) && !rows[i].is_empty();
    }
    let recognized = extract::recognized(&rows);
    if recognized.text.trim().is_empty() {
        return Ok(None);
    }
    ocr::merge(&mut doc.document, recognized, &replace);
    Ok(Some(flags))
}
