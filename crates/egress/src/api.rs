// SPDX-License-Identifier: AGPL-3.0-only
//! OpenAI 兼容接口。仅主进程解析地址、读取凭据、校验响应和写审计记录。
use crate::{
    Confirmations, Decision, Image, Notice, Policy, Purpose, Result, consent::Preview, db, decide,
    parse, send, service, settings,
};
use reqwest::blocking::{Client, Request};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read},
    path::Path,
    time::Instant,
};
use url::Url;

const INVALID: &str = "请填写接口地址和模型名称，或同时留空以停用";
const BAD: &str = "模型响应无效，请检查接口类型和模型名称";
const FAILED: &str = "模型请求失败，请检查地址和网络";
const LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Chat,
    Embedding,
    Vision,
}

impl Kind {
    fn purpose(self) -> Purpose {
        match self {
            Self::Chat => Purpose::Chat,
            Self::Embedding => Purpose::Embedding,
            Self::Vision => Purpose::Ocr,
        }
    }
}

#[derive(Default, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub endpoint: String,
    pub model: String,
}

impl Spec {
    pub(super) fn normalize(&mut self, kind: Kind) -> Result<Option<Url>> {
        self.endpoint = self.endpoint.trim().to_owned();
        self.model = self.model.trim().to_owned();
        if self.endpoint.is_empty() && self.model.is_empty() {
            return Ok(None);
        }
        if self.endpoint.is_empty()
            || self.model.is_empty()
            || self.model.len() > 256
            || self.model.chars().any(char::is_control)
        {
            return Err(INVALID);
        }
        let mut url = parse(&self.endpoint)?;
        let suffix = if kind == Kind::Embedding {
            "/embeddings"
        } else {
            "/chat/completions"
        };
        let path = url.path().trim_end_matches('/').to_owned();
        if !path.ends_with(suffix) {
            if path.ends_with("/embeddings") || path.ends_with("/chat/completions") {
                return Err("接口地址与模型类型不符");
            }
            url.set_path(&format!("{path}{suffix}"));
        } else if url.path().ends_with('/') {
            url.set_path(&path);
        }
        self.endpoint = url.to_string();
        Ok(Some(url))
    }
}

fn account(kind: Kind, url: &Url) -> String {
    format!(
        "api-{}-{}",
        kind.purpose().code(),
        blake3::hash(url.as_str().as_bytes()).to_hex()
    )
}

pub fn set_key(kind: Kind, mut spec: Spec, key: Option<String>) -> Result<()> {
    if kind == Kind::Vision {
        return Err("请从视觉识别设置管理密钥");
    }
    let url = spec.normalize(kind)?.ok_or(INVALID)?;
    if let Some(s) = &key
        && (s.trim().is_empty() || s.chars().any(char::is_control))
    {
        return Err("模型密钥格式不正确");
    }
    service::vault(
        &account(kind, &url),
        Some(key.as_deref().unwrap_or("").trim()),
    )?;
    Ok(())
}

fn config(policy: &Policy, kind: Kind) -> Result<(Url, &str)> {
    let (url, model) = match kind {
        Kind::Chat => (&policy.chat.endpoint, &policy.chat.model),
        Kind::Embedding => (&policy.embedding.endpoint, &policy.embedding.model),
        Kind::Vision if policy.image == Image::Vision => (&policy.endpoint, &policy.model),
        Kind::Vision => return Err("请先选择视觉大模型"),
    };
    if url.is_empty() || model.is_empty() {
        return Err(INVALID);
    }
    Ok((parse(url)?, model))
}

trait Transport {
    fn key(&self, kind: Kind, url: &Url, policy: &Policy) -> Result<String> {
        if kind == Kind::Vision {
            return Ok(service::credential(policy, false)?.key);
        }
        Ok(service::vault(&account(kind, url), None)?.unwrap_or_default())
    }

    fn execute(&self, client: Client, request: Request) -> Result<(u16, Box<dyn Read>)> {
        let reply = client.execute(request).map_err(|e| {
            if e.is_timeout() {
                "模型请求超时"
            } else {
                FAILED
            }
        })?;
        Ok((reply.status().as_u16(), Box::new(reply)))
    }
}

struct Network;
impl Transport for Network {}

fn response_status(status: u16) -> Result<()> {
    match status {
        200..=299 => Ok(()),
        300..=399 => Err("已拒绝重定向，请直接填写最终接口地址"),
        401 | 403 => Err("模型鉴权失败，请检查密钥和权限"),
        404 => Err("未找到模型或接口，请检查名称和地址"),
        429 => Err("模型限流或额度不足，请稍后重试"),
        _ => Err(FAILED),
    }
}

/// 仅传递可见文本，忽略推理、工具和其他扩展字段。流被截断时不接受残缺结果。
fn stream(reader: impl Read, mut emit: impl FnMut(&str) -> Result<()>) -> Result<()> {
    let mut reader = BufReader::new(reader.take(LIMIT + 1));
    let mut line = String::new();
    let mut total = 0;
    let mut has_text = false;
    loop {
        line.clear();
        let n = reader.read_line(&mut line).map_err(|_| FAILED)?;
        total += n as u64;
        if n == 0 || total > LIMIT {
            return Err(BAD);
        }
        let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if data == "[DONE]" {
            return if has_text { Ok(()) } else { Err(BAD) };
        }
        let part: Value = serde_json::from_str(data).map_err(|_| BAD)?;
        if !part["error"].is_null() {
            return Err(BAD);
        }
        let choice = &part["choices"][0];
        if let Some(reason) = choice["finish_reason"].as_str()
            && reason != "stop"
        {
            return Err("模型回复被截断或未正常结束");
        }
        if let Some(text) = choice["delta"]["content"].as_str() {
            has_text |= !text.trim().is_empty();
            emit(text)?;
        }
    }
}

fn vectors(reader: impl Read, count: usize) -> Result<Vec<Vec<f32>>> {
    #[derive(Deserialize)]
    struct Entry {
        index: usize,
        embedding: Vec<f32>,
    }
    #[derive(Deserialize)]
    struct Reply {
        data: Vec<Entry>,
    }
    let mut bytes = Vec::new();
    reader
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| FAILED)?;
    if bytes.len() as u64 > LIMIT {
        return Err(BAD);
    }
    let Reply { mut data } = serde_json::from_slice(&bytes).map_err(|_| BAD)?;
    if count == 0 || data.len() != count {
        return Err(BAD);
    }
    data.sort_unstable_by_key(|e| e.index);
    let dim = data[0].embedding.len();
    if !(1..=65536).contains(&dim) {
        return Err(BAD);
    }
    data.into_iter()
        .enumerate()
        .map(|(i, row)| {
            if row.index != i
                || row.embedding.len() != dim
                || !row.embedding.iter().all(|v| v.is_finite())
                || row.embedding.iter().all(|v| *v == 0.)
            {
                return Err(BAD);
            }
            Ok(row.embedding)
        })
        .collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub elapsed_ms: u128,
    pub dimensions: Option<usize>,
}

const PING: &str = "连通测试，请只回复 OK";
const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAAAAACPAi4CAAAAKUlEQVR4nO3MQREAAAwCIPuX1hD77SAA6VEEAoFAIBAIBAKBQCAQfA8Gpwvw4pr3blgAAAAASUVORK5CYII=";

pub fn probe(dir: &Path, prompts: &Confirmations, kind: Kind) -> Result<Check> {
    probe_with(dir, prompts, kind, &Network)
}

fn probe_with(
    dir: &Path,
    prompts: &Confirmations,
    kind: Kind,
    transport: &dyn Transport,
) -> Result<Check> {
    call(dir, prompts, Task::Probe(kind), transport).map(|r| r.check)
}

pub fn rewrite(
    dir: &Path,
    prompts: &Confirmations,
    instructions: &str,
    question: &str,
) -> Result<String> {
    call(
        dir,
        prompts,
        Task::Rewrite(instructions, question),
        &Network,
    )
    .map(|r| r.text)
}

pub fn question_vector(
    dir: &Path,
    prompts: &Confirmations,
    model: &str,
    question: &str,
) -> Result<Vec<f32>> {
    call(dir, prompts, Task::Vector(model, question), &Network)?
        .vector
        .ok_or(BAD)
}

enum Task<'a> {
    Probe(Kind),
    Rewrite(&'a str, &'a str),
    Vector(&'a str, &'a str),
}
struct Reply {
    check: Check,
    text: String,
    vector: Option<Vec<f32>>,
}

/// 连通测试与检索问题都不带文档。文件片段必须另走逐个目录的授权。
fn call(
    dir: &Path,
    prompts: &Confirmations,
    task: Task<'_>,
    transport: &dyn Transport,
) -> Result<Reply> {
    let snapshot = db::load(dir).map_err(|_| crate::READ)?;
    let policy = settings(&snapshot)?.policy;
    let (kind, question, label) = match task {
        Task::Probe(kind) => (kind, PING, "连通测试"),
        Task::Rewrite(_, question) => {
            if policy.chat.endpoint.is_empty() {
                return Err("请先在设置中配置对话模型");
            }
            (Kind::Chat, question, "自然语言找文件")
        }
        Task::Vector(expected, question) => {
            if fingerprint(&policy).as_deref() != Some(expected)
                || !snapshot
                    .grants
                    .values()
                    .any(|g| g.model == expected && !g.paused)
            {
                return Err("向量接口已变更或没有启用的目录");
            }
            (Kind::Embedding, question, "语义检索问题")
        }
    };
    if question.trim().is_empty() || question.chars().count() > 2000 {
        return Err("问题为空或过长");
    }
    let (url, model) = config(&policy, kind)?;
    let manual = match decide(&url, policy.global, None, &policy.trusted) {
        Decision::Deny => return Err("已关闭外发，请先选择每次确认或自动发送"),
        Decision::AskUser => true,
        Decision::Allow => false,
    };
    let purpose = if matches!(task, Task::Vector(..)) {
        Purpose::Query
    } else {
        kind.purpose()
    };
    let vision = kind == Kind::Vision;
    if manual
        && !prompts.ask(Notice {
            request_id: 0,
            endpoint: url.to_string(),
            purpose,
            closed: false,
            probe: matches!(task, Task::Probe(_)),
            files: vec![Preview {
                name: if vision {
                    "连通测试 · 合成白色图片"
                } else {
                    label
                }
                .into(),
                pages: vec![],
                text: Some(question.into()),
            }],
        })
    {
        return Err("未同意本次发送");
    }
    let body = match kind {
        Kind::Embedding => json!({"model":model,"input":[question],"encoding_format":"float"}),
        Kind::Chat => {
            let mut messages = Vec::new();
            if let Task::Rewrite(instructions, _) = task {
                messages.push(json!({"role":"system","content":instructions}));
            }
            messages.push(json!({"role":"user","content":question}));
            json!({"model":model,"stream":true,"messages":messages})
        }
        Kind::Vision => json!({"model":model,"stream":true,"messages":[{"role":"user","content":[
            {"type":"text","text":PING},{"type":"image_url","image_url":{"url":format!("data:image/png;base64,{PIXEL}")}}
        ]}]}),
    };
    let client = send::client()?;
    let key = transport.key(kind, &url, &policy)?;
    let mut request = client
        .post(url.clone())
        .header("Content-Type", "application/json")
        .body(body.to_string());
    if !key.is_empty() {
        request = request.bearer_auth(key);
    }
    let request = request.build().map_err(|_| FAILED)?;
    let log = db::begin(
        dir,
        &snapshot,
        purpose.code(),
        &url.origin().ascii_serialization(),
        if manual { "manual" } else { "auto" },
        &[db::FileCount {
            path: label.into(),
            chars: question.chars().count() as i64,
            pages: u32::from(vision),
        }],
    )
    .map_err(|_| "设置已更改或无法记录外发")?;
    let started = Instant::now();
    let (status, reader) = transport.execute(client, request)?;
    response_status(status)?;
    let mut text = String::new();
    let vector = if kind == Kind::Embedding {
        vectors(reader, 1)?.pop()
    } else {
        stream(reader, |delta| {
            if text.len() + delta.len() > 16384 {
                return Err(BAD);
            }
            text.push_str(delta);
            Ok(())
        })?;
        None
    };
    db::success(dir, log).map_err(|_| "无法更新外发记录")?;
    Ok(Reply {
        check: Check {
            elapsed_ms: started.elapsed().as_millis(),
            dimensions: vector.as_ref().map(Vec::len),
        },
        text,
        vector,
    })
}

#[cfg(test)]
mod tests;

mod embedding;
pub(super) use embedding::fingerprint;
pub use embedding::{VectorAction, embed, set_embedding};

mod answer;
pub use answer::{Answer, Evidence, Reference, answer};
