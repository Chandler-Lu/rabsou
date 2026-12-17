// SPDX-License-Identifier: AGPL-3.0-only
//! 仅使用合成凭据和内存存储，计数的是密码读取操作，不推断系统弹窗次数。
use super::*;
use std::cell::{Cell, RefCell};

#[derive(Default)]
struct Fixture {
    current: RefCell<Option<Keys>>,
    old: RefCell<Keys>,
    reads: Cell<usize>,
    legacy_reads: Cell<usize>,
    writes: Cell<usize>,
    deny_bundle: Cell<bool>,
    deny_old: Cell<bool>,
}

impl Store for Fixture {
    fn load(&self) -> Result<Option<Keys>> {
        self.reads.set(self.reads.get() + 1);
        if self.deny_bundle.get() {
            return Err(VAULT);
        }
        Ok(self.current.borrow().clone())
    }
    fn replace(&self, keys: &Keys, existed: bool) -> Result<()> {
        assert_eq!(existed, self.current.borrow().is_some());
        self.writes.set(self.writes.get() + 1);
        self.current
            .replace((!keys.is_empty()).then(|| keys.clone()));
        Ok(())
    }
    fn legacy(&self, account: &str) -> Result<Option<String>> {
        let old = self.old.borrow();
        let Some(v) = old.get(account) else {
            return Ok(None);
        };
        self.legacy_reads.set(self.legacy_reads.get() + 1);
        if self.deny_old.get() && account == "pdf" {
            return Err(VAULT);
        }
        Ok(Some(v.to_string()))
    }
    fn remove_legacy(&self, account: &str) -> Result<()> {
        self.old.borrow_mut().remove(account);
        Ok(())
    }
}

const ACCOUNTS: [&str; 4] = ["chat", "embedding", "image", "pdf"];

fn legacy() -> Fixture {
    let store = Fixture::default();
    for id in ACCOUNTS {
        store
            .old
            .borrow_mut()
            .insert(id.to_owned(), Zeroizing::new(format!("synthetic-{id}")));
    }
    store
}

fn export_all(store: &Fixture) -> Result<()> {
    collect(store, |read| {
        for id in ACCOUNTS {
            let value = read(id)?.ok_or("缺少合成凭据")?;
            assert!(value == format!("synthetic-{id}"));
        }
        Ok(())
    })
}

#[test]
fn migration_then_each_export_reads_one_item_without_rewriting() {
    let store = legacy();
    export_all(&store).unwrap();
    assert_eq!((store.legacy_reads.get(), store.writes.get()), (4, 1));
    store.reads.set(0);
    store.legacy_reads.set(0);
    for n in 1..=3 {
        export_all(&store).unwrap();
        assert_eq!(
            (
                store.reads.get(),
                store.legacy_reads.get(),
                store.writes.get()
            ),
            (n, 0, 1)
        );
    }
    let saved = store.current.borrow();
    let status = index(saved.as_ref().unwrap());
    assert!(!status.contains("synthetic"));
    assert!(
        status
            .split_ascii_whitespace()
            .any(|v| v == fingerprint("chat"))
    );
    assert!(!status.contains(&fingerprint("different")));
    println!("接口=4 连续导出=3 合并条目读取=3 旧密码读取=0 额外写入=0");
}

#[test]
fn failed_migration_does_not_commit_partial_credentials_or_retry_denied_access() {
    let store = legacy();
    store.deny_old.set(true);
    assert!(export_all(&store).is_err());
    assert_eq!(store.writes.get(), 0);
    assert!(store.current.borrow().is_none());
    assert_eq!(store.old.borrow().len(), 4);
    store.deny_old.set(false);
    export_all(&store).unwrap();
    store.deny_bundle.set(true);
    store.legacy_reads.set(0);
    assert!(export_all(&store).is_err());
    assert_eq!(store.legacy_reads.get(), 0);
    assert_eq!(store.writes.get(), 1);
}

#[test]
fn import_batches_updates_and_rolls_back_without_exporting_other_accounts() {
    let store = legacy();
    let updates = ACCOUNTS.map(|s| (s.to_owned(), "replacement"));
    change(&store, &updates, || Ok(())).unwrap();
    assert_eq!(
        (
            store.reads.get(),
            store.legacy_reads.get(),
            store.writes.get()
        ),
        (1, 0, 1)
    );
    let update = [("chat".to_owned(), "new")];
    assert!(change(&store, &update, || Err("模拟配置提交失败")).is_err());
    collect(&store, |read| {
        assert!(read("chat")?.as_deref() == Some("replacement"));
        assert!(read("not-configured")?.is_none());
        Ok(())
    })
    .unwrap();
    change(&store, &[("chat".into(), "")], || Ok(())).unwrap();
    collect(&store, |read| {
        assert!(read("chat")?.is_none());
        assert!(read("embedding")?.as_deref() == Some("replacement"));
        Ok(())
    })
    .unwrap();
    assert_eq!(store.legacy_reads.get(), 0);
}

#[test]
fn empty_selection_skips_keychain_even_if_access_would_be_denied() {
    let store = legacy();
    store.deny_bundle.set(true);
    collect(&store, |_| Ok(())).unwrap();
    change(&store, &[], || Ok(())).unwrap();
    assert_eq!(
        (
            store.reads.get(),
            store.legacy_reads.get(),
            store.writes.get()
        ),
        (0, 0, 0)
    );
}
