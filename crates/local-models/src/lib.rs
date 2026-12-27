// SPDX-License-Identifier: AGPL-3.0-only
//! 主进程和索引进程共用模型清单。模型文件只供本机读取，下载由主进程的外发模块提供。
mod builtin;
mod custom;
mod embedding;
mod selection;
pub use builtin::{BGE, E5, Kind, builtin, ocr_id, ocr_model, preset};
use builtin::{BUILTINS, UNKNOWN};
pub use custom::CustomModel;
use custom::{CHANGED, IO, MISSING, Record};
pub use embedding::{Embedder, EmbeddingOptions, Pooling};
use ocr::{
    Recognizer,
    models::{Asset, Model, Preferences, Result},
};
pub use selection::{EmbeddingCache, Selection, selected_embedding};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    path::Path,
};

const CONFIG: &str = "local-models.json";
const DUPLICATE: &str = "该模型已添加";
const INVALID: &str = "无法读取本地模型配置";

#[derive(Serialize, Deserialize)]
struct Config {
    ocr: String,
    embedding: Option<String>,
    custom: Vec<Record>,
}

#[derive(Serialize, Debug, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Missing,
    Ready,
    Incomplete,
    Changed,
    Unreachable,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Builtin,
    Imported,
    Path,
}

#[derive(Serialize)]
pub struct LocalModel {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub source: Source,
    pub state: State,
    pub received: u64,
    pub total: u64,
    pub checked: bool,
    pub assets: Vec<Asset>,
    pub reason: Option<&'static str>,
    pub preset: Option<EmbeddingOptions>,
}

#[derive(Serialize)]
pub struct Status {
    pub ocr: String,
    pub embedding: Option<String>,
    pub models: Vec<LocalModel>,
}

fn lock(data: &Path) -> Result<File> {
    fs::create_dir_all(data).map_err(|_| IO)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data.join(".local-models.lock"))
        .map_err(|_| IO)?;
    file.lock().map_err(|_| IO)?;
    Ok(file)
}

impl Config {
    fn load(data: &Path) -> Result<Self> {
        match fs::read(data.join(CONFIG)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| INVALID),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let old = Preferences::load(data);
                let cfg = Self {
                    ocr: ocr_id(old.model).into(),
                    embedding: None,
                    custom: vec![],
                };
                if data.join("local-ocr.json").is_file() {
                    cfg.save(data)?;
                }
                Ok(cfg)
            }
            Err(_) => Err(INVALID),
        }
    }
    fn save(&self, data: &Path) -> Result<()> {
        let file = tempfile::NamedTempFile::new_in(data).map_err(|_| IO)?;
        serde_json::to_writer(file.as_file(), self).map_err(|_| IO)?;
        file.as_file().sync_all().map_err(|_| IO)?;
        file.persist(data.join(CONFIG)).map_err(|_| IO)?;
        Ok(())
    }
    fn record(&self, kind: Kind, id: &str) -> Result<usize> {
        self.custom
            .iter()
            .position(|r| r.kind() == kind && r.id() == id)
            .ok_or(UNKNOWN)
    }
    fn refresh(&mut self, data: &Path, i: usize) -> Result<()> {
        let mut record = self.custom[i].clone();
        if record.refresh(data)? {
            let old = self.custom[i].id();
            let new = record.id();
            if old != new && self.custom.iter().any(|r| r.id() == new) {
                return Err(DUPLICATE);
            }
            if self.ocr == old {
                self.ocr = new.clone();
            }
            if self.embedding.as_ref() == Some(&old) {
                self.embedding = Some(new);
            }
            self.custom[i] = record;
            self.save(data)?;
        }
        Ok(())
    }
}

pub fn initialize(data: &Path) -> Result<()> {
    let _lock = lock(data)?;
    let mut cfg = Config::load(data)?;
    for i in 0..cfg.custom.len() {
        // 离线或损坏的模型单独暂停，打开设置时显示具体原因。
        let _ = cfg.refresh(data, i);
    }
    Ok(())
}

/// 体检只读配置和目录。用户自带模型暂时离线时仍保留相应缓存。
pub fn missing_model(data: &Path) -> impl Fn(&str) -> bool {
    let custom = fs::read(data.join(CONFIG))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Config>(&bytes).ok())
        .map(|cfg| cfg.custom.iter().map(Record::id).collect::<Vec<_>>());
    let missing = [BGE, E5]
        .into_iter()
        .filter(|id| {
            builtin(data, id).is_ok_and(|model| {
                model.assets.iter().all(|asset| {
                    model
                        .dir
                        .join(asset.name)
                        .try_exists()
                        .is_ok_and(|exists| !exists)
                })
            })
        })
        .collect::<Vec<_>>();
    move |key| {
        let id = key
            .strip_prefix("local:")
            .unwrap_or(key)
            .split(':')
            .next()
            .unwrap_or("");
        missing.contains(&id)
            || (id.starts_with("custom-")
                && custom
                    .as_ref()
                    .is_some_and(|list| !list.iter().any(|known| known == id)))
    }
}

pub fn selected_ocr(data: &Path) -> Result<String> {
    let _lock = lock(data)?;
    Ok(Config::load(data)?.ocr)
}

fn builtin_status(data: &Path, id: &str) -> Result<LocalModel> {
    let entry = builtin(data, id)?;
    let mut received = 0;
    let mut ready = true;
    let mut present = false;
    for a in &entry.assets {
        let file = entry.dir.join(a.name);
        let part = a.partial(&entry.dir);
        let valid = a.valid(&file);
        ready &= valid;
        // 两个识别模型共用同一本字典。
        present |= (a.name != "ppocrv6_dict.txt") && (file.exists() || part.exists());
        received += if valid {
            a.size
        } else {
            fs::metadata(part).map_or(0, |m| m.len().min(a.size))
        };
    }
    let state = if ready {
        State::Ready
    } else if present {
        State::Incomplete
    } else {
        State::Missing
    };
    Ok(LocalModel {
        id: id.into(),
        kind: entry.kind,
        name: if entry.kind == Kind::Ocr {
            format!("PP-OCRv6 {id}")
        } else {
            id.into()
        },
        source: Source::Builtin,
        state,
        received,
        total: entry.assets.iter().map(|a| a.size).sum(),
        checked: ready,
        assets: entry.assets,
        reason: None,
        preset: preset(id).ok(),
    })
}

pub fn status(data: &Path) -> Result<Status> {
    let mut models = BUILTINS
        .iter()
        .map(|id| builtin_status(data, id))
        .collect::<Result<Vec<_>>>()?;
    let _lock = lock(data)?;
    let mut cfg = Config::load(data)?;
    for i in 0..cfg.custom.len() {
        let reason = cfg.refresh(data, i).err();
        let r = &cfg.custom[i];
        let state = match reason {
            Some(MISSING) => State::Unreachable,
            Some(_) => State::Incomplete,
            None if r.changed => State::Changed,
            None => State::Ready,
        };
        models.push(LocalModel {
            id: r.id(),
            kind: r.kind(),
            name: r.name.clone(),
            source: if r.copied() {
                Source::Imported
            } else {
                Source::Path
            },
            state,
            received: if reason.is_some() { 0 } else { r.size() },
            total: r.size(),
            checked: false,
            assets: vec![],
            reason,
            preset: None,
        });
    }
    Ok(Status {
        ocr: cfg.ocr,
        embedding: cfg.embedding,
        models,
    })
}

pub fn add(data: &Path, input: CustomModel) -> Result<String> {
    let (record, staging) = Record::prepare(input, data)?;
    let _lock = lock(data)?;
    let mut cfg = Config::load(data)?;
    let id = record.id();
    if cfg.custom.iter().any(|r| r.id() == id) {
        return Err(DUPLICATE);
    }
    if let Some(temp) = staging {
        record.publish(data, temp)?;
    }
    cfg.custom.push(record);
    if let Err(e) = cfg.save(data) {
        if let Some(record) = cfg.custom.last() {
            let _ = record.remove_copy(data);
        }
        return Err(e);
    }
    Ok(id)
}

/// 接口设置只允许选择已安装的模型。旧配置迁移和备份恢复仍可保留待下载的识别档位。
pub fn select_installed(data: &Path, kind: Kind, id: Option<&str>) -> Result<()> {
    if kind == Kind::Ocr
        && let Some(model) = id.and_then(ocr_model)
        && model.verified(data).is_none()
    {
        return Err(MISSING);
    }
    select(data, kind, id)
}

pub fn select(data: &Path, kind: Kind, id: Option<&str>) -> Result<()> {
    let _lock = lock(data)?;
    let mut cfg = Config::load(data)?;
    if let Some(id) = id {
        if BUILTINS.contains(&id) {
            let model = builtin(data, id)?;
            if model.kind != kind {
                return Err(UNKNOWN);
            }
            if kind == Kind::Embedding
                && model
                    .assets
                    .iter()
                    .any(|a| !a.valid(&model.dir.join(a.name)))
            {
                return Err(MISSING);
            }
        } else {
            let i = cfg.record(kind, id)?;
            cfg.refresh(data, i)?;
            if cfg.custom[i].id() != id {
                return Err(CHANGED);
            }
            cfg.custom[i].changed = false;
        }
    }
    match kind {
        Kind::Ocr => cfg.ocr = id.ok_or(UNKNOWN)?.into(),
        Kind::Embedding => cfg.embedding = id.map(str::to_owned),
    }
    cfg.save(data)
}

pub fn remove(data: &Path, kind: Kind, id: &str) -> Result<()> {
    let _lock = lock(data)?;
    let mut cfg = Config::load(data)?;
    if BUILTINS.contains(&id) {
        let model = builtin(data, id)?;
        if model.kind != kind {
            return Err(UNKNOWN);
        }
        if data.join("models").is_symlink()
            || model.dir.is_symlink()
            || (kind == Kind::Embedding && data.join("models/embedding").is_symlink())
        {
            return Err(IO);
        }
        for a in model.assets {
            if a.name == "ppocrv6_dict.txt" {
                let other = if id == "medium" {
                    Model::Small
                } else {
                    Model::Medium
                };
                if other.assets()[..2]
                    .iter()
                    .any(|asset| model.dir.join(asset.name).exists())
                {
                    continue;
                }
            }
            for file in [model.dir.join(a.name), a.partial(&model.dir)] {
                if file.exists() {
                    fs::remove_file(file).map_err(|_| IO)?;
                }
            }
        }
    } else {
        let i = cfg.record(kind, id)?;
        cfg.custom[i].remove_copy(data)?;
        cfg.custom.remove(i);
    }
    if cfg.ocr == id {
        cfg.ocr = if Model::Small.verified(data).is_some() {
            "small"
        } else {
            "medium"
        }
        .into();
    }
    if cfg.embedding.as_deref() == Some(id) {
        cfg.embedding = None;
    }
    cfg.save(data)
}

/// 扫描开始时只检查元数据。首次遇到未缓存页时再加载权重。
pub fn ocr_engine(data: &Path) -> Result<(String, bool)> {
    let _lock = lock(data)?;
    let mut cfg = Config::load(data)?;
    if let Some(model) = ocr_model(&cfg.ocr) {
        let dir = ocr::models::directory(data);
        let ready = model.assets().iter().all(|a| {
            dir.join(a.name)
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() == a.size)
        });
        return Ok((model.engine().into(), ready));
    }
    let i = cfg.record(Kind::Ocr, &cfg.ocr)?;
    cfg.refresh(data, i)?;
    Ok((cfg.ocr, true))
}

pub fn recognizer(data: &Path, engine: &str) -> Result<Recognizer> {
    recognizer_with_threads(data, engine, None)
}

pub fn recognizer_with_threads(
    data: &Path,
    engine: &str,
    threads: Option<usize>,
) -> Result<Recognizer> {
    if let Some(model) = [Model::Medium, Model::Small]
        .into_iter()
        .find(|m| m.engine() == engine)
    {
        return Recognizer::open_with_threads(data, model, threads);
    }
    let files = {
        let _lock = lock(data)?;
        let mut cfg = Config::load(data)?;
        let i = cfg.record(Kind::Ocr, engine)?;
        cfg.refresh(data, i)?;
        if cfg.ocr != engine {
            return Err(CHANGED);
        }
        cfg.custom[i].verified_bytes(data)?
    };
    let [det, rec, dict] = files.try_into().map_err(|_| MISSING)?;
    Recognizer::custom_with_threads(det, rec, &dict, false, threads)
}

pub fn embedding(data: &Path) -> Result<Option<(String, Embedder)>> {
    let (key, files, opts) = {
        let _lock = lock(data)?;
        let mut cfg = Config::load(data)?;
        let Some(id) = cfg.embedding.as_deref() else {
            return Ok(None);
        };
        if let Ok(opts) = preset(id) {
            let model = builtin(data, id)?;
            let paths = model
                .assets
                .iter()
                .map(|a| model.dir.join(a.name))
                .collect::<Vec<_>>();
            if model.assets.iter().zip(&paths).any(|(a, p)| !a.valid(p)) {
                return Err(MISSING);
            }
            (
                format!("local:{id}:int8:{}", opts.max_tokens),
                custom::read(&paths)?,
                opts,
            )
        } else {
            let i = cfg.record(Kind::Embedding, id)?;
            cfg.refresh(data, i)?;
            let r = &cfg.custom[i];
            let opts = r.options.clone().ok_or(UNKNOWN)?;
            (
                format!("local:{}:{}", r.id(), opts.max_tokens),
                r.verified_bytes(data)?,
                opts,
            )
        }
    };
    let [weights, tokenizer] = files.try_into().map_err(|_| MISSING)?;
    Ok(Some((key, Embedder::new(&weights, &tokenizer, opts)?)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    #[test]
    fn migrates_legacy_choice_once_and_preserves_invalid_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        fs::write(
            data.join("local-ocr.json"),
            r#"{"model":"small","download":false}"#,
        )
        .unwrap();
        initialize(data).unwrap();
        assert_eq!(status(data).unwrap().ocr, "small");
        select(data, Kind::Ocr, Some("medium")).unwrap();
        initialize(data).unwrap();
        let s = status(data).unwrap();
        assert_eq!(s.ocr, "medium");
        assert!(s.embedding.is_none());
        assert_eq!(s.models.len(), 4);
        assert!(s.models.iter().all(|m| m.state == State::Missing));
        fs::write(data.join(CONFIG), "invalid").unwrap();
        assert!(select(data, Kind::Ocr, Some("small")).is_err());
        assert_eq!(fs::read_to_string(data.join(CONFIG)).unwrap(), "invalid");
    }

    #[test]
    fn settings_reject_missing_or_incomplete_ocr_without_changing_the_selection() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let original = selected_ocr(data).unwrap();
        let other = if original == "medium" {
            Model::Small
        } else {
            Model::Medium
        };
        let change = || select_installed(data, Kind::Ocr, Some(ocr_id(other)));
        assert_eq!(change(), Err(MISSING));
        let folder = ocr::models::directory(data);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(other.assets()[0].name), b"partial").unwrap();
        assert_eq!(change(), Err(MISSING));
        assert_eq!(selected_ocr(data).unwrap(), original);
    }

    #[test]
    fn rejects_wrong_roles_missing_weights_and_unknown_paths() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        assert_eq!(select(data, Kind::Embedding, Some("medium")), Err(UNKNOWN));
        assert_eq!(select(data, Kind::Ocr, None), Err(UNKNOWN));
        assert_eq!(select(data, Kind::Embedding, Some(BGE)), Err(MISSING));
        assert_eq!(remove(data, Kind::Embedding, "../outside"), Err(UNKNOWN));
        assert!(embedding(data).unwrap().is_none());
        assert_ne!(preset(BGE).unwrap(), preset(E5).unwrap());
    }

    #[test]
    fn shared_dictionary_is_kept_until_both_ocr_models_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let folder = ocr::models::directory(data);
        fs::create_dir_all(&folder).unwrap();
        for model in [Model::Small, Model::Medium] {
            for a in model.assets() {
                fs::write(folder.join(a.name), b"x").unwrap();
            }
        }
        remove(data, Kind::Ocr, "small").unwrap();
        let dict = folder.join("ppocrv6_dict.txt");
        assert!(dict.exists());
        assert_eq!(status(data).unwrap().models[1].state, State::Missing);
        remove(data, Kind::Ocr, "medium").unwrap();
        assert!(!dict.exists());
    }

    #[cfg(unix)]
    #[test]
    fn deleting_a_builtin_does_not_follow_a_link_to_another_directory() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path();
        let files = tempfile::tempdir().unwrap();
        let file = files.path().join("pp-ocrv6_medium_det.onnx");
        fs::write(&file, b"sample").unwrap();
        fs::create_dir(data.join("models")).unwrap();
        std::os::unix::fs::symlink(files.path(), ocr::models::directory(data)).unwrap();
        assert_eq!(remove(data, Kind::Ocr, "medium"), Err(IO));
        assert_eq!(fs::read(file).unwrap(), b"sample");
    }

    #[test]
    fn interrupted_download_is_visible_and_removable() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path();
        let b = builtin(data, BGE).unwrap();
        assert!(
            ocr::models::download(
                &b.dir,
                &b.assets,
                |_, _| Ok(ocr::models::Stream {
                    offset: 0,
                    body: Box::new(Cursor::new(b"abc"))
                }),
                |_| true
            )
            .is_err()
        );
        let s = status(data).unwrap();
        assert_eq!(
            (s.models[2].state, s.models[2].received),
            (State::Incomplete, 3)
        );
        assert_eq!(s.models[3].state, State::Missing);
        remove(data, Kind::Embedding, BGE).unwrap();
        assert_eq!(status(data).unwrap().models[2].state, State::Missing);
    }

    #[test]
    fn rejected_external_references_leave_no_record_or_imported_files() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let model = data.join("bad.onnx");
        let tokenizer = data.join("tokens.json");
        fs::write(&model, [58, 4, 42, 2, 112, 1]).unwrap();
        fs::write(&tokenizer, "{}").unwrap();
        let input = CustomModel::Embedding {
            name: "外部引用".into(),
            model,
            tokenizer,
            copy: true,
            options: preset(BGE).unwrap(),
        };
        assert_eq!(
            add(data, input).unwrap_err(),
            "模型引用了外部数据文件，请使用单文件 ONNX 模型"
        );
        assert_eq!(fs::read_dir(custom::imported(data)).unwrap().count(), 0);
        assert_eq!(status(data).unwrap().models.len(), 4);
    }
}
