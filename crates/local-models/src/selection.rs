// SPDX-License-Identifier: AGPL-3.0-only
//! 读取选择与加载权重分离。已选模型暂时不可用时保留选择，禁止回落到外部服务。
use super::{Config, Embedder, Kind, builtin, custom::CHANGED, embedding, lock, preset};
use ocr::models::Result;
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(serde::Serialize)]
pub struct Selection {
    pub key: String,
    pub name: String,
    pub ready: bool,
}

pub fn selected_embedding(data: &Path) -> Result<Option<Selection>> {
    if !data
        .join(super::CONFIG)
        .try_exists()
        .map_err(|_| super::INVALID)?
    {
        return Ok(None);
    }
    let _lock = lock(data)?;
    let mut cfg = Config::load(data)?;
    let Some(id) = cfg.embedding.as_deref() else {
        return Ok(None);
    };
    if let Ok(options) = preset(id) {
        let model = builtin(data, id)?;
        return Ok(Some(Selection {
            key: format!("local:{id}:int8:{}", options.max_tokens),
            name: id.into(),
            ready: model.assets.iter().all(|a| {
                model
                    .dir
                    .join(a.name)
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.len() == a.size)
            }),
        }));
    }
    let i = cfg.record(Kind::Embedding, id)?;
    let ready = cfg.refresh(data, i).is_ok();
    let r = &cfg.custom[i];
    Ok(Some(Selection {
        key: format!(
            "local:{}:{}",
            r.id(),
            r.options.as_ref().ok_or(CHANGED)?.max_tokens
        ),
        name: r.name.clone(),
        ready,
    }))
}

struct Loaded {
    key: String,
    model: Embedder,
    used: Instant,
}

#[derive(Default)]
pub struct EmbeddingCache(Arc<Mutex<Option<Loaded>>>);

impl EmbeddingCache {
    pub fn clear(&self) {
        self.0.lock().unwrap().take();
    }

    pub fn with<T>(
        &self,
        data: &Path,
        key: &str,
        run: impl FnOnce(&mut Embedder) -> Result<T>,
    ) -> Result<T> {
        let mut cached = self.0.lock().unwrap();
        if !selected_embedding(data)?.is_some_and(|s| s.ready && s.key == key) {
            *cached = None;
            return Err(CHANGED);
        }
        if cached.as_ref().is_none_or(|m| m.key != key) {
            let (active, model) = embedding(data)?.ok_or(CHANGED)?;
            if active != key {
                return Err(CHANGED);
            }
            if cached.is_none() {
                let weak = Arc::downgrade(&self.0);
                std::thread::spawn(move || {
                    let idle = Duration::from_secs(600);
                    let mut wait = idle;
                    loop {
                        std::thread::sleep(wait);
                        let Some(cache) = weak.upgrade() else { return };
                        let mut guard = cache.lock().unwrap();
                        let Some(m) = guard.as_ref() else { return };
                        wait = idle.saturating_sub(m.used.elapsed());
                        if wait.is_zero() {
                            guard.take();
                            return;
                        }
                    }
                });
            }
            *cached = Some(Loaded {
                key: active,
                model,
                used: Instant::now(),
            });
        }
        let loaded = cached.as_mut().unwrap();
        let result = run(&mut loaded.model);
        loaded.used = Instant::now();
        result
    }
}
