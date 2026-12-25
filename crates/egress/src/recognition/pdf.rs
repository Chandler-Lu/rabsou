// SPDX-License-Identifier: AGPL-3.0-only
//! 单份文档只提交一次。轮询超时保留原任务标识，下次重试先查原任务。
use super::*;
use crate::Pdf;
use reqwest::blocking::multipart::{Form, Part};
use serde_json::json;
use std::io::{Cursor, Read};
use url::Url;

const UPLOAD: &str = "mineru.oss-cn-shanghai.aliyuncs.com";
const RESULTS: &str = "cdn-mineru.openxlab.org.cn";
const UNEXPECTED: &str = "解析服务返回了未经允许的临时地址";
const POLLS: usize = 120;

fn signed(value: &Value, host: &str) -> Result<Url> {
    let url = Url::parse(string(value)?).map_err(|_| UNEXPECTED)?;
    if url.scheme() != "https"
        || url.host_str() != Some(host)
        || url.port().is_some()
        || url.password().is_some()
        || !url.username().is_empty()
        || url.fragment().is_some()
    {
        return Err(UNEXPECTED);
    }
    Ok(url)
}

fn read(path: &Path, job: &Document, limit: u64) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).map_err(|_| CHANGED)?;
    if file.metadata().map_err(|_| CHANGED)?.len() > limit {
        return Err(TOO_BIG);
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| CHANGED)?;
    if bytes.len() as u64 > limit {
        return Err(TOO_BIG);
    }
    if blake3::hash(&bytes).as_bytes() != &job.hash {
        return Err(CHANGED);
    }
    Ok(bytes)
}

fn batch(value: &Value) -> Result<&Value> {
    match value["code"].as_i64() {
        Some(0) => Ok(&value["data"]),
        Some(-60009) => Err(LIMIT),
        Some(-60005 | -60006) => Err(TOO_BIG),
        _ if matches!(value["code"].as_str(), Some("A0202" | "A0211")) => Err(AUTH),
        _ => Err(FAILED),
    }
}

fn valid_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(BAD);
    }
    Ok(())
}

fn submit_mineru(s: &mut Session<'_>, key: &str, bytes: Vec<u8>) -> Result<String> {
    let body = json!({"files":[{"name":"document.pdf"}],"model_version":"vlm"});
    let response = s.json(
        s.client
            .post(service::MINERU)
            .bearer_auth(key)
            .header("Content-Type", "application/json")
            .body(body.to_string()),
        false,
    )?;
    let data = batch(&response)?;
    let id = string(&data["batch_id"])?;
    valid_id(id)?;
    let url = signed(&data["file_urls"][0], UPLOAD)?;
    // 临时地址不附带平台凭据，也不额外设置 Content-Type。
    s.send(s.client.put(url).body(bytes), true, MAX_RESULT)?;
    Ok(id.to_owned())
}

fn poll_mineru(s: &mut Session<'_>, id: &str, key: &str, count: usize) -> Result<Option<Pages>> {
    let response = s.json(
        s.client
            .get(format!(
                "https://mineru.net/api/v4/extract-results/batch/{id}"
            ))
            .bearer_auth(key),
        false,
    )?;
    let result = &batch(&response)?["extract_result"][0];
    match string(&result["state"])? {
        "done" => {
            let url = signed(&result["full_zip_url"], RESULTS)?;
            let zip = s.send(s.client.get(url), false, MAX_PDF)?;
            archive(zip, count).map(Some)
        }
        "waiting-file" | "pending" | "running" | "converting" => Ok(None),
        "failed" => Err(FAILED),
        _ => Err(BAD),
    }
}

/// 只读内容清单，忽略所有资源文件。即使条目伪造大小也受实际解压字节上限约束。
fn archive(bytes: Vec<u8>, count: usize) -> Result<Pages> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| BAD)?;
    if zip.len() > 20000 {
        return Err(TOO_BIG);
    }
    let name = zip
        .file_names()
        .flatten()
        .find(|name| name.ends_with("content_list.json"))
        .ok_or(BAD)?
        .into_owned();
    let entry = zip.by_name(&name).map_err(|_| BAD)?;
    if entry.size() > MAX_RESULT {
        return Err(TOO_BIG);
    }
    let mut bytes = Vec::new();
    entry
        .take(MAX_RESULT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| BAD)?;
    if bytes.len() as u64 > MAX_RESULT {
        return Err(TOO_BIG);
    }
    let items: Vec<Value> = serde_json::from_slice(&bytes).map_err(|_| BAD)?;
    let mut pages = vec![vec![]; count];
    for item in items {
        let page = item["page_idx"].as_u64().ok_or(BAD)?;
        let rows = pages.get_mut(page as usize).ok_or(BAD)?;
        let rect = coordinates(&item["bbox"], 1000.).unwrap_or(FULL);
        for field in [
            "text",
            "table_caption",
            "table_body",
            "table_footnote",
            "image_caption",
            "image_footnote",
            "list_items",
            "code_body",
        ] {
            for part in item[field]
                .as_array()
                .map_or(std::slice::from_ref(&item[field]), Vec::as_slice)
            {
                if let Some(value) = part.as_str().filter(|v| !v.is_empty()) {
                    rows.push(line(value, 1., rect)?);
                }
            }
        }
    }
    Ok(pages)
}

fn coordinates(value: &Value, scale: f32) -> Option<[f32; 4]> {
    let rect = serde_json::from_value::<[f32; 4]>(value.clone())
        .ok()?
        .map(|x| x / scale);
    line("", 1., rect).ok().map(|l| l.rect)
}

fn submit_uni(s: &mut Session<'_>, id: &str, key: &str, bytes: Vec<u8>) -> Result<()> {
    let file = Part::bytes(bytes)
        .file_name("document.pdf")
        .mime_str("application/pdf")
        .map_err(|_| BAD)?;
    let form = Form::new()
        .text("token", id.to_string())
        .text("sync", "false")
        .text("textual", "2")
        .text("equation", "2")
        .text("table", "2")
        .text("molecule", "1")
        .part("file", file);
    let response = s.json(
        s.client
            .post(service::UNI)
            .header("X-API-Key", key)
            .multipart(form),
        true,
    )?;
    if response["status"] == "error" {
        return Err(FAILED);
    }
    Ok(())
}

fn poll_uni(s: &mut Session<'_>, id: &str, key: &str, count: usize) -> Result<Option<Pages>> {
    let body = json!({"token":id,"content":true,"objects":true,"textual":"plain","equation":"markdown","table":"markdown"});
    let data = s.json(
        s.client
            .post("https://uniparser.dp.tech/get-formatted")
            .header("X-API-Key", key)
            .header("Content-Type", "application/json")
            .body(body.to_string()),
        false,
    )?;
    match string(&data["status"])? {
        "error" => return Err(FAILED),
        "undefined" | "waiting" | "processing" => return Ok(None),
        "success" if data["payment_pending"] == true => return Ok(None),
        "success" => {}
        _ => return Err(BAD),
    }
    let mut pages = vec![vec![]; count];
    if let Some(items) = data["objects"].as_array() {
        for block in items {
            let Some(value) = block["str"].as_str().filter(|v| !v.is_empty()) else {
                continue;
            };
            let page = block["page"].as_u64().ok_or(BAD)?;
            let conf = block["confidence"].as_f64().unwrap_or(1.) as f32;
            let rect = coordinates(&block["float_xyxy"], 1.).unwrap_or(FULL);
            pages
                .get_mut(page as usize)
                .ok_or(BAD)?
                .push(line(value, conf, rect)?);
        }
    }
    if pages.iter().all(Vec::is_empty) && count == 1 {
        pages[0].push(line(string(&data["content"])?, 1., FULL)?);
    }
    Ok(Some(pages))
}

pub(super) fn process(
    s: &mut Session<'_>,
    job: &Document,
    provider: Pdf,
    path: &Path,
    key: &str,
    endpoint: &str,
) -> Result<Pages> {
    let mineru = match provider {
        Pdf::OcrSpace => {
            let limit = ocrspace::pdf_limit(endpoint, job.pages)?;
            let bytes = read(path, job, limit)?;
            return ocrspace::document(s, endpoint, key, bytes, job.pages);
        }
        Pdf::Deepseek => {
            if job.pages > 1000 {
                return Err(TOO_BIG);
            }
            let bytes = read(path, job, deepseek::MAX_FILE as u64)?;
            return deepseek::recognize(s, key, bytes, Some(job.pages));
        }
        Pdf::Mineru => true,
        Pdf::Uniparser => false,
        _ => return Err(CHANGED),
    };
    if job.pages > if mineru { 200 } else { 2000 } {
        return Err(TOO_BIG);
    }
    let mut hash = blake3::Hasher::new();
    hash.update(job.engine.as_bytes())
        .update(&job.hash)
        .update(key.as_bytes());
    let account = format!("task-{}", hash.finalize().to_hex());
    let id = if let Some(token) = s.transport.pending(&account, None)? {
        token
    } else {
        let bytes = read(path, job, MAX_PDF)?;
        if mineru {
            let id = submit_mineru(s, key, bytes)?;
            s.transport.pending(&account, Some(&id))?;
            id
        } else {
            let id = uuid::Uuid::new_v4().simple().to_string();
            s.transport.pending(&account, Some(&id))?;
            if let Err(e) = submit_uni(s, &id, key, bytes) {
                if matches!(e, AUTH | LIMIT | TOO_BIG | FAILED | CHANGED) {
                    s.transport.pending(&account, Some(""))?;
                }
                return Err(e);
            }
            id
        }
    };
    valid_id(&id)?;
    let start = std::time::Instant::now();
    for turn in 0..POLLS {
        if turn > 0 {
            s.transport.wait()
        }
        if start.elapsed() >= Duration::from_secs(360) {
            break;
        }
        let result = if mineru {
            poll_mineru(s, &id, key, job.pages as usize)
        } else {
            poll_uni(s, &id, key, job.pages as usize)
        };
        match result {
            Ok(None) => continue,
            Ok(Some(pages)) => {
                s.transport.pending(&account, Some(""))?;
                return Ok(pages);
            }
            Err(e) => {
                if e == FAILED {
                    s.transport.pending(&account, Some(""))?;
                }
                return Err(e);
            }
        }
    }
    Err(TIMEOUT)
}
