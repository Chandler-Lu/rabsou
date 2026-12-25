// SPDX-License-Identifier: AGPL-3.0-only
//! 设置备份只携带所选服务的凭据。账号名始终由本机根据用途和规范化地址推导。
use crate::{
    Credential, Policy, Result,
    api::{KeySlot, key_account},
    db, load, service,
};
use serde::{Deserialize, Serialize};
use std::path::Path;
use zeroize::Zeroizing;

const INVALID: &str = "备份中的服务和密钥不匹配";
const SLOTS: [KeySlot; 5] = [
    KeySlot::Chat,
    KeySlot::Embedding,
    KeySlot::Image,
    KeySlot::Pdf,
    KeySlot::Embedded,
];
type Secret = Zeroizing<String>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Services {
    policy: Policy,
    keys: Vec<Option<Secret>>,
}

impl Services {
    pub fn capture(dir: &Path, include_keys: bool) -> Result<Self> {
        let policy = load(dir)?.policy;
        if !include_keys {
            return Ok(Self {
                policy,
                keys: vec![None; SLOTS.len()],
            });
        }
        #[cfg(target_os = "macos")]
        {
            service::mac::export(|read| Self::collect(policy, read))
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self::collect(policy, |account| service::vault(account, None))
        }
    }

    fn collect(
        mut policy: Policy,
        mut read: impl FnMut(&str) -> Result<Option<String>>,
    ) -> Result<Self> {
        policy.normalize()?;
        let mut keys = vec![None; SLOTS.len()];
        for (slot, key) in SLOTS.into_iter().zip(&mut keys) {
            if let Some(account) = key_account(slot, &policy)? {
                *key = read(&account)?.map(Secret::new);
            }
        }
        let mut saved = Self { policy, keys };
        saved.validate()?;
        Ok(saved)
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    pub fn count(&self) -> usize {
        self.keys.iter().flatten().count()
    }

    pub fn validate(&mut self) -> Result<()> {
        // 旧备份只有前四项，内嵌图片沿用独立图片的凭据。
        if self.keys.len() != SLOTS.len()
            && !(self.keys.len() == 4 && self.policy.embedded.is_none())
        {
            return Err(INVALID);
        }
        self.policy.normalize()?;
        for (slot, key) in SLOTS.into_iter().zip(&self.keys) {
            let Some(value) = key else { continue };
            key_account(slot, &self.policy)?.ok_or(INVALID)?;
            match slot {
                KeySlot::Image | KeySlot::Embedded | KeySlot::Pdf => {
                    let credential: Credential =
                        serde_json::from_str(value).map_err(|_| INVALID)?;
                    credential.validate(self.policy.service(slot).ok_or(INVALID)?)?;
                }
                _ if value.trim().is_empty() || value.chars().any(char::is_control) => {
                    return Err(INVALID);
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn restore(
        &mut self,
        dir: &Path,
        projects: Option<store::projects::Restore>,
    ) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            self.validate()?;
            let config = serde_json::to_string(&self.policy).map_err(|_| INVALID)?;
            let updates = self.updates()?;
            service::mac::restore(&updates, || {
                db::save_with_projects(dir, &config, &[], projects)
                    .map_err(|_| "无法保存导入的服务配置")
            })
        }
        #[cfg(not(target_os = "macos"))]
        self.restore_with(dir, projects, service::vault)
    }

    fn updates(&self) -> Result<Vec<(String, &str)>> {
        let mut updates = Vec::new();
        for (slot, key) in SLOTS.into_iter().zip(&self.keys) {
            if let Some(value) = key {
                updates.push((
                    key_account(slot, &self.policy)?.ok_or(INVALID)?,
                    value.as_str(),
                ));
            }
        }
        Ok(updates)
    }

    #[cfg(any(test, not(target_os = "macos")))]
    fn restore_with(
        &mut self,
        dir: &Path,
        projects: Option<store::projects::Restore>,
        mut vault: impl FnMut(&str, Option<&str>) -> Result<Option<String>>,
    ) -> Result<()> {
        self.validate()?;
        let config = serde_json::to_string(&self.policy).map_err(|_| INVALID)?;
        // 先完整读取需要覆盖的旧值。缺省项不会删除本机凭据。
        let mut changes = Vec::new();
        for (account, value) in self.updates()? {
            let previous = vault(&account, None)?.map(Secret::new);
            if previous.as_ref().map(|s| s.as_str()) != Some(value) {
                changes.push((account, previous, value));
            }
        }
        let mut written = 0;
        let result = (|| {
            for (account, _, value) in &changes {
                vault(account, Some(value))?;
                written += 1;
            }
            // 只更新全局配置，目录规则和向量授权属于本机。
            db::save_with_projects(dir, &config, &[], projects)
                .map_err(|_| "无法保存导入的服务配置")
        })();
        if result.is_err() {
            let mut failed = false;
            for (account, old, _) in changes[..written].iter().rev() {
                failed |= vault(account, Some(old.as_ref().map_or("", |v| v.as_str()))).is_err();
            }
            if failed {
                return Err("导入失败，部分密钥未能还原，请检查系统凭据");
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Image, Pdf, api::Spec};
    use std::collections::BTreeMap;

    fn fixture() -> Services {
        let policy = Policy {
            chat: Spec {
                model: "a".into(),
                endpoint: "https://sample.test/v1/responses".into(),
            },
            embedding: Spec {
                model: "b".into(),
                endpoint: "https://sample.test/v1".into(),
            },
            image: Image::Baidu,
            pdf: Pdf::Mineru,
            ..Default::default()
        };
        Services::collect(policy, |account| {
            Ok(Some(if account.starts_with("api-") {
                "synthetic".into()
            } else {
                r#"{"key":"synthetic","secret":"fixture"}"#.into()
            }))
        })
        .unwrap()
    }

    #[test]
    fn settings_only_backup_retains_configured_services_without_credentials() {
        let temp = tempfile::tempdir().unwrap();
        drop(store::Writer::create(temp.path()).unwrap());
        let config = serde_json::to_string(fixture().policy()).unwrap();
        db::save(temp.path(), &config, &[]).unwrap();
        let saved = Services::capture(temp.path(), false).unwrap();
        assert_eq!(saved.count(), 0);
        assert!(saved.policy().image == Image::Baidu && saved.policy().pdf == Pdf::Mineru);
        assert!(saved.policy().chat.endpoint.ends_with("/responses"));
        assert!(saved.policy().embedding.endpoint.ends_with("/embeddings"));
        assert!(saved.updates().unwrap().is_empty());
    }

    #[test]
    fn four_destinations_are_recomputed_and_missing_keys_are_preserved() {
        let temp = tempfile::tempdir().unwrap();
        drop(store::Writer::create(temp.path()).unwrap());
        let bytes = serde_json::to_vec(&fixture()).unwrap();
        let mut data: Services = serde_json::from_slice(&bytes).unwrap();
        let mut saved = BTreeMap::new();
        let mut apply = |account: &str, value: Option<&str>| {
            if let Some(value) = value {
                saved.insert(account.to_owned(), value.to_owned());
            }
            Ok(None)
        };
        data.restore_with(temp.path(), None, &mut apply).unwrap();
        assert_eq!(saved.len(), 4);
        assert!(
            load(temp.path())
                .unwrap()
                .policy
                .chat
                .endpoint
                .ends_with("/responses")
        );
        assert!(
            !db::load(temp.path())
                .unwrap()
                .config
                .unwrap()
                .contains("synthetic")
        );
        data.keys[0] = None;
        let mut writes = 0;
        data.restore_with(temp.path(), None, |_, value| {
            writes += usize::from(value.is_some());
            Ok(None)
        })
        .unwrap();
        assert_eq!(writes, 3);
        data.policy.pdf = Pdf::Local;
        assert!(
            data.restore_with(temp.path(), None, |_, _| panic!("无效备份不可访问系统凭据"))
                .is_err()
        );
    }

    #[test]
    fn embedded_keys_are_independent_at_the_same_address_and_old_backups_follow_image() {
        let mut legacy = serde_json::to_value(fixture()).unwrap();
        legacy["policy"].as_object_mut().unwrap().remove("embedded");
        legacy["keys"].as_array_mut().unwrap().truncate(4);
        let mut old: Services = serde_json::from_value(legacy).unwrap();
        old.validate().unwrap();
        let plan = old.policy().plan();
        assert!(plan.image.is_some());
        assert_eq!(plan.image, plan.embedded);
        assert_eq!(old.updates().unwrap().len(), 4);

        let mut policy = old.policy;
        policy.embedded = Some(crate::ImageSettings {
            image: Image::Baidu,
            ..Default::default()
        });
        let saved = Services::collect(policy, |account| {
            let key = if account.starts_with("embedded-") {
                "office"
            } else if account.starts_with("baidu-") {
                "file"
            } else {
                return Ok(None);
            };
            Ok(Some(
                serde_json::json!({"key":key,"secret":"fixture"}).to_string(),
            ))
        })
        .unwrap();
        let mut restored: Services =
            serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        restored.validate().unwrap();
        let updates = restored.updates().unwrap();
        assert_eq!(updates.len(), 2);
        assert_ne!(updates[0].0, updates[1].0);
        assert!(updates[0].1.contains("file") && updates[1].1.contains("office"));
        restored.policy.embedded = None;
        assert!(restored.validate().is_err());
    }

    #[test]
    fn cloud_ocr_keys_stay_with_their_provider_and_input_type() {
        let policy = Policy {
            image: Image::Deepseek,
            embedded: Some(crate::ImageSettings {
                image: Image::Tencent,
                ..Default::default()
            }),
            pdf: Pdf::Deepseek,
            ..Default::default()
        };
        let saved = Services::collect(policy, |account| {
            let key = if account.starts_with("embedded-tencent-") {
                r#"{"key":"fixture","secret":"example"}"#
            } else if account.starts_with("deepseek-") {
                r#"{"key":"image"}"#
            } else if account.starts_with("pdf-") {
                r#"{"key":"pdf"}"#
            } else {
                return Err(INVALID);
            };
            Ok(Some(key.to_owned()))
        })
        .unwrap();
        let mut restored: Services =
            serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        restored.validate().unwrap();
        assert_eq!(restored.count(), 3);
        let updates = restored.updates().unwrap();
        assert_ne!(updates[0].0, updates[1].0);
        assert!(
            updates[0].1.contains("image")
                && updates[1].1.contains("pdf")
                && updates[2].1.contains("example")
        );
        assert!(
            !serde_json::to_string(restored.policy())
                .unwrap()
                .contains("example")
        );
        restored.keys[4] = Some(Secret::new(r#"{"key":"fixture"}"#.to_owned()));
        assert!(restored.validate().is_err());
        restored.policy.embedded.as_mut().unwrap().image = Image::Deepseek;
        restored.validate().unwrap();
        assert!(
            restored.updates().unwrap()[2]
                .0
                .starts_with("embedded-deepseek-")
        );
    }

    #[test]
    fn ocr_space_backup_restores_separate_hosts_and_checks_before_writing() {
        let pro = "https://test-pro.ocr.space/parse/image";
        let pdf = "https://test-pdf.ocr.space/parse/image";
        let policy = Policy {
            image: Image::OcrSpace,
            embedded: Some(crate::ImageSettings {
                image: Image::OcrSpace,
                endpoint: pro.into(),
                ..Default::default()
            }),
            pdf: Pdf::OcrSpace,
            pdf_endpoint: pdf.into(),
            ..Default::default()
        };
        let mut saved = Services::collect(policy, |account| {
            let name = account.split('-').next().unwrap();
            Ok(Some(
                serde_json::json!({"key":format!("fixture-{name}")}).to_string(),
            ))
        })
        .unwrap();
        let temp = tempfile::tempdir().unwrap();
        store::create(temp.path(), []).unwrap();
        let mut restored = BTreeMap::new();
        saved
            .restore_with(temp.path(), None, |account, value| {
                if let Some(value) = value {
                    restored.insert(account.to_owned(), value.to_owned());
                }
                Ok(None)
            })
            .unwrap();
        assert_eq!(restored.len(), 3);
        let config = load(temp.path()).unwrap().policy;
        for (slot, endpoint, marker) in [
            (KeySlot::Image, service::OCR_SPACE, "fixture-ocrspace"),
            (KeySlot::Embedded, pro, "fixture-embedded"),
            (KeySlot::Pdf, pdf, "fixture-pdf"),
        ] {
            let dest = config.service(slot).unwrap();
            assert_eq!(dest.endpoint, endpoint);
            assert!(restored[&dest.account().unwrap()].contains(marker));
        }
        assert!(!serde_json::to_string(&config).unwrap().contains("fixture-"));
        saved.policy.pdf_endpoint = "https://elsewhere.test/parse/image".into();
        assert!(
            saved
                .restore_with(temp.path(), None, |_, _| panic!("地址无效时不得访问凭据库"))
                .is_err()
        );
    }

    #[test]
    fn denied_write_rolls_back_previous_values_and_leaves_policy_untouched() {
        let temp = tempfile::tempdir().unwrap();
        drop(store::Writer::create(temp.path()).unwrap());
        let mut saved = BTreeMap::new();
        let mut count = 0;
        let result = fixture().restore_with(temp.path(), None, |account, value| {
            if let Some(value) = value {
                count += 1;
                if count == 3 {
                    return Err("模拟拒绝");
                }
                if value.is_empty() {
                    saved.remove(account);
                } else {
                    saved.insert(account.to_owned(), value.to_owned());
                }
                return Ok(None);
            }
            Ok(account.contains("chat").then(|| "previous".to_string()))
        });
        assert!(result.is_err());
        assert_eq!(count, 5);
        assert_eq!(saved.len(), 1);
        assert!(saved.values().all(|v| v == "previous"));
        assert!(db::load(temp.path()).unwrap().config.is_none());
    }
}
