// SPDX-License-Identifier: AGPL-3.0-only
//! 服务选择与钥匙串。自定义地址的凭据不可带到其他路径。
use crate::{Mode, Policy, Result, exempt, parse};
use serde::{Deserialize, Serialize};
use store::egress::Plan;

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Image {
    #[default]
    Local,
    Baidu,
    Http,
    Vision,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pdf {
    #[default]
    Local,
    Pages,
    Mineru,
    Uniparser,
}

pub(crate) const BAIDU: &str = "https://aip.baidubce.com/rest/2.0/ocr/v1/general_basic";
pub(crate) const MINERU: &str = "https://mineru.net/api/v4/file-urls/batch";
pub(crate) const UNI: &str = "https://uniparser.dp.tech/trigger-file-async";

impl Policy {
    pub(crate) fn endpoint_for(&self, whole: bool) -> Result<&str> {
        if whole {
            return match self.pdf {
                Pdf::Mineru => Ok(MINERU),
                Pdf::Uniparser => Ok(UNI),
                _ => Err("没有选择整份 PDF 解析服务"),
            };
        }
        match self.image {
            Image::Local => Err("未配置图片识别服务"),
            Image::Baidu => Ok(BAIDU),
            Image::Http | Image::Vision => Ok(&self.endpoint),
        }
    }

    pub fn plan(&self) -> Plan {
        let engine = |whole| {
            let url = self.endpoint_for(whole).ok()?;
            if self.global == Mode::Off && !exempt(&parse(url).ok()?, &self.trusted) {
                return None;
            }
            Some(match url {
                MINERU if whole => "mineru-vlm".to_owned(),
                UNI if whole => "uniparser".to_owned(),
                BAIDU if self.image == Image::Baidu => "baidu-basic".to_owned(),
                _ => {
                    let variant = if self.image == Image::Vision {
                        "vision"
                    } else {
                        "http"
                    };
                    format!(
                        "{}-{}",
                        variant,
                        blake3::hash(format!("{url}\0{}", self.model).as_bytes()).to_hex()
                    )
                }
            })
        };
        let image = engine(false);
        let pdf = if self.pdf == Pdf::Pages {
            image.clone()
        } else {
            engine(true)
        };
        Plan {
            image,
            pdf,
            whole: matches!(self.pdf, Pdf::Mineru | Pdf::Uniparser),
        }
    }
}

const VAULT: &str = "无法访问系统钥匙串或凭据管理器";
const SERVICE: &str = "io.github.chandler-lu.rabsou";
pub(super) const MISSING: &str = "请在外发设置中保存所选服务的密钥";

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Credential {
    pub key: String,
    #[serde(default)]
    pub secret: String,
}

fn entry(policy: &Policy, whole: bool) -> Result<keyring::Entry> {
    let address = policy.endpoint_for(whole)?;
    let kind = if whole {
        "pdf"
    } else {
        match policy.image {
            Image::Baidu => "baidu",
            Image::Vision => "vision",
            Image::Http => "http",
            _ => return Err(MISSING),
        }
    };
    keyring::Entry::new(
        SERVICE,
        &format!("{}-{}", kind, blake3::hash(address.as_bytes()).to_hex()),
    )
    .map_err(|_| VAULT)
}

pub fn set_credential(mut policy: Policy, whole: bool, value: Option<Credential>) -> Result<()> {
    policy.normalize()?;
    let entry = entry(&policy, whole)?;
    if let Some(value) = value {
        if value.key.trim().is_empty()
            || (!whole && policy.image == Image::Baidu && value.secret.trim().is_empty())
            || value.key.contains(['\n', '\r'])
            || value.secret.contains(['\n', '\r'])
        {
            return Err(MISSING);
        }
        entry
            .set_password(&serde_json::to_string(&value).map_err(|_| VAULT)?)
            .map_err(|_| VAULT)
    } else {
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            _ => Err(VAULT),
        }
    }
}

pub(super) fn credential(policy: &Policy, whole: bool) -> Result<Credential> {
    match entry(policy, whole)?.get_password() {
        Ok(s) => serde_json::from_str(&s).map_err(|_| VAULT),
        Err(keyring::Error::NoEntry)
            if !whole && matches!(policy.image, Image::Http | Image::Vision) =>
        {
            Ok(Credential::default())
        }
        Err(keyring::Error::NoEntry) => Err(MISSING),
        Err(_) => Err(VAULT),
    }
}

/// 尚未取回的文档任务也只存系统凭据库。传空串表示已完成或明确失败。
pub(super) fn pending(account: &str, value: Option<&str>) -> Result<Option<String>> {
    let entry = keyring::Entry::new(SERVICE, account).map_err(|_| VAULT)?;
    match value {
        None => match entry.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(VAULT),
        },
        Some("") => match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(None),
            _ => Err(VAULT),
        },
        Some(token) => entry.set_password(token).map(|_| None).map_err(|_| VAULT),
    }
}
