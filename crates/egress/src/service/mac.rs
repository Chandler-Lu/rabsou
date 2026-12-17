// SPDX-License-Identifier: AGPL-3.0-only
//! 接口密钥共用一个系统条目。用途与地址仍按原账号隔离，读取结果仅在本次操作中保留。
use super::{SERVICE, VAULT, legacy_contains, raw_vault};
use crate::Result;
use core_foundation::data::CFData;
use security_framework::{
    item::{
        ItemAddOptions, ItemAddValue, ItemClass, ItemSearchOptions, ItemUpdateOptions,
        ItemUpdateValue, Location, update_item,
    },
    os::macos::keychain::{SecKeychain, SecPreferencesDomain},
};
use security_framework_sys::base::errSecItemNotFound;
use std::{collections::BTreeMap, sync::Mutex};
use zeroize::Zeroizing;

const ACCOUNT: &str = "service-credentials-v1";
const CORRUPT: &str = "无法解析兔搜的钥匙串条目，已保留原内容";
static LOCK: Mutex<()> = Mutex::new(());
type Keys = BTreeMap<String, Zeroizing<String>>;

fn keychain() -> Result<SecKeychain> {
    SecKeychain::default_for_domain(SecPreferencesDomain::User).map_err(|_| VAULT)
}

fn query() -> Result<ItemSearchOptions> {
    let mut query = ItemSearchOptions::new();
    query
        .keychains(&[keychain()?])
        .class(ItemClass::generic_password())
        .service(SERVICE)
        .account(ACCOUNT);
    Ok(query)
}

// 备注只保存由用途和地址派生的账号摘要，设置页不请求密码数据。
fn fingerprint(account: &str) -> String {
    blake3::hash(account.as_bytes()).to_hex().to_string()
}

fn index(keys: &Keys) -> String {
    keys.keys()
        .map(|s| fingerprint(s))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn contains(account: &str) -> Result<bool> {
    let items = match query()?.load_attributes(true).search() {
        Ok(items) => items,
        Err(e) if e.code() == errSecItemNotFound => return Ok(false),
        Err(_) => return Err(VAULT),
    };
    let attrs = items
        .first()
        .and_then(|item| item.simplify_dict())
        .ok_or(VAULT)?;
    let id = fingerprint(account);
    Ok(attrs
        .get("icmt")
        .ok_or(CORRUPT)?
        .split_ascii_whitespace()
        .any(|s| s == id))
}

trait Store {
    fn load(&self) -> Result<Option<Keys>>;
    fn replace(&self, keys: &Keys, existed: bool) -> Result<()>;
    fn legacy(&self, account: &str) -> Result<Option<String>>;
    fn remove_legacy(&self, account: &str) -> Result<()>;
}

struct System;
impl Store for System {
    fn load(&self) -> Result<Option<Keys>> {
        raw_vault(ACCOUNT, None)?
            .map(|raw| serde_json::from_str(&Zeroizing::new(raw)).map_err(|_| CORRUPT))
            .transpose()
    }

    fn replace(&self, keys: &Keys, existed: bool) -> Result<()> {
        if keys.is_empty() {
            if existed {
                raw_vault(ACCOUNT, Some(""))?;
            }
            return Ok(());
        }
        // keyring 的普通 set_password 会再次读取旧密码，且不能同时更新备注。
        // 通过同一个系统后端一次提交内容和状态摘要，保留已有条目的访问控制。
        let bytes = Zeroizing::new(serde_json::to_vec(keys).map_err(|_| VAULT)?);
        let data = CFData::from_buffer(&bytes);
        if existed {
            let mut update = ItemUpdateOptions::new();
            update
                .set_comment(index(keys))
                .set_value(ItemUpdateValue::Data(data));
            update_item(&query()?, &update).map_err(|_| VAULT)
        } else {
            ItemAddOptions::new(ItemAddValue::Data {
                class: ItemClass::generic_password(),
                data,
            })
            .set_service(SERVICE)
            .set_account_name(ACCOUNT)
            .set_location(Location::FileKeychain(keychain()?))
            .set_comment(index(keys))
            .add()
            .map_err(|_| VAULT)
        }
    }

    fn legacy(&self, account: &str) -> Result<Option<String>> {
        if legacy_contains(account)? {
            raw_vault(account, None)
        } else {
            Ok(None)
        }
    }

    fn remove_legacy(&self, account: &str) -> Result<()> {
        if legacy_contains(account)? {
            raw_vault(account, Some(""))?;
        }
        Ok(())
    }
}

type Read<'a> = dyn FnMut(&str) -> Result<Option<String>> + 'a;

// 延迟到第一个有效接口再访问钥匙串。所有旧条目读取且校验成功后才保存合并结果。
fn collect<T>(store: &impl Store, build: impl FnOnce(&mut Read<'_>) -> Result<T>) -> Result<T> {
    let mut loaded = None;
    let mut existed = false;
    let mut migrated = false;
    let result = build(&mut |account| {
        if loaded.is_none() {
            let saved = store.load()?;
            existed = saved.is_some();
            loaded = Some(saved.unwrap_or_default());
        }
        let keys = loaded.as_mut().unwrap();
        if let Some(value) = keys.get(account) {
            return Ok(Some(value.to_string()));
        }
        let value = store.legacy(account)?;
        if let Some(secret) = &value {
            keys.insert(account.to_owned(), Zeroizing::new(secret.clone()));
            migrated = true;
        }
        Ok(value)
    })?;
    if migrated && let Some(keys) = loaded {
        store.replace(&keys, existed)?;
    }
    Ok(result)
}

pub(crate) fn export<T>(build: impl FnOnce(&mut Read<'_>) -> Result<T>) -> Result<T> {
    let _guard = LOCK.lock().map_err(|_| VAULT)?;
    collect(&System, build)
}

// 导入时一次更新当前接口，保留其他地址的凭据。后续事务失败时整体撤回。
fn change(
    store: &impl Store,
    updates: &[(String, &str)],
    commit: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if updates.is_empty() {
        return commit();
    }
    let old = store.load()?;
    let existed = old.is_some();
    let old = old.unwrap_or_default();
    let mut keys = old.clone();
    for (account, value) in updates {
        if value.is_empty() {
            // 用户主动清除时也处理旧版条目，避免删除后回退到历史密钥。
            store.remove_legacy(account)?;
            keys.remove(account);
        } else {
            keys.insert(account.clone(), Zeroizing::new((*value).to_owned()));
        }
    }
    if keys == old {
        return commit();
    }
    store.replace(&keys, existed)?;
    if let Err(error) = commit() {
        store
            .replace(&old, !keys.is_empty())
            .map_err(|_| "导入失败，密钥未能还原，请检查系统凭据")?;
        return Err(error);
    }
    Ok(())
}

pub(crate) fn restore(
    updates: &[(String, &str)],
    commit: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let _guard = LOCK.lock().map_err(|_| VAULT)?;
    change(&System, updates, commit)
}

pub(super) fn access(account: &str, value: Option<&str>) -> Result<Option<String>> {
    let _guard = LOCK.lock().map_err(|_| VAULT)?;
    if let Some(value) = value {
        change(&System, &[(account.to_owned(), value)], || Ok(()))?;
        return Ok(None);
    }
    if contains(account)? {
        return System
            .load()?
            .and_then(|mut keys| keys.remove(account))
            .map(|s| Some(s.to_string()))
            .ok_or(CORRUPT);
    }
    System.legacy(account)
}

#[cfg(test)]
mod tests;
