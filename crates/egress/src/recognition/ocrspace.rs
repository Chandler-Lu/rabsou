// SPDX-License-Identifier: AGPL-3.0-only
//! OCR.Space 的图片和整份 PDF 共用上传接口，按页检查结果。
use super::*;
use reqwest::{blocking::multipart::Form, header::HeaderValue};

const FREE_FILE: usize = 1024 * 1024;

pub(super) fn png_limit(endpoint: &str) -> usize {
    if endpoint.is_empty() || endpoint == service::OCR_SPACE {
        FREE_FILE
    } else {
        5 * FREE_FILE
    }
}

pub(super) fn pdf_limit(endpoint: &str, pages: u32) -> Result<u64> {
    if endpoint != service::OCR_SPACE {
        // PRO 与 PRO PDF 使用分配的地址，具体限额由服务端按套餐校验。
        return Ok(MAX_PDF);
    }
    if pages > 3 {
        return Err(TOO_BIG);
    }
    Ok(FREE_FILE as u64)
}

pub(super) fn picture(
    s: &mut Session<'_>,
    endpoint: &str,
    key: &str,
    img: Picture,
) -> Result<Vec<OcrLine>> {
    if img.png.len() > png_limit(endpoint) {
        return Err(TOO_BIG);
    }
    let size = (img.width, img.height);
    recognize(s, endpoint, key, img.png, 1, Some(size))?
        .pop()
        .ok_or(BAD)
}

pub(super) fn document(
    s: &mut Session<'_>,
    endpoint: &str,
    key: &str,
    bytes: Vec<u8>,
    pages: u32,
) -> Result<Pages> {
    recognize(s, endpoint, key, bytes, pages, None)
}

fn recognize(
    s: &mut Session<'_>,
    endpoint: &str,
    key: &str,
    bytes: Vec<u8>,
    count: u32,
    size: Option<(u32, u32)>,
) -> Result<Pages> {
    let mut auth = HeaderValue::from_str(key).map_err(|_| AUTH)?;
    auth.set_sensitive(true);
    // 整份 PDF 的响应缺少光栅尺寸，按页定位即可，无需请求逐字坐标。
    let form = Form::new()
        .text("OCREngine", "2")
        .text("language", "auto")
        .text(
            "isOverlayRequired",
            if size.is_some() { "true" } else { "false" },
        )
        .part("file", upload_part(bytes, size.is_none())?);
    let request = s
        .client
        .post(endpoint)
        .header("apikey", auth)
        .multipart(form);
    s.checked(request, true, MAX_RESULT, |bytes| {
        decode(&bytes, count, size)
    })
}

// 官方示例中退出码既可能是整数也可能是数字字符串。
fn code(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.parse().ok())
}

fn failure(data: &Value) -> &'static str {
    let message = &data["ErrorMessage"];
    let text = message
        .as_str()
        .or_else(|| message[0].as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if text.contains("api key") || text.contains("apikey") {
        AUTH
    } else if text.contains("file size") || text.contains("page limit") {
        TOO_BIG
    } else if text.contains("quota") || text.contains("rate limit") {
        LIMIT
    } else if text.contains("timeout") || code(&data["FileParseExitCode"]) == Some(-20) {
        TIMEOUT
    } else {
        FAILED
    }
}

fn decode(bytes: &[u8], count: u32, size: Option<(u32, u32)>) -> Result<Pages> {
    let data: Value = serde_json::from_slice(bytes).map_err(|_| BAD)?;
    if data["IsErroredOnProcessing"] == true {
        return Err(failure(&data));
    }
    match code(&data["OCRExitCode"]).ok_or(BAD)? {
        1 => {}
        2 => return Err(INCOMPLETE),
        _ => return Err(failure(&data)),
    }
    let pages = data["ParsedResults"].as_array().ok_or(BAD)?;
    if pages.len() != count as usize {
        return Err(INCOMPLETE);
    }
    pages
        .iter()
        .map(|page| {
            if code(&page["FileParseExitCode"]).ok_or(BAD)? != 1 {
                return Err(failure(page));
            }
            lines(page, size)
        })
        .collect()
}

fn lines(page: &Value, size: Option<(u32, u32)>) -> Result<Vec<OcrLine>> {
    // 保留 ParsedText 的标点与中英文空格。只有行数和方向均相符时才使用逐字框。
    let text: Vec<_> = page["ParsedText"]
        .as_str()
        .ok_or(BAD)?
        .lines()
        .filter(|v| !v.trim().is_empty())
        .collect();
    let overlay = &page["TextOverlay"];
    let layout = overlay["Lines"].as_array().filter(|rows| {
        rows.len() == text.len()
            && overlay["HasOverlay"] != false
            && code(&page["TextOrientation"]).unwrap_or(0) == 0
    });
    text.into_iter()
        .enumerate()
        .map(|(i, value)| {
            let rect = layout
                .zip(size)
                .and_then(|(rows, (w, h))| bounds(&rows[i], w, h))
                .unwrap_or(FULL);
            line(value, 1., rect)
        })
        .collect()
}

fn bounds(row: &Value, width: u32, height: u32) -> Option<[f32; 4]> {
    let mut rect = [width as f32, height as f32, 0_f32, 0_f32];
    for word in row["Words"].as_array()? {
        let x = word["Left"].as_f64()? as f32;
        let y = word["Top"].as_f64()? as f32;
        let w = word["Width"].as_f64()? as f32;
        let h = word["Height"].as_f64()? as f32;
        if x < 0. || y < 0. || w <= 0. || h <= 0. || x + w > width as f32 || y + h > height as f32 {
            return None;
        }
        rect = [
            rect[0].min(x),
            rect[1].min(y),
            rect[2].max(x + w),
            rect[3].max(y + h),
        ];
    }
    let [x, y, r, b] = rect;
    let (w, h) = (width as f32, height as f32);
    (x < r && y < b).then_some([x / w, y / h, r / w, b / h])
}
