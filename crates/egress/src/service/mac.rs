// SPDX-License-Identifier: AGPL-3.0-only
//! 接口密钥共用一个系统条目。用途与地址仍按原账号隔离，读取结果仅在本次操作中保留。
use super::{SERVICE, VAULT, raw_vault};
use crate::Result;
use core_foundation::data::CFData;
use security_framework::{
    item::{
        ItemAddOptions, ItemAddValue, ItemClass, ItemSearchOptions, ItemUpdateOptions,
        ItemUpdateValue, Location, SearchResult, update_item,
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
    indexed(attrs.get("icmt").map(String::as_str), account)
}

fn indexed(comment: Option<&str>, account: &str) -> Result<bool> {
    let id = fingerprint(account);
    Ok(comment
        .ok_or(CORRUPT)?
        .split_ascii_whitespace()
        .any(|s| s == id))
}

trait Store {
    fn load(&self) -> Result<Option<Keys>>;
    fn replace(&self, keys: &Keys, existed: bool) -> Result<()>;
}

struct System;
impl Store for System {
    fn load(&self) -> Result<Option<Keys>> {
        // 用与状态查询相同的服务、账号和用户钥匙串，只发起一次密码数据查询。
        let mut items = match query()?.load_data(true).search() {
            Ok(items) => items,
            Err(e) if e.code() == errSecItemNotFound => return Ok(None),
            Err(_) => return Err(VAULT),
        };
        let Some(SearchResult::Data(bytes)) = items.pop() else {
            return Err(CORRUPT);
        };
        serde_json::from_slice(&Zeroizing::new(bytes))
            .map(Some)
            .map_err(|_| CORRUPT)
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
}

type Read<'a> = dyn FnMut(&str) -> Result<Option<String>> + 'a;

// 导出只读。未设置的接口直接跳过，整份备份最多读取一次合并条目。
fn collect<T>(store: &impl Store, build: impl FnOnce(&mut Read<'_>) -> Result<T>) -> Result<T> {
    let loaded = std::cell::LazyCell::new(|| store.load());
    build(&mut |account| {
        let keys = loaded.as_ref().map_err(|e| *e)?;
        Ok(keys
            .as_ref()
            .and_then(|keys| keys.get(account))
            .map(|s| s.to_string()))
    })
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
    Ok(None)
}

#[cfg(test)]
mod tests;
