// SPDX-License-Identifier: AGPL-3.0-only
//! 一次识别对应一次授权。鉴权、提交、查询、取回分开处理，只有内容请求写外发记录。
mod deepseek;
mod ocrspace;
mod page;
mod pdf;
mod tencent;
use crate::{
    Confirmations, Credential, Item, Payload, Purpose, Response, Result, db, parse, send, service,
    settings,
};
use reqwest::blocking::{Client, RequestBuilder};
use serde_json::Value;
use std::{path::Path, time::Duration};
use store::egress::Document;
use text::OcrLine;

const BAD: &str = "识别服务返回的数据格式不正确";
const INCOMPLETE: &str = "识别结果已截断，未返回完整文字";
const CHANGED: &str = "外发设置或来源文件已更改";
const LIMIT: &str = "识别服务限流或额度不足，请稍后手动重试";
const AUTH: &str = "识别服务鉴权失败，请检查密钥和权限";
const TIMEOUT: &str = "外部服务超时";
const FAILED: &str = "外部识别失败";
const TOO_BIG: &str = "文件超过识别服务限制";
const MAX_RESULT: u64 = 16 * 1024 * 1024;
const MAX_PAGES: u32 = 10000;
pub const MAX_PDF: u64 = 200 * 1024 * 1024;

pub struct Picture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

type Pages = Vec<Vec<OcrLine>>;

/// 上传统一使用合成文件名，避免携带源文件名和路径。
fn upload_part(bytes: Vec<u8>, pdf: bool) -> Result<reqwest::blocking::multipart::Part> {
    let (name, mime) = if pdf {
        ("document.pdf", "application/pdf")
    } else {
        ("page.png", "image/png")
    };
    reqwest::blocking::multipart::Part::bytes(bytes)
        .file_name(name)
        .mime_str(mime)
        .map_err(|_| FAILED)
}

trait Transport {
    fn credentials(&self, service: service::Service<'_>) -> Result<Credential> {
        service::credential(service)
    }
    fn execute(
        &mut self,
        client: Client,
        request: reqwest::blocking::Request,
        limit: u64,
    ) -> Result<Response> {
        send::execute_bounded(client, request, limit)
    }
    fn wait(&self) {
        std::thread::sleep(Duration::from_secs(3))
    }
    fn pending(&self, account: &str, value: Option<&str>) -> Result<Option<String>> {
        service::raw_vault(account, value)
    }
}

struct Network;
impl Transport for Network {}

struct Session<'a> {
    dir: &'a Path,
    snapshot: db::Snapshot,
    client: Client,
    transport: &'a mut dyn Transport,
    manual: bool,
    counts: Vec<db::FileCount>,
}

impl Session<'_> {
    fn send(&mut self, request: RequestBuilder, content: bool, limit: u64) -> Result<Vec<u8>> {
        self.checked(request, content, limit, Ok)
    }

    // 同步识别接口也会用 HTTP 200 返回业务错误，解析成功后才标记成功。
    fn checked<T>(
        &mut self,
        request: RequestBuilder,
        content: bool,
        limit: u64,
        decode: impl FnOnce(Vec<u8>) -> Result<T>,
    ) -> Result<T> {
        let request = request.build().map_err(|_| FAILED)?;
        let id = if content {
            let origin = request.url().origin().ascii_serialization();
            Some(
                db::begin(
                    self.dir,
                    &self.snapshot,
                    "ocr",
                    &origin,
                    if self.manual { "manual" } else { "auto" },
                    &self.counts,
                )
                .map_err(|_| CHANGED)?,
            )
        } else {
            if db::load(self.dir).map_err(|_| CHANGED)? != self.snapshot {
                return Err(CHANGED);
            }
            None
        };
        let response = self
            .transport
            .execute(self.client.clone(), request, limit)?;
        match response.status {
            200..=299 => {}
            401 | 403 => return Err(AUTH),
            408 | 504 => return Err(TIMEOUT),
            413 => return Err(TOO_BIG),
            402 | 429 => return Err(LIMIT),
            _ => return Err(FAILED),
        }
        let result = decode(response.bytes)?;
        if let Some(id) = id {
            db::success(self.dir, id).map_err(|_| "无法更新外发记录")?;
        }
        Ok(result)
    }

    fn json(&mut self, request: RequestBuilder, content: bool) -> Result<Value> {
        serde_json::from_slice(&self.send(request, content, MAX_RESULT)?).map_err(|_| BAD)
    }
}

/// 仅在通过策略和逐次确认后，才渲染页面或读取整份 PDF。
pub fn recognize(
    dir: &Path,
    prompts: &Confirmations,
    job: &Document,
    path: &Path,
    render: impl FnOnce(Option<usize>) -> Result<Picture>,
) -> Result<Pages> {
    run(dir, prompts, job, path, render, &mut Network)
}

fn run(
    dir: &Path,
    prompts: &Confirmations,
    job: &Document,
    path: &Path,
    render: impl FnOnce(Option<usize>) -> Result<Picture>,
    transport: &mut dyn Transport,
) -> Result<Pages> {
    let snapshot = db::load(dir).map_err(|_| CHANGED)?;
    let settings = settings(&snapshot)?;
    let policy = &settings.policy;
    let plan = policy.plan();
    let whole = job.page.is_none();
    let pdf = path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("pdf"));
    let engine = if job.embedded {
        plan.embedded
    } else if pdf {
        plan.pdf
    } else {
        plan.image
    };
    if engine.as_deref() != Some(&job.engine)
        || whole != (pdf && plan.whole)
        || (job.embedded && (whole || pdf || job.pages > 200))
        || job.pages == 0
        || job.pages > MAX_PAGES
        || job.page.is_some_and(|n| n >= job.pages)
    {
        return Err(CHANGED);
    }
    let slot = if whole {
        crate::api::KeySlot::Pdf
    } else {
        policy.image_slot(job.embedded)
    };
    let service = policy.service(slot).ok_or(CHANGED)?;
    let endpoint = parse(service.endpoint)?;
    let purpose = if whole { Purpose::Pdf } else { Purpose::Ocr };
    let name = path
        .file_name()
        .ok_or(CHANGED)?
        .to_string_lossy()
        .to_string();
    let mut items = vec![Item {
        root: job.root,
        identity: job.identity.clone(),
        // 新文件尚未入库。审计以内容哈希的前 63 位标识，不写入路径。
        file: i64::from_le_bytes(job.hash[..8].try_into().unwrap()) & i64::MAX,
        name,
        payload: match job.page {
            Some(n) => Payload::Page {
                number: n,
                png: vec![],
            },
            None => Payload::Pdf(job.pages),
        },
    }];
    if job.embedded {
        let rule = settings
            .roots
            .iter()
            .find(|r| r.id == job.root && r.identity == job.identity)
            .ok_or(CHANGED)?;
        if policy.global.max(rule.mode.unwrap_or(policy.global)) == crate::Mode::Off {
            // 只写编号和零发送量，禁止获取凭据、渲染或发送图片。
            let blocked = db::FileCount {
                kind: None,
                turn: None,
                path: format!("#{}/#{}", job.root, items[0].file),
                pages: 0,
                chars: 0,
            };
            db::begin(
                dir,
                &snapshot,
                "ocr",
                &endpoint.origin().ascii_serialization(),
                "off",
                &[blocked],
            )
            .map_err(|_| CHANGED)?;
            return Err("已禁止外发");
        }
    }
    let (manual, counts) = send::authorize(
        &settings,
        &endpoint,
        prompts,
        purpose,
        &mut items,
        job.embedded,
    )?;
    let credential = transport.credentials(service)?;
    if !matches!(service.image, crate::Image::Http | crate::Image::Vision) {
        credential.validate(service)?;
    }
    let mut session = Session {
        dir,
        snapshot,
        client: send::client(&endpoint)?,
        transport,
        manual,
        counts,
    };
    let pages = if whole {
        pdf::process(
            &mut session,
            job,
            policy.pdf,
            path,
            &credential.key,
            service.endpoint,
        )?
    } else {
        vec![page::process(
            &mut session,
            service,
            &credential,
            render(service.image.png_limit(service.endpoint))?,
        )?]
    };
    if pages
        .iter()
        .flatten()
        .all(|line| line.text.trim().is_empty())
    {
        return Err("识别服务未返回文字");
    }
    Ok(pages)
}

fn line(text: &str, conf: f32, rect: [f32; 4]) -> Result<OcrLine> {
    if !rect.iter().all(|v| (0.0..=1.0).contains(v))
        || rect[0] >= rect[2]
        || rect[1] >= rect[3]
        || !(0.0..=1.0).contains(&conf)
    {
        return Err(BAD);
    }
    Ok(OcrLine {
        text: text.to_owned(),
        rect,
        conf,
    })
}
const FULL: [f32; 4] = [0., 0., 1., 1.];

fn string(value: &Value) -> Result<&str> {
    value.as_str().filter(|s| !s.is_empty()).ok_or(BAD)
}

#[cfg(test)]
mod tests;
