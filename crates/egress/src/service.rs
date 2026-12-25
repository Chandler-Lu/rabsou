// SPDX-License-Identifier: AGPL-3.0-only
//! 服务选择与钥匙串。自定义地址的凭据不可带到其他路径。
use crate::{Mode, Policy, Result, api::KeySlot, exempt, parse};
use serde::{Deserialize, Serialize};
use store::egress::Plan;

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Image {
    #[default]
    Local,
    Baidu,
    Tencent,
    Deepseek,
    OcrSpace,
    Http,
    Vision,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pdf {
    #[default]
    Local,
    Pages,
    Deepseek,
    OcrSpace,
    Mineru,
    Uniparser,
}

pub(crate) const BAIDU: &str = "https://aip.baidubce.com/rest/2.0/ocr/v1/general_basic";
pub(crate) const TENCENT: &str = "https://ocr.tencentcloudapi.com/";
pub(crate) const DEEPSEEK: &str = "https://api.deepseek.com/v1/tools/ocr";
pub(crate) const OCR_SPACE: &str = "https://api.ocr.space/parse/image";
pub(crate) const MINERU: &str = "https://mineru.net/api/v4/file-urls/batch";
pub(crate) const UNI: &str = "https://uniparser.dp.tech/trigger-file-async";

fn space_address(address: &str) -> &str {
    let address = address.trim();
    if address.is_empty() || address.eq_ignore_ascii_case(OCR_SPACE) {
        OCR_SPACE
    } else {
        address
    }
}

/// 空地址为免费版。PRO 使用服务商分配的专用主机，保留相同的上传路径。
pub(super) fn normalize_space(address: &mut String) -> Result<()> {
    const INVALID: &str = "请填写 OCR.Space 提供的 HTTPS 识别地址，或留空使用免费版";
    let url = parse(space_address(address)).map_err(|_| INVALID)?;
    if url.scheme() != "https"
        || url.port().is_some()
        || !url
            .host_str()
            .is_some_and(|host| host.ends_with(".ocr.space"))
        || !url.path().eq_ignore_ascii_case("/parse/image")
    {
        return Err(INVALID);
    }
    *address = if url.host_str() == Some("api.ocr.space") {
        String::new()
    } else {
        url.to_string()
    };
    Ok(())
}

/// 计划、凭据和请求使用同一份服务选择结果。
#[derive(Clone, Copy)]
pub(crate) struct Service<'a> {
    pub slot: KeySlot,
    pub image: Image,
    pub endpoint: &'a str,
    pub model: &'a str,
}

impl Policy {
    pub(crate) fn service(&self, slot: KeySlot) -> Option<Service<'_>> {
        let (image, address, model) = match slot {
            KeySlot::Image => (self.image, &self.endpoint, &self.model),
            KeySlot::Embedded => {
                let config = self.embedded.as_ref()?;
                (config.image, &config.endpoint, &config.model)
            }
            KeySlot::Pdf => {
                let endpoint = match self.pdf {
                    Pdf::Deepseek => DEEPSEEK,
                    Pdf::OcrSpace => space_address(&self.pdf_endpoint),
                    Pdf::Mineru => MINERU,
                    Pdf::Uniparser => UNI,
                    _ => return None,
                };
                return Some(Service {
                    slot,
                    image: Image::Local,
                    endpoint,
                    model: "",
                });
            }
            _ => return None,
        };
        let endpoint = match image {
            Image::Local => return None,
            Image::Baidu => BAIDU,
            Image::Tencent => TENCENT,
            Image::Deepseek => DEEPSEEK,
            Image::OcrSpace => space_address(address),
            Image::Http | Image::Vision => address,
        };
        Some(Service {
            slot,
            image,
            endpoint,
            model,
        })
    }

    pub(crate) fn image_slot(&self, embedded: bool) -> KeySlot {
        if embedded && self.embedded.is_some() {
            KeySlot::Embedded
        } else {
            KeySlot::Image
        }
    }

    pub fn plan(&self) -> Plan {
        let engine = |slot, embedded: bool| {
            let service = self.service(slot)?;
            let url = service.endpoint;
            if !embedded && self.global == Mode::Off && !exempt(&parse(url).ok()?, &self.trusted) {
                return None;
            }
            // 专用地址变化后，排队中的旧任务也必须重新核对授权目标。
            let space_engine = |kind: &str| {
                if url == OCR_SPACE {
                    kind.to_owned()
                } else {
                    format!("{kind}-{}", blake3::hash(url.as_bytes()).to_hex())
                }
            };
            if slot == KeySlot::Pdf {
                return Some(match self.pdf {
                    Pdf::Deepseek => "deepseek-ocr-pdf".to_owned(),
                    Pdf::OcrSpace => space_engine("ocrspace-2-pdf"),
                    Pdf::Mineru => "mineru-vlm".to_owned(),
                    Pdf::Uniparser => "uniparser".to_owned(),
                    Pdf::Local | Pdf::Pages => return None,
                });
            }
            Some(match service.image {
                Image::Local => return None,
                Image::Baidu => "baidu-basic".to_owned(),
                Image::Tencent => "tencent-accurate".to_owned(),
                Image::Deepseek => "deepseek-ocr".to_owned(),
                Image::OcrSpace => space_engine("ocrspace-2"),
                Image::Http | Image::Vision => {
                    let variant = if service.image == Image::Vision {
                        "vision"
                    } else {
                        "http"
                    };
                    format!(
                        "{variant}-{}",
                        blake3::hash(format!("{url}\0{}", service.model).as_bytes()).to_hex()
                    )
                }
            })
        };
        let image = engine(KeySlot::Image, false);
        let pdf = if self.pdf == Pdf::Pages {
            image.clone()
        } else {
            engine(KeySlot::Pdf, false)
        };
        Plan {
            // 关闭时仍需在主进程登记零发送量。
            embedded: engine(self.image_slot(true), true),
            image,
            pdf,
            whole: self.service(KeySlot::Pdf).is_some(),
        }
    }
}

const VAULT: &str = "无法访问系统钥匙串或凭据管理器";
const SERVICE: &str = "io.github.chandler-lu.rabsou";
pub(super) const MISSING: &str = "请在模型设置中保存所选服务的密钥";

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Credential {
    pub key: String,
    #[serde(default)]
    pub secret: String,
}

impl Service<'_> {
    pub(crate) fn account(self) -> Result<String> {
        let kind = match self.slot {
            KeySlot::Pdf => "pdf",
            _ => match self.image {
                Image::Baidu => "baidu",
                Image::Tencent => "tencent",
                Image::Deepseek => "deepseek",
                Image::OcrSpace => "ocrspace",
                Image::Vision => "vision",
                Image::Http => "http",
                _ => return Err(MISSING),
            },
        };
        let prefix = if self.slot == KeySlot::Embedded {
            "embedded-"
        } else {
            ""
        };
        let address = parse(self.endpoint.trim())?;
        Ok(format!(
            "{prefix}{kind}-{}",
            blake3::hash(address.as_str().as_bytes()).to_hex()
        ))
    }
}

#[cfg(target_os = "macos")]
pub(crate) mod mac;

#[cfg(target_os = "macos")]
pub(super) fn contains(account: &str) -> Result<bool> {
    mac::contains(account)
}

#[cfg(not(target_os = "macos"))]
pub(super) fn contains(account: &str) -> Result<bool> {
    let entry = keyring::Entry::new(SERVICE, account).map_err(|_| VAULT)?;
    match entry.inner.get_credential() {
        Ok(_) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(_) => Err(VAULT),
    }
}

impl Credential {
    pub(super) fn validate(&self, service: Service<'_>) -> Result<()> {
        if self.key.trim().is_empty()
            || (matches!(service.image, Image::Baidu | Image::Tencent)
                && self.secret.trim().is_empty())
            || (service.image == Image::Tencent
                && !self
                    .key
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')))
            || self.key.contains(['\n', '\r'])
            || self.secret.contains(['\n', '\r'])
        {
            return Err(MISSING);
        }
        Ok(())
    }
}

pub fn set_credential(mut policy: Policy, slot: KeySlot, value: Option<Credential>) -> Result<()> {
    policy.normalize()?;
    let service = policy.service(slot).ok_or(MISSING)?;
    let account = service.account()?;
    let encoded = if let Some(value) = value {
        value.validate(service)?;
        serde_json::to_string(&value).map_err(|_| VAULT)?
    } else {
        String::new()
    };
    vault(&account, Some(&zeroize::Zeroizing::new(encoded)))?;
    Ok(())
}

pub(super) fn credential(service: Service<'_>) -> Result<Credential> {
    match vault(&service.account()?, None)? {
        Some(s) => serde_json::from_str(&zeroize::Zeroizing::new(s)).map_err(|_| VAULT),
        None if matches!(service.image, Image::Http | Image::Vision) => Ok(Credential::default()),
        None => Err(MISSING),
    }
}

pub(super) fn vault(account: &str, value: Option<&str>) -> Result<Option<String>> {
    #[cfg(target_os = "macos")]
    {
        mac::access(account, value)
    }
    #[cfg(not(target_os = "macos"))]
    {
        raw_vault(account, value)
    }
}

/// 只存入系统凭据库。传空串清除，传 None 读取。
pub(super) fn raw_vault(account: &str, value: Option<&str>) -> Result<Option<String>> {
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
