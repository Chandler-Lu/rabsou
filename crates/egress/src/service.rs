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

pub(super) fn credential_account(policy: &Policy, whole: bool) -> Result<String> {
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
    Ok(format!(
        "{}-{}",
        kind,
        blake3::hash(address.as_bytes()).to_hex()
    ))
}

#[cfg(target_os = "macos")]
pub(crate) mod mac;

#[cfg(target_os = "macos")]
pub(super) fn contains(account: &str) -> Result<bool> {
    Ok(mac::contains(account)? || legacy_contains(account)?)
}

// macOS 的 get_credential 和 get_password 都会读取密码。原生存储的 search 只请求条目属性。
#[cfg(target_os = "macos")]
fn legacy_contains(account: &str) -> Result<bool> {
    if keyring::Entry::store_status().is_err() {
        return Err(VAULT);
    }
    let store = keyring_core::get_default_store().ok_or(VAULT)?;
    contains_in(store.as_ref(), account)
}

#[cfg(target_os = "macos")]
fn contains_in(store: &keyring_core::CredentialStore, account: &str) -> Result<bool> {
    let query = std::collections::HashMap::from([("service", SERVICE), ("user", account)]);
    let entries = store.search(&query).map_err(|_| VAULT)?;
    Ok(entries.iter().any(|e| {
        e.get_specifiers()
            .is_some_and(|(service, user)| service == SERVICE && user == account)
    }))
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
    pub(super) fn validate(&self, policy: &Policy, whole: bool) -> Result<()> {
        if self.key.trim().is_empty()
            || (!whole && policy.image == Image::Baidu && self.secret.trim().is_empty())
            || self.key.contains(['\n', '\r'])
            || self.secret.contains(['\n', '\r'])
        {
            return Err(MISSING);
        }
        Ok(())
    }
}

pub fn set_credential(mut policy: Policy, whole: bool, value: Option<Credential>) -> Result<()> {
    policy.normalize()?;
    let account = credential_account(&policy, whole)?;
    let encoded = if let Some(value) = value {
        value.validate(&policy, whole)?;
        serde_json::to_string(&value).map_err(|_| VAULT)?
    } else {
        String::new()
    };
    vault(&account, Some(&zeroize::Zeroizing::new(encoded)))?;
    Ok(())
}

pub(super) fn credential(policy: &Policy, whole: bool) -> Result<Credential> {
    match vault(&credential_account(policy, whole)?, None)? {
        Some(s) => serde_json::from_str(&zeroize::Zeroizing::new(s)).map_err(|_| VAULT),
        None if !whole && matches!(policy.image, Image::Http | Image::Vision) => {
            Ok(Credential::default())
        }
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

#[cfg(all(test, target_os = "macos"))]
#[test]
fn mac_status_matches_only_the_requested_entry_without_reading_secrets() {
    use keyring_core::{Entry, Error, mock};
    let store: std::sync::Arc<keyring_core::CredentialStore> = mock::Store::new().unwrap();
    let account = "synthetic-chat";
    // 模拟存储会按子串匹配，额外验证不接受相似的服务或账号。
    Entry::new_in_store(&store, SERVICE, "synthetic-chat-other").unwrap();
    Entry::new_in_store(&store, &format!("{SERVICE}.other"), account).unwrap();
    assert!(!contains_in(store.as_ref(), account).unwrap());
    let entry = Entry::new_in_store(&store, SERVICE, account).unwrap();
    let cred = entry.as_any().downcast_ref::<mock::Cred>().unwrap();
    cred.set_error(Error::NoEntry);
    for _ in 0..3 {
        assert!(contains_in(store.as_ref(), account).unwrap());
    }
    // 读取密码才会消耗预置的错误。状态检查后它仍然存在。
    assert!(cred.inner.lock().unwrap().borrow().error.is_some());
}
