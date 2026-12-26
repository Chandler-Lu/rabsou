// SPDX-License-Identifier: AGPL-3.0-only
use super::{
    Confirmations, Decision, Notice, Result, consent::Preview, db, decide, parse, settings,
};
use reqwest::blocking::{Client, Request};
use serde::Serialize;
use std::{io::Read, path::Path, time::Duration};

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Purpose {
    Ocr,
    Pdf,
    Chat,
    Embedding,
    Query,
}

impl Purpose {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Ocr | Self::Pdf => "ocr",
            Self::Chat => "chat",
            Self::Embedding | Self::Query => "embedding",
        }
    }
}

pub enum Payload {
    Pdf(u32),
    Page { number: u32, png: Vec<u8> },
    Text(String),
}

pub struct Item {
    pub root: i64,
    pub identity: String,
    pub file: i64,
    pub name: String,
    pub payload: Payload,
}

impl Item {
    fn preview(&self) -> Preview {
        let (pages, text) = match &self.payload {
            Payload::Pdf(pages) => (vec![*pages], None),
            Payload::Page { number, .. } => (vec![*number], None),
            Payload::Text(text) => (vec![], Some(text.clone())),
        };
        Preview {
            name: self.name.clone(),
            pages,
            text,
        }
    }
    fn count(&self) -> db::FileCount {
        let (chars, pages) = match &self.payload {
            Payload::Pdf(pages) => (0, *pages),
            Payload::Page { .. } => (0, 1),
            Payload::Text(text) => (text.chars().count() as i64, 0),
        };
        db::FileCount {
            kind: None,
            turn: None,
            path: format!("#{}/#{}", self.root, self.file),
            chars,
            pages,
        }
    }
}

pub enum Body {
    Png(Vec<u8>),
    Json(Vec<u8>),
}

pub struct Response {
    pub status: u16,
    pub bytes: Vec<u8>,
}

const NETWORK: &str = "连接外部服务失败";
const AUDIT: &str = "外发设置已变更或无法写入记录";
const LIMIT: u64 = 16 * 1024 * 1024;

pub(crate) fn client_builder(endpoint: &url::Url) -> reqwest::blocking::ClientBuilder {
    crate::network::builder(endpoint)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(Duration::from_secs(60))
}

pub(crate) fn client(endpoint: &url::Url) -> Result<Client> {
    client_builder(endpoint).build().map_err(|_| NETWORK)
}

fn execute(client: Client, request: Request) -> Result<Response> {
    execute_bounded(client, request, LIMIT)
}

pub(crate) fn execute_bounded(client: Client, request: Request, limit: u64) -> Result<Response> {
    let response = client.execute(request).map_err(|e| {
        if e.is_timeout() {
            "外部服务超时"
        } else {
            NETWORK
        }
    })?;
    let status = response.status().as_u16();
    let mut bytes = Vec::new();
    response
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| NETWORK)?;
    if bytes.len() as u64 > limit {
        return Err("外部服务返回内容过大");
    }
    Ok(Response { status, bytes })
}

/// 编码器只接收通过本次检查的文件，不能复用确认前拼装的请求体。
pub fn send(
    dir: &Path,
    prompts: &Confirmations,
    purpose: Purpose,
    items: Vec<Item>,
    encode: impl FnOnce(Vec<Item>) -> Result<Body>,
) -> Result<Response> {
    dispatch(dir, prompts, purpose, items, encode, execute)
}

fn dispatch(
    dir: &Path,
    prompts: &Confirmations,
    purpose: Purpose,
    mut items: Vec<Item>,
    encode: impl FnOnce(Vec<Item>) -> Result<Body>,
    transport: impl FnOnce(Client, Request) -> Result<Response>,
) -> Result<Response> {
    let snapshot = db::load(dir).map_err(|_| super::READ)?;
    let config = settings(&snapshot)?;
    let policy = &config.policy;
    if policy.endpoint.is_empty() {
        return Err("没有配置外部接口");
    }
    let endpoint = parse(&policy.endpoint)?;
    let (manual, counts) = authorize(&config, &endpoint, prompts, purpose, &mut items, false)?;
    let (mime, body) = match encode(items)? {
        Body::Png(png) => ("image/png", png),
        Body::Json(bytes) => ("application/json", bytes),
    };
    let origin = endpoint.origin().ascii_serialization();
    let client = client(&endpoint)?;
    let request = client
        .post(endpoint)
        .header("Content-Type", mime)
        .body(body)
        .build()
        .map_err(|_| NETWORK)?;
    let log = db::begin(
        dir,
        &snapshot,
        purpose.code(),
        &origin,
        if manual { "manual" } else { "auto" },
        &counts,
    )
    .map_err(|_| AUDIT)?;
    let response = transport(client, request)?;
    if (200..300).contains(&response.status) {
        db::success(dir, log).map_err(|_| "发送完成，无法更新记录")?;
    }
    Ok(response)
}

#[cfg(test)]
mod tests;

pub(super) fn authorize(
    config: &super::Settings,
    endpoint: &url::Url,
    prompts: &Confirmations,
    purpose: Purpose,
    items: &mut Vec<Item>,
    embedded: bool,
) -> Result<(bool, Vec<db::FileCount>)> {
    let policy = &config.policy;
    let mut manual = false;
    items.retain(|item| {
        let Some(root) = config
            .roots
            .iter()
            .find(|r| r.id == item.root && r.identity == item.identity)
        else {
            return false;
        };
        let decision = if embedded {
            match policy.global.max(root.mode.unwrap_or(policy.global)) {
                super::Mode::Off => Decision::Deny,
                super::Mode::Manual => Decision::AskUser,
                super::Mode::Auto => Decision::Allow,
            }
        } else {
            decide(endpoint, policy.global, root.mode, &policy.trusted)
        };
        match decision {
            Decision::Deny => false,
            Decision::AskUser => {
                manual = true;
                true
            }
            Decision::Allow => true,
        }
    });
    if items.is_empty() {
        return Err("已禁止外发");
    }
    if manual
        && !prompts.ask(Notice {
            batch_files: 0,
            verify: false,
            request_id: 0,
            endpoint: endpoint.to_string(),
            purpose,
            files: items.iter().map(Item::preview).collect(),
            closed: false,
            probe: false,
        })
    {
        return Err("未同意本次发送");
    }
    let counts: Vec<_> = items.iter().map(Item::count).collect();
    Ok((manual, counts))
}
