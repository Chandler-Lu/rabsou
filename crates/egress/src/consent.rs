// SPDX-License-Identifier: AGPL-3.0-only
use crate::Purpose;
use serde::Serialize;
use std::{
    collections::BTreeMap,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

#[derive(Clone, Serialize)]
pub struct Preview {
    pub name: String,
    pub pages: Vec<u32>,
    pub text: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub batch_files: usize,
    pub request_id: u64,
    pub endpoint: String,
    pub purpose: Purpose,
    pub files: Vec<Preview>,
    pub closed: bool,
    pub probe: bool,
    pub verify: bool,
}

type Notify = Box<dyn Fn(Notice) -> bool + Send + Sync>;

#[derive(Default)]
pub struct Confirmations {
    next: AtomicU64,
    pending: Mutex<BTreeMap<u64, mpsc::Sender<bool>>>,
    notify: Mutex<Option<Notify>>,
}

impl Confirmations {
    pub fn subscribe(&self, notify: impl Fn(Notice) -> bool + Send + Sync + 'static) {
        let mut listener = self.notify.lock().unwrap();
        self.pending.lock().unwrap().clear();
        *listener = Some(Box::new(notify));
    }

    pub fn answer(&self, request_id: u64, allow: bool) -> bool {
        self.pending
            .lock()
            .unwrap()
            .remove(&request_id)
            .is_some_and(|tx| tx.send(allow).is_ok())
    }

    // 没有窗口、重新载入、取消和超时均不会放行。等待时不占用数据库或窗口锁。
    pub(crate) fn ask(&self, mut notice: Notice) -> bool {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        notice.request_id = id;
        let (tx, rx) = mpsc::channel();
        let sent = {
            let notify = self.notify.lock().unwrap();
            self.pending.lock().unwrap().insert(id, tx);
            notify.as_ref().is_some_and(|send| send(notice.clone()))
        };
        let allowed = sent && rx.recv_timeout(Duration::from_secs(300)) == Ok(true);
        self.pending.lock().unwrap().remove(&id);
        notice.closed = true;
        notice.files.clear();
        if sent && let Some(send) = self.notify.lock().unwrap().as_ref() {
            send(notice);
        }
        allowed
    }
}
