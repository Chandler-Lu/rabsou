// SPDX-License-Identifier: AGPL-3.0-only
//! DeepSeek 文字识别。图片和整份 PDF 使用同一个同步接口，授权与缓存各自独立。
use super::*;
use regex::Regex;
use reqwest::blocking::multipart::{Form, Part};
use std::sync::LazyLock;

pub(super) const MAX_FILE: usize = 100 * 1024 * 1024;
const PURPOSE: &str = "text_recognition";
const INCOMPLETE: &str = "识别结果已截断，未返回完整文字";

pub(super) fn recognize(
    s: &mut Session<'_>,
    key: &str,
    bytes: Vec<u8>,
    pdf_pages: Option<u32>,
) -> Result<Pages> {
    if bytes.len() > MAX_FILE {
        return Err(TOO_BIG);
    }
    let (name, mime) = if pdf_pages.is_some() {
        ("document.pdf", "application/pdf")
    } else {
        ("page.png", "image/png")
    };
    let file = Part::bytes(bytes)
        .file_name(name)
        .mime_str(mime)
        .map_err(|_| FAILED)?;
    let form = Form::new().text("purpose", PURPOSE).part("file", file);
    // 接口会发送保活换行，最后才返回 JSON。为服务端的 180 秒总时限留出传输时间。
    let request = s
        .client
        .post(service::DEEPSEEK)
        .bearer_auth(key)
        .timeout(Duration::from_secs(190))
        .multipart(form);
    s.checked(request, true, MAX_RESULT, |bytes| {
        decode(&bytes, pdf_pages.unwrap_or(1))
    })
}

fn decode(bytes: &[u8], count: u32) -> Result<Pages> {
    let data: Value = serde_json::from_slice(bytes).map_err(|_| BAD)?;
    let error = &data["error"];
    if !error.is_null() {
        return Err(
            match error["code"].as_str().or_else(|| error["type"].as_str()) {
                Some("gateway_timeout_error" | "timeout") => TIMEOUT,
                Some("authentication_error" | "invalid_api_key") => AUTH,
                Some("insufficient_balance" | "rate_limit_error") => LIMIT,
                _ => FAILED,
            },
        );
    }
    let pages = data["pages"].as_array().ok_or(BAD)?;
    if data["object"] != "ocr.result"
        || data["purpose"] != PURPOSE
        || data["page_count"] != count
        || pages.len() != count as usize
    {
        return Err(BAD);
    }
    pages
        .iter()
        .enumerate()
        .map(|(i, page)| {
            if page["index"] != i {
                return Err(BAD);
            }
            match string(&page["finish_reason"])? {
                "stop" => lines(page["text"].as_str().ok_or(BAD)?),
                "length" => Err(INCOMPLETE),
                _ => Err(BAD),
            }
        })
        .collect()
}

// 坐标是页面宽高的千分比。一个片段跨多个框时，用包围它们的矩形定位。
fn bounds(value: &str) -> Option<[f32; 4]> {
    let boxes: Vec<[f32; 4]> = serde_json::from_str(value).ok()?;
    let mut rect = [1_f32, 1_f32, 0_f32, 0_f32];
    for area in boxes {
        let [x, y, r, b] = area.map(|v| v / 1000.);
        if !(0. <= x && x < r && r <= 1. && 0. <= y && y < b && b <= 1.) {
            return None;
        }
        rect = [
            rect[0].min(x),
            rect[1].min(y),
            rect[2].max(r),
            rect[3].max(b),
        ];
    }
    (rect[0] < rect[2]).then_some(rect)
}

fn lines(text: &str) -> Result<Vec<OcrLine>> {
    // 只解读接口的版面标记。其余正文保留为纯文本，缺少有效坐标时定位到页。
    static LAYOUT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?s)<[｜|]ref[｜|]>(.*?)<[｜|]/ref[｜|]>",
            r"(?:\s*<[｜|]box[｜|]>([^<]*)<[｜|]/box[｜|]>)?",
            r"|<[｜|]box[｜|]>[^<]*<[｜|]/box[｜|]>"
        ))
        .unwrap()
    });
    let mut rows = Vec::new();
    let mut append = |part: &str, rect| -> Result<()> {
        for row in part.lines().filter(|s| !s.trim().is_empty()) {
            rows.push(line(row, 1., rect)?);
        }
        Ok(())
    };
    let mut start = 0;
    for found in LAYOUT.captures_iter(text) {
        let marker = found.get(0).unwrap();
        append(&text[start..marker.start()], FULL)?;
        if let Some(content) = found.get(1) {
            let rect = found
                .get(2)
                .and_then(|v| bounds(v.as_str()))
                .unwrap_or(FULL);
            append(content.as_str(), rect)?;
        }
        start = marker.end();
    }
    append(&text[start..], FULL)?;
    Ok(rows)
}
