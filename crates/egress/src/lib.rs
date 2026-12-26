// SPDX-License-Identifier: AGPL-3.0-only
//! 外发策略和唯一的内容发送入口。只在主进程按需创建 HTTP 客户端。
pub mod api;
pub mod backup;
mod consent;
pub mod loopback;
mod network;
pub use network::set_system_proxy;
pub mod download;
pub mod recognition;
mod send;
mod service;
pub mod update;
pub use consent::{Confirmations, Notice};
pub use send::{Body, Item, Payload, Purpose, Response, send};
use serde::{Deserialize, Serialize};
pub use service::{Credential, Image, Pdf, set_credential};
use std::path::Path;
use store::egress::{self as db, Rule, Snapshot};
use url::{Host, Url};

pub type Result<T> = std::result::Result<T, &'static str>;
const READ: &str = "无法读取外发设置";
const INVALID: &str = "请填写不含凭据、查询参数和片段的 HTTP 或 HTTPS 地址";

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Auto,
    #[default]
    Manual,
    Off,
}

impl Mode {
    fn code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Manual => "manual",
            Self::Off => "off",
        }
    }
}

#[derive(PartialEq, Eq, Debug)]
pub enum Decision {
    Allow,
    AskUser,
    Deny,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ImageSettings {
    pub image: Image,
    pub endpoint: String,
    pub model: String,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    /// 旧配置沿用独立图片的接口与凭据。
    pub embedded: Option<ImageSettings>,
    pub endpoint: String,
    pub image: Image,
    pub pdf: Pdf,
    #[serde(rename = "pdfEndpoint", skip_serializing_if = "String::is_empty")]
    pub pdf_endpoint: String,
    pub model: String,
    pub chat: api::Spec,
    pub embedding: api::Spec,
    pub global: Mode,
    pub trusted: Vec<String>,
}

#[derive(Deserialize, Serialize)]
pub struct Folder {
    pub id: i64,
    pub identity: String,
    pub mode: Option<Mode>,
    #[serde(default)]
    pub vectors: Option<db::Grant>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub policy: Policy,
    pub roots: Vec<Folder>,
    #[serde(default)]
    pub bypass: bool,
    #[serde(default)]
    pub embedding_id: Option<String>,
    #[serde(skip_deserializing)]
    pub local_embedding: Option<local_models::Selection>,
}

fn parse(value: &str) -> Result<Url> {
    let url = Url::parse(value).map_err(|_| INVALID)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || value.contains(['\\', '\n', '\t', '\r'])
    {
        return Err(INVALID);
    }
    Ok(url)
}

fn is_loopback(endpoint: &Url) -> bool {
    match endpoint.host() {
        Some(Host::Domain("localhost")) => true,
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    }
}

fn exempt(endpoint: &Url, trusted: &[String]) -> bool {
    is_loopback(endpoint) || trusted.contains(&endpoint.origin().ascii_serialization())
}

pub fn decide(endpoint: &Url, global: Mode, root: Option<Mode>, trusted: &[String]) -> Decision {
    if exempt(endpoint, trusted) {
        return Decision::Allow;
    }
    match global.max(root.unwrap_or(global)) {
        Mode::Auto => Decision::Allow,
        Mode::Manual => Decision::AskUser,
        Mode::Off => Decision::Deny,
    }
}

fn normalize_image(image: Image, address: &mut String, model: &mut String) -> Result<()> {
    if image == Image::OcrSpace {
        model.clear();
        return service::normalize_space(address);
    }
    *address = address.trim().to_owned();
    *model = model.trim().to_owned();
    if image == Image::Vision && model.is_empty() {
        return Err("请填写视觉模型名称");
    }
    if !address.is_empty() || matches!(image, Image::Http | Image::Vision) {
        let endpoint = parse(address)?;
        if image == Image::Vision
            && endpoint
                .path()
                .trim_end_matches('/')
                .ends_with("/embeddings")
        {
            return Err("接口地址与模型类型不符");
        }
        *address = endpoint.to_string();
    }
    Ok(())
}

impl Policy {
    fn normalize(&mut self) -> Result<bool> {
        for value in &mut self.trusted {
            let address = parse(value.trim())?;
            if address.path() != "/" {
                return Err("可信地址只填协议、主机和端口，不含路径");
            }
            *value = address.origin().ascii_serialization();
        }
        self.trusted.sort();
        self.trusted.dedup();
        normalize_image(self.image, &mut self.endpoint, &mut self.model)?;
        if let Some(config) = &mut self.embedded {
            normalize_image(config.image, &mut config.endpoint, &mut config.model)?;
        }
        if self.pdf == Pdf::Pages && self.image == Image::Local {
            return Err("请先选择图片识别服务");
        }
        if self.pdf == Pdf::OcrSpace {
            service::normalize_space(&mut self.pdf_endpoint)?;
        } else {
            self.pdf_endpoint.clear();
        }
        let mut active = Vec::new();
        for (kind, spec) in [
            (api::Kind::Chat, &mut self.chat),
            (api::Kind::Embedding, &mut self.embedding),
        ] {
            if let Some(url) = spec.normalize(kind)? {
                active.push(exempt(&url, &self.trusted));
            }
        }
        for slot in [
            api::KeySlot::Image,
            api::KeySlot::Embedded,
            api::KeySlot::Pdf,
        ] {
            if let Some(service) = self.service(slot) {
                active.push(exempt(&parse(service.endpoint)?, &self.trusted));
            }
        }
        if active.is_empty() {
            // 兼容早期只保存过地址的配置。旧地址本身不会启动识别。
            if !self.endpoint.is_empty() {
                return Ok(exempt(&parse(&self.endpoint)?, &self.trusted));
            }
            self.global = Mode::Off;
            return Ok(false);
        }
        Ok(active.iter().all(|x| *x))
    }
}

fn settings(snapshot: &Snapshot) -> Result<Settings> {
    let mut policy: Policy = snapshot
        .config
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| READ)?
        .unwrap_or_else(|| Policy {
            embedded: Some(ImageSettings::default()),
            ..Default::default()
        });
    let bypass = policy.normalize()?;
    let roots = snapshot
        .roots
        .iter()
        .map(|rule| {
            let mode = match rule.mode.as_str() {
                "auto" => Some(Mode::Auto),
                "manual" => Some(Mode::Manual),
                "off" => Some(Mode::Off),
                "inherit" => None,
                _ => return Err(READ),
            };
            Ok(Folder {
                id: rule.id,
                identity: rule.identity.clone(),
                mode,
                vectors: snapshot.grants.get(&rule.identity).cloned(),
            })
        })
        .collect::<Result<_>>()?;
    Ok(Settings {
        embedding_id: api::fingerprint(&policy),
        local_embedding: None,
        policy,
        roots,
        bypass,
    })
}

pub fn load(dir: &Path) -> Result<Settings> {
    with_embedding(dir, &db::load(dir).map_err(|_| READ)?)
}

fn with_embedding(dir: &Path, snapshot: &Snapshot) -> Result<Settings> {
    let mut cfg = settings(snapshot)?;
    if let Some(local) = local_models::selected_embedding(dir)? {
        cfg.embedding_id = Some(local.key.clone());
        cfg.local_embedding = Some(local);
    }
    Ok(cfg)
}

pub fn save(dir: &Path, mut edit: Settings) -> Result<Settings> {
    edit.policy.normalize()?;
    let rules = edit
        .roots
        .into_iter()
        .map(|r| Rule {
            id: r.id,
            identity: r.identity,
            mode: r.mode.map_or("inherit", Mode::code).into(),
        })
        .collect::<Vec<_>>();
    let value = serde_json::to_string(&edit.policy).map_err(|_| READ)?;
    db::save(dir, &value, &rules).map_err(|_| "保存失败，请重新打开外发设置核对目录")?;
    load(dir)
}

#[cfg(test)]
mod tests;
