// SPDX-License-Identifier: AGPL-3.0-only
//! 腾讯云通用文字识别（高精度版）。签名和发送共用同一份 JSON 字节。
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HOST, HeaderValue};
use ring::{digest, hmac};
use time::OffsetDateTime;
use zeroize::Zeroizing;

// 腾讯限制的是 Base64 编码后的长度，每 3 个字节编码为 4 个字符。
pub(super) const MAX_PNG: usize = 10 * 1024 * 1024 / 4 * 3;
const ACTION: &str = "GeneralAccurateOCR";
const TYPE: &str = "application/json; charset=utf-8";
const SIGNED: &str = "content-type;host;x-tc-action";

fn sha256(data: &[u8]) -> String {
    hex::encode(digest::digest(&digest::SHA256, data))
}

fn mac(key: &[u8], message: &str) -> hmac::Tag {
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), message.as_bytes())
}

fn request(
    client: &Client,
    key: &Credential,
    png: Vec<u8>,
    now: OffsetDateTime,
) -> Result<RequestBuilder> {
    if png.len() > MAX_PNG {
        return Err(TOO_BIG);
    }
    let body = format!(r#"{{"ImageBase64":"{}"}}"#, STANDARD.encode(png));
    let url = parse(service::TENCENT)?;
    let host = url.host_str().ok_or(BAD)?;
    let timestamp = now.unix_timestamp();
    let date = now.to_offset(time::UtcOffset::UTC).date().to_string();
    let canonical = format!(
        "POST\n/\n\ncontent-type:{TYPE}\nhost:{host}\nx-tc-action:{}\n\n{SIGNED}\n{}",
        ACTION.to_ascii_lowercase(),
        sha256(body.as_bytes())
    );
    let scope = format!("{date}/ocr/tc3_request");
    let sign = format!(
        "TC3-HMAC-SHA256\n{timestamp}\n{scope}\n{}",
        sha256(canonical.as_bytes())
    );
    let secret = Zeroizing::new(format!("TC3{}", key.secret));
    let date_key = mac(secret.as_bytes(), &date);
    let service_key = mac(date_key.as_ref(), "ocr");
    let signing_key = mac(service_key.as_ref(), "tc3_request");
    let signature = hex::encode(mac(signing_key.as_ref(), &sign));
    let mut authorization = HeaderValue::from_str(&format!(
        "TC3-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={SIGNED}, Signature={signature}",
        key.key
    ))
    .map_err(|_| AUTH)?;
    authorization.set_sensitive(true);
    Ok(client
        .post(service::TENCENT)
        .header(HOST, host)
        .header(CONTENT_TYPE, TYPE)
        .header("X-TC-Action", ACTION)
        .header("X-TC-Version", "2018-11-19")
        .header("X-TC-Timestamp", timestamp.to_string())
        .header(AUTHORIZATION, authorization)
        .body(body))
}

fn error(code: &str) -> &'static str {
    match code {
        "FailedOperation.ImageNoText" => "识别服务未返回文字",
        "FailedOperation.EngineRecognizeTimeout" => TIMEOUT,
        "FailedOperation.ImageSizeTooLarge" | "LimitExceeded.TooLargeFileError" => TOO_BIG,
        "FailedOperation.UnOpenError" => AUTH,
        _ => match code.split('.').next() {
            Some("AuthFailure" | "UnauthorizedOperation" | "OperationDenied") => AUTH,
            Some(
                "RequestLimitExceeded"
                | "LimitExceeded"
                | "ResourceUnavailable"
                | "ResourcesSoldOut",
            ) => LIMIT,
            _ => FAILED,
        },
    }
}

#[test]
fn tc3_signs_the_exact_body_with_the_utc_date() {
    // 用 Node.js crypto 按腾讯云 TC3 规则独立生成的合成样本结果。
    let key = Credential {
        key: "fixture".into(),
        secret: "synthetic-only".into(),
    };
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000)
        .unwrap()
        .to_offset(time::UtcOffset::from_hms(8, 0, 0).unwrap());
    let client = send::client(&parse(service::TENCENT).unwrap()).unwrap();
    let req = request(&client, &key, b"png".to_vec(), now)
        .unwrap()
        .build()
        .unwrap();
    let auth = &req.headers()[AUTHORIZATION];
    assert!(auth.is_sensitive());
    assert!(
        auth == concat!(
            "TC3-HMAC-SHA256 Credential=fixture/2023-11-14/ocr/tc3_request, ",
            "SignedHeaders=content-type;host;x-tc-action, ",
            "Signature=740eb365763637d494f6dedec008ca3d25267de8cd8d08ae977945994a0d60f4"
        )
    );
    assert_eq!(req.headers()["X-TC-Timestamp"], "1700000000");
    assert_eq!(
        req.body().unwrap().as_bytes().unwrap(),
        br#"{"ImageBase64":"cG5n"}"#
    );
    assert!(matches!(
        request(&client, &key, vec![0; MAX_PNG + 1], now),
        Err(TOO_BIG)
    ));
}

fn polygon(row: &Value) -> Option<[f32; 4]> {
    let points = row["Polygon"].as_array()?;
    let mut rect = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for point in points {
        let x = point["X"].as_f64()? as f32;
        let y = point["Y"].as_f64()? as f32;
        rect = [
            rect[0].min(x),
            rect[1].min(y),
            rect[2].max(x),
            rect[3].max(y),
        ];
    }
    (rect[0] < rect[2] && rect[1] < rect[3]).then_some(rect)
}

fn item_polygon(row: &Value) -> Option<[f32; 4]> {
    let item = &row["ItemPolygon"];
    let x = item["X"].as_f64()? as f32;
    let y = item["Y"].as_f64()? as f32;
    Some([
        x,
        y,
        x + item["Width"].as_f64()? as f32,
        y + item["Height"].as_f64()? as f32,
    ])
}

fn decode(bytes: &[u8], width: u32, height: u32) -> Result<Vec<OcrLine>> {
    let data: Value = serde_json::from_slice(bytes).map_err(|_| BAD)?;
    let response = &data["Response"];
    if !response["Error"].is_null() {
        return Err(error(string(&response["Error"]["Code"])?));
    }
    let (w, h) = (width as f32, height as f32);
    let mut lines = Vec::new();
    for row in response["TextDetections"].as_array().ok_or(BAD)? {
        let text = row["DetectedText"].as_str().ok_or(BAD)?;
        if text.trim().is_empty() {
            continue;
        }
        let conf = match &row["Confidence"] {
            Value::Null => 1.,
            value => value.as_f64().ok_or(BAD)? as f32 / 100.,
        };
        // 原图四边形适用于倾斜文字，缺省时使用矩形或整页。
        let rect = polygon(row)
            .or_else(|| item_polygon(row))
            .map(|[x, y, r, b]| [x / w, y / h, r / w, b / h].map(|v| v.clamp(0., 1.)))
            .filter(|a| a[0] < a[2] && a[1] < a[3])
            .unwrap_or(FULL);
        lines.push(line(text, conf, rect)?);
    }
    Ok(lines)
}

pub(super) fn recognize(
    s: &mut Session<'_>,
    key: &Credential,
    img: Picture,
) -> Result<Vec<OcrLine>> {
    let request = request(&s.client, key, img.png, OffsetDateTime::now_utc())?;
    s.checked(request, true, MAX_RESULT, |bytes| {
        decode(&bytes, img.width, img.height)
    })
}
