// SPDX-License-Identifier: AGPL-3.0-only
//! 自定义路径只读。导入文件按固定名称存放，删除时从摘要推导托管位置。
use crate::{Embedder, EmbeddingOptions, Kind};
use ocr::{Recognizer, models::Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(crate) const IO: &str = "无法读写模型目录，请检查磁盘空间和权限";
pub(crate) const MISSING: &str = "找不到模型文件，请检查路径或连接磁盘";
pub(crate) const CHANGED: &str = "模型文件已变化，请重新检查";

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum CustomModel {
    Ocr {
        name: String,
        det: PathBuf,
        rec: PathBuf,
        dict: PathBuf,
        copy: bool,
    },
    Embedding {
        name: String,
        model: PathBuf,
        tokenizer: PathBuf,
        options: EmbeddingOptions,
        copy: bool,
    },
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Stamp {
    size: u64,
    modified: SystemTime,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Record {
    pub name: String,
    pub digest: String,
    pub options: Option<EmbeddingOptions>,
    // 导入的模型只保留摘要，绝不保存用户原始路径。
    paths: Option<Vec<PathBuf>>,
    stamps: Vec<Stamp>,
    pub changed: bool,
}

fn stamps(paths: &[PathBuf]) -> Result<Vec<Stamp>> {
    paths
        .iter()
        .map(|path| {
            let meta = fs::metadata(path).map_err(|_| MISSING)?;
            if !meta.is_file() {
                return Err(MISSING);
            }
            Ok(Stamp {
                size: meta.len(),
                modified: meta.modified().map_err(|_| MISSING)?,
            })
        })
        .collect()
}

pub(crate) fn read(paths: &[PathBuf]) -> Result<Vec<Vec<u8>>> {
    paths
        .iter()
        .map(|p| fs::read(p).map_err(|_| MISSING))
        .collect()
}

fn digest(files: &[Vec<u8>]) -> String {
    let mut hash = blake3::Hasher::new();
    for file in files {
        hash.update(&(file.len() as u64).to_le_bytes());
        hash.update(file);
    }
    hash.finalize().to_hex().to_string()
}

pub(crate) fn imported(data: &Path) -> PathBuf {
    data.join("models/imported")
}

impl Record {
    pub fn id(&self) -> String {
        format!(
            "custom-{}",
            self.digest.chars().take(12).collect::<String>()
        )
    }
    pub fn kind(&self) -> Kind {
        if self.options.is_some() {
            Kind::Embedding
        } else {
            Kind::Ocr
        }
    }
    pub fn copied(&self) -> bool {
        self.paths.is_none()
    }
    pub fn size(&self) -> u64 {
        self.stamps.iter().map(|s| s.size).sum()
    }
    fn filenames(&self) -> &'static [&'static str] {
        match self.kind() {
            Kind::Embedding => &["model.onnx", "tokenizer.json"],
            Kind::Ocr => &["det.onnx", "rec.onnx", "dict.txt"],
        }
    }

    fn directory(&self, data: &Path) -> Result<PathBuf> {
        if self.digest.len() != 64 || !self.digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(IO);
        }
        Ok(imported(data).join(&self.digest))
    }
    fn paths(&self, data: &Path) -> Result<Vec<PathBuf>> {
        if let Some(paths) = &self.paths {
            return Ok(paths.clone());
        }
        let dir = self.directory(data)?;
        Ok(self.filenames().iter().map(|name| dir.join(name)).collect())
    }

    fn trial(&self, files: Vec<Vec<u8>>) -> Result<()> {
        match &self.options {
            Some(opts) => {
                let [model, tokenizer] = files.try_into().map_err(|_| MISSING)?;
                Embedder::new(&model, &tokenizer, opts.clone())?.trial()?;
            }
            None => {
                let [det, rec, dict] = files.try_into().map_err(|_| MISSING)?;
                Recognizer::custom(det, rec, &dict, true)?;
            }
        }
        Ok(())
    }

    pub fn prepare(input: CustomModel, data: &Path) -> Result<(Self, Option<tempfile::TempDir>)> {
        let (name, paths, options, copy) = match input {
            CustomModel::Ocr {
                name,
                det,
                rec,
                dict,
                copy,
            } => (name, vec![det, rec, dict], None, copy),
            CustomModel::Embedding {
                name,
                model,
                tokenizer,
                options,
                copy,
            } => (name, vec![model, tokenizer], Some(options), copy),
        };
        if name.trim().is_empty() {
            return Err("请填写模型名称");
        }
        let before = stamps(&paths)?;
        let files = read(&paths)?;
        if before != stamps(&paths)? {
            return Err(CHANGED);
        }
        let mut record = Self {
            name: name.trim().to_string(),
            paths: (!copy).then_some(paths),
            options,
            stamps: before,
            digest: digest(&files),
            changed: false,
        };
        let mut temp = None;
        if copy {
            let dir = imported(data);
            fs::create_dir_all(&dir).map_err(|_| IO)?;
            let staging = tempfile::tempdir_in(dir).map_err(|_| IO)?;
            let mut dest = Vec::new();
            for (name, bytes) in record.filenames().iter().zip(&files) {
                let path = staging.path().join(name);
                fs::write(&path, bytes).map_err(|_| IO)?;
                dest.push(path);
            }
            record.stamps = stamps(&dest)?;
            temp = Some(staging);
        }
        record.trial(files)?;
        Ok((record, temp))
    }

    pub fn publish(&self, data: &Path, temp: tempfile::TempDir) -> Result<()> {
        let dir = self.directory(data)?;
        if dir.exists() {
            return Err(IO);
        }
        fs::rename(temp.path(), dir).map_err(|_| IO)
    }

    pub fn remove_copy(&self, data: &Path) -> Result<()> {
        if !self.copied() {
            return Ok(());
        }
        let dir = self.directory(data)?;
        if !dir.exists() {
            return Ok(());
        }
        if dir.is_symlink() || imported(data).is_symlink() || data.join("models").is_symlink() {
            return Err(IO);
        }
        for name in self.filenames() {
            let path = dir.join(name);
            if path.exists() {
                fs::remove_file(path).map_err(|_| IO)?;
            }
        }
        fs::remove_dir(dir).map_err(|_| IO)
    }

    pub fn refresh(&mut self, data: &Path) -> Result<bool> {
        let paths = self.paths(data)?;
        let current = stamps(&paths)?;
        if current == self.stamps {
            return Ok(false);
        }
        let files = read(&paths)?;
        let next = digest(&files);
        if self.copied() && self.digest != next {
            return Err(CHANGED);
        }
        self.trial(files)?;
        if stamps(&paths)? != current {
            return Err(CHANGED);
        }
        self.changed |= self.digest != next;
        self.digest = next;
        self.stamps = current;
        Ok(true)
    }

    pub fn verified_bytes(&self, data: &Path) -> Result<Vec<Vec<u8>>> {
        let paths = self.paths(data)?;
        if stamps(&paths)? != self.stamps {
            return Err(CHANGED);
        }
        let bytes = read(&paths)?;
        if digest(&bytes) != self.digest {
            return Err(CHANGED);
        }
        Ok(bytes)
    }
}
