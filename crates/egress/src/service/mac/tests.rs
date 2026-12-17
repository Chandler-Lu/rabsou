// SPDX-License-Identifier: AGPL-3.0-only
//! 只使用合成凭据，按实际访问合并条目的次数断言。
use super::*;
use std::cell::{Cell, RefCell};

const ACCOUNTS: [&str; 4] = ["chat", "embedding", "image", "pdf"];

#[derive(Default)]
struct Fixture {
    current: RefCell<Option<Keys>>,
    reads: Cell<usize>,
    writes: Cell<usize>,
    deny: Cell<bool>,
}

impl Store for Fixture {
    fn load(&self) -> Result<Option<Keys>> {
        self.reads.set(self.reads.get() + 1);
        if self.deny.get() {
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
}

fn saved() -> Fixture {
    let store = Fixture::default();
    store.current.replace(Some(
        ACCOUNTS
            .into_iter()
            .map(|id| (id.into(), Zeroizing::new(format!("synthetic-{id}"))))
            .collect(),
    ));
    store
}

#[test]
fn four_accounts_use_one_read_per_export_without_writing_or_reusing_plaintext() {
    let store = saved();
    for n in 1..=3 {
        collect(&store, |read| {
            for id in ACCOUNTS {
                let value = read(id)?.ok_or("缺少合成凭据")?;
                assert!(value == format!("synthetic-{id}"));
            }
            assert!(read("different").unwrap().is_none());
            Ok(())
        })
        .unwrap();
        assert_eq!((store.reads.get(), store.writes.get()), (n, 0));
    }
    println!("接口=4 连续导出=3 合并条目读取=3 写入=0");
}

#[test]
fn missing_bundle_never_falls_back_to_individual_accounts() {
    let store = Fixture::default();
    collect(&store, |read| {
        for account in ACCOUNTS {
            assert!(read(account)?.is_none());
        }
        Ok(())
    })
    .unwrap();
    assert_eq!((store.reads.get(), store.writes.get()), (1, 0));
}

#[test]
fn denied_access_is_never_retried_in_the_same_export() {
    let store = saved();
    store.deny.set(true);
    let result = collect(&store, |read| {
        assert!(read("chat").is_err());
        read("pdf")
    });
    assert!(matches!(result, Err(VAULT)));
    assert_eq!((store.reads.get(), store.writes.get()), (1, 0));
}

#[test]
fn status_reads_only_exact_account_fingerprints() {
    let store = saved();
    let status = index(store.current.borrow().as_ref().unwrap());
    assert!(!status.contains("synthetic"));
    assert!(indexed(Some(&status), "chat").unwrap());
    assert!(!indexed(Some(&status), "chat-other").unwrap());
    assert!(indexed(None, "chat").is_err());
    assert_eq!(store.reads.get(), 0);
}

#[test]
fn import_batches_updates_and_rolls_back_without_exporting_other_accounts() {
    let store = Fixture::default();
    let updates = ACCOUNTS.map(|s| (s.to_owned(), "replacement"));
    change(&store, &updates, || Ok(())).unwrap();
    assert_eq!((store.reads.get(), store.writes.get()), (1, 1));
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
}

#[test]
fn empty_selection_skips_keychain_even_if_access_would_be_denied() {
    let store = saved();
    store.deny.set(true);
    collect(&store, |_| Ok(())).unwrap();
    change(&store, &[], || Ok(())).unwrap();
    assert_eq!((store.reads.get(), store.writes.get()), (0, 0));
}
