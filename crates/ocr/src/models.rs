// SPDX-License-Identifier: AGPL-3.0-only
//! 只操作固定清单中的模型。下载器由主进程注入，索引进程只能读取已校验的文件。
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub type Result<T> = std::result::Result<T, &'static str>;
const IO: &str = "无法读写模型目录，请检查磁盘空间和权限";
const BAD: &str = "模型校验失败，已丢弃损坏的文件，请重试";
const STOP: &str = "已停止，重新下载时将继续";
const BROKEN: &str = "传输中断，请重试以继续下载";
const SOURCE: &str = "未找到完整的模型文件，请选择包含检测模型、识别模型和字典的文件夹";
const CONFIG: &str = "local-ocr.json";

#[derive(Clone, Copy, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Model {
    #[default]
    Medium,
    Small,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub struct Preferences {
    pub model: Model,
}

impl Preferences {
    pub fn load(data: &Path) -> Self {
        fs::read(data.join(CONFIG))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    pub fn save(self, data: &Path) -> Result<()> {
        fs::create_dir_all(data).map_err(|_| IO)?;
        let file = tempfile::NamedTempFile::new_in(data).map_err(|_| IO)?;
        serde_json::to_writer(file.as_file(), &self).map_err(|_| IO)?;
        file.as_file().sync_all().map_err(|_| IO)?;
        file.persist(data.join(CONFIG)).map_err(|_| IO)?;
        Ok(())
    }
}

#[derive(Clone, Copy, Serialize)]
pub struct Asset {
    pub name: &'static str,
    pub size: u64,
    hash: &'static str,
}

const MEDIUM_DET: Asset = Asset {
    name: "pp-ocrv6_medium_det.onnx",
    size: 62032837,
    hash: "eb13b44b25bb36f89528b68720af8a61d9cf381176107f465db1757b65d086e1",
};
const MEDIUM_REC: Asset = Asset {
    name: "pp-ocrv6_medium_rec.onnx",
    size: 76554979,
    hash: "9c09abf0957f7968c7586464b7397b84ad2387a0497a351af40e9acc71b673ba",
};
const SMALL_DET: Asset = Asset {
    name: "pp-ocrv6_small_det.onnx",
    size: 9880512,
    hash: "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e",
};
const SMALL_REC: Asset = Asset {
    name: "pp-ocrv6_small_rec.onnx",
    size: 21159378,
    hash: "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634",
};
const DICT: Asset = Asset {
    name: "ppocrv6_dict.txt",
    size: 74947,
    hash: "b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d",
};

pub fn directory(data: &Path) -> PathBuf {
    data.join("models").join("pp-ocrv6")
}

impl Model {
    pub fn assets(self) -> [Asset; 3] {
        match self {
            Self::Medium => [MEDIUM_DET, MEDIUM_REC, DICT],
            Self::Small => [SMALL_DET, SMALL_REC, DICT],
        }
    }

    pub fn verified(self, data: &Path) -> Option<[PathBuf; 3]> {
        let dir = directory(data);
        let assets = self.assets();
        let paths = assets.map(|a| dir.join(a.name));
        assets
            .iter()
            .zip(&paths)
            .all(|(a, p)| a.valid(p))
            .then_some(paths)
    }

    pub fn install(
        self,
        data: &Path,
        source: Option<&Path>,
        mut fetch: impl FnMut(Asset, u64) -> Result<Stream>,
        mut progress: impl FnMut(Progress) -> bool,
    ) -> Result<()> {
        let dir = directory(data);
        fs::create_dir_all(&dir).map_err(|_| IO)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(".install"))
            .map_err(|_| IO)?;
        lock.try_lock().map_err(|_| "正在安装模型，请稍后重试")?;
        let assets = self.assets();
        let total = assets.iter().map(|a| a.size).sum();
        let mut base = 0;
        for asset in assets {
            let target = dir.join(asset.name);
            if !asset.valid(&target) {
                let mut report = |bytes| {
                    progress(Progress {
                        name: asset.name,
                        done: base + bytes,
                        total,
                    })
                };
                if let Some(folder) = source {
                    let input = folder.join(asset.name);
                    if !input.is_file() {
                        return Err(SOURCE);
                    }
                    let mut file = File::open(input).map_err(|_| SOURCE)?;
                    let mut temp = tempfile::NamedTempFile::new_in(&dir).map_err(|_| IO)?;
                    asset.copy(&mut file, temp.as_file_mut(), 0, &mut report)?;
                    if !asset.valid(temp.path()) {
                        return Err(BAD);
                    }
                    temp.persist(&target).map_err(|_| IO)?;
                    let _ = fs::remove_file(asset.partial(&dir));
                } else {
                    asset.download(&dir, &mut fetch, &mut report)?;
                }
            }
            base += asset.size;
            if !progress(Progress {
                name: asset.name,
                done: base,
                total,
            }) {
                return Err(STOP);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Serialize)]
pub struct Progress {
    pub name: &'static str,
    pub done: u64,
    pub total: u64,
}

pub struct Stream {
    pub offset: u64,
    pub body: Box<dyn Read>,
}

impl Asset {
    fn partial(self, dir: &Path) -> PathBuf {
        dir.join(format!("{}.part", self.name))
    }
    fn valid(self, path: &Path) -> bool {
        let Ok(file) = File::open(path) else {
            return false;
        };
        if !file
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() == self.size)
        {
            return false;
        }
        let mut sha = Sha256::new();
        let mut input = file.take(self.size + 1);
        let mut buf = [0u8; 65536];
        loop {
            match input.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => sha.update(&buf[..n]),
                Err(_) => return false,
            }
        }
        sha.finalize()
            .iter()
            .zip(self.hash.as_bytes().chunks_exact(2))
            .all(|(&byte, hex)| {
                std::str::from_utf8(hex)
                    .ok()
                    .and_then(|v| u8::from_str_radix(v, 16).ok())
                    == Some(byte)
            })
            && self.hash.len() == 64
    }

    fn copy(
        self,
        input: &mut dyn Read,
        file: &mut File,
        mut done: u64,
        report: &mut impl FnMut(u64) -> bool,
    ) -> Result<()> {
        let mut buf = [0; 65536];
        if !report(done) {
            return Err(STOP);
        }
        loop {
            let n = input.read(&mut buf).map_err(|_| BROKEN)?;
            if n == 0 {
                break;
            }
            done += n as u64;
            if done > self.size {
                return Err(BAD);
            }
            file.write_all(&buf[..n]).map_err(|_| IO)?;
            if !report(done) {
                return Err(STOP);
            }
        }
        if done != self.size {
            return Err(BROKEN);
        }
        file.sync_all().map_err(|_| IO)
    }

    fn download(
        self,
        dir: &Path,
        fetch: &mut impl FnMut(Asset, u64) -> Result<Stream>,
        report: &mut impl FnMut(u64) -> bool,
    ) -> Result<()> {
        let part = self.partial(dir);
        let mut offset = fs::metadata(&part).map_or(0, |m| m.len());
        if offset >= self.size && !self.valid(&part) {
            fs::remove_file(&part).map_err(|_| IO)?;
            offset = 0;
        }
        if offset < self.size {
            if !report(offset) {
                return Err(STOP);
            }
            let mut incoming = fetch(self, offset)?;
            if incoming.offset != 0 && incoming.offset != offset {
                return Err(BROKEN);
            }
            let mut out = File::options()
                .create(true)
                .write(true)
                .append(incoming.offset > 0)
                .truncate(incoming.offset == 0)
                .open(&part)
                .map_err(|_| IO)?;
            let transfer = self.copy(&mut incoming.body, &mut out, incoming.offset, report);
            drop(out);
            if transfer == Err(BAD) {
                let _ = fs::remove_file(&part);
            }
            transfer?;
        }
        if !self.valid(&part) {
            fs::remove_file(&part).map_err(|_| IO)?;
            return Err(BAD);
        }
        fs::rename(part, dir.join(self.name)).map_err(|_| IO)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const SAMPLE: Asset = Asset {
        name: "test.onnx",
        size: 3,
        hash: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    };
    fn bytes(offset: u64, data: &'static [u8]) -> Result<Stream> {
        Ok(Stream {
            offset,
            body: Box::new(Cursor::new(data)),
        })
    }

    #[test]
    fn downloads_need_no_opt_in_and_import_stays_offline() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path();
        let prefs = Preferences::load(data);
        assert_eq!(prefs.model, Model::Medium);
        let check_download = |model: Model| {
            let mut requested = None;
            let result = model.install(
                data,
                None,
                |asset, offset| {
                    requested = Some((asset.name, offset));
                    Err("模拟离线")
                },
                |_| true,
            );
            assert_eq!(result, Err("模拟离线"));
            assert_eq!(requested, Some((model.assets()[0].name, 0)));
        };
        check_download(prefs.model);
        assert_eq!(
            prefs
                .model
                .install(data, Some(data), |_, _| panic!(), |_| true),
            Err(SOURCE)
        );
        fs::write(data.join(CONFIG), r#"{"model":"small","download":false}"#).unwrap();
        let old = Preferences::load(data);
        assert_eq!(old.model, Model::Small);
        check_download(old.model);
        old.save(data).unwrap();
        assert_eq!(
            fs::read_to_string(data.join(CONFIG)).unwrap(),
            r#"{"model":"small"}"#
        );
        assert_eq!(Preferences::load(data).model, Model::Small);
        assert!(Model::Small.verified(data).is_none());
    }

    #[test]
    fn interrupted_offline_and_resumed_at_exact_byte() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        assert_eq!(
            SAMPLE.download(dir, &mut |_, _| bytes(0, b"a"), &mut |_| true),
            Err(BROKEN)
        );
        assert!(
            SAMPLE
                .download(dir, &mut |_, _| Err("断网"), &mut |_| true)
                .is_err()
        );
        assert_eq!(fs::read(SAMPLE.partial(dir)).unwrap(), b"a");
        assert_eq!(
            SAMPLE.download(
                dir,
                &mut |_, n| {
                    assert_eq!(n, 1);
                    bytes(1, b"bc")
                },
                &mut |n| n < 3
            ),
            Err(STOP)
        );
        assert!(!dir.join(SAMPLE.name).exists());
        SAMPLE
            .download(dir, &mut |_, _| panic!(), &mut |_| true)
            .unwrap();
        assert!(SAMPLE.valid(&dir.join(SAMPLE.name)));
    }

    #[test]
    fn bad_digest_or_excess_never_published_then_full_restart() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        for data in [b"abd".as_slice(), b"abcd"] {
            assert_eq!(
                SAMPLE.download(dir, &mut |_, _| bytes(0, data), &mut |_| true),
                Err(BAD)
            );
            assert!(!SAMPLE.partial(dir).exists());
            assert!(!dir.join(SAMPLE.name).exists());
        }
        fs::write(SAMPLE.partial(dir), b"x").unwrap();
        SAMPLE
            .download(
                dir,
                &mut |_, n| {
                    assert_eq!(n, 1);
                    bytes(0, b"abc")
                },
                &mut |_| true,
            )
            .unwrap();
        assert!(SAMPLE.valid(&dir.join(SAMPLE.name)));
    }
}
