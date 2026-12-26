// SPDX-License-Identifier: AGPL-3.0-only
//! 虚拟路径只在清单中查找。磁盘访问始终从外层包开始，逐层按规范化的成员名取内容。
use crate::{Failure, Pool, Process, RenderedPage};
use anyhow::{Result, ensure};
use extract::{Source, archive::Archive};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};
use store::{
    Reader,
    catalog::{Root, StoredFile},
};

#[derive(Clone)]
pub struct Member {
    pub outer_id: i64,
    pub outer_path: PathBuf,
    pub size: u64,
    pub mtime: u64,
    pub chain: Vec<String>,
    pub limit: Option<String>,
    pub hash: Option<[u8; 32]>,
}

pub(super) fn resolve(
    db: &Reader,
    files: &[StoredFile],
    roots: &BTreeMap<i64, Arc<Root>>,
) -> Result<BTreeMap<i64, Box<Member>>> {
    let mut members = BTreeMap::new();
    let mut details = BTreeMap::new();
    for file in files.iter().filter(|f| f.container_id.is_some()) {
        let mut cursor = file;
        let mut chain = Vec::new();
        while let Some(id) = cursor.container_id {
            ensure!(chain.len() < 3, "压缩包嵌套过深");
            let parent = &files[files
                .binary_search_by_key(&id, |f| f.id)
                .map_err(|_| anyhow::anyhow!("找不到压缩包"))?];
            ensure!(parent.meta.root == file.meta.root, "压缩包所在目录已变更");
            let name = cursor
                .meta
                .relative
                .strip_prefix(&parent.meta.relative)
                .and_then(|s| s.strip_prefix('/'))
                .ok_or_else(|| anyhow::anyhow!("无效的成员路径"))?;
            chain.push(name.to_owned());
            cursor = parent;
        }
        chain.reverse();
        let root = roots
            .get(&file.meta.root)
            .ok_or_else(|| anyhow::anyhow!("目录已移除"))?;
        let (hash, limit) = if file.text_id.is_none() {
            if let std::collections::btree_map::Entry::Vacant(e) = details.entry(cursor.id) {
                e.insert(db.member_details(cursor.id)?);
            }
            let info = &details[&cursor.id];
            (
                info.hashes.get(&file.id).copied(),
                info.limits.get(&file.id).cloned(),
            )
        } else {
            (None, None)
        };
        members.insert(
            file.id,
            Box::new(Member {
                outer_id: cursor.id,
                outer_path: root.display_path().join(&cursor.meta.relative),
                size: cursor.meta.size as u64,
                mtime: cursor.meta.mtime as u64,
                chain,
                limit,
                hash,
            }),
        );
    }
    Ok(members)
}

#[derive(Serialize, Deserialize)]
pub(super) struct Request {
    path: PathBuf,
    chain: Vec<String>,
    hash: [u8; 32],
    action: Action,
}

#[derive(Serialize, Deserialize)]
enum Action {
    Render { image: bool, page: u32, scale: f32 },
    Check,
    Copy(PathBuf),
}

#[derive(Serialize, Deserialize)]
enum Output {
    Page(RenderedPage),
    Saved,
}

impl Member {
    fn request(&self, hash: [u8; 32], action: Action) -> Result<Output, Failure> {
        self.request_with(
            &std::env::current_exe().map_err(|_| Failure::Io)?,
            hash,
            action,
        )
    }

    fn request_with(&self, exe: &Path, hash: [u8; 32], action: Action) -> Result<Output, Failure> {
        let request = Request {
            path: self.outer_path.clone(),
            chain: self.chain.clone(),
            hash,
            action,
        };
        let mut process = Process::start_with("--parser", exe).map_err(|_| Failure::Io)?;
        Pool::default().exchange(&mut process, &request, &AtomicBool::new(false))
    }
    pub fn render(
        &self,
        hash: [u8; 32],
        image: bool,
        page: u32,
        scale: f32,
    ) -> Result<RenderedPage, Failure> {
        match self.request(hash, Action::Render { image, page, scale })? {
            Output::Page(page) => Ok(page),
            _ => Err(Failure::Corrupt),
        }
    }
    pub fn pdf_with(
        &self,
        exe: &Path,
        hash: [u8; 32],
        page: u32,
        scale: f32,
    ) -> Result<RenderedPage, Failure> {
        match self.request_with(
            exe,
            hash,
            Action::Render {
                image: false,
                page,
                scale,
            },
        )? {
            Output::Page(page) => Ok(page),
            _ => Err(Failure::Corrupt),
        }
    }
    pub fn copy_to(&self, hash: [u8; 32], path: &Path) -> Result<(), Failure> {
        match self.request(hash, Action::Copy(path.to_owned()))? {
            Output::Saved => Ok(()),
            _ => Err(Failure::Corrupt),
        }
    }
}

impl crate::FileRecord {
    pub fn matches_content(&self, exe: &Path, expected: [u8; 32]) -> bool {
        if let Some(member) = &self.member {
            member.request_with(exe, expected, Action::Check).is_ok()
        } else {
            crate::scan::fingerprint(&self.path).ok() == Some(expected)
        }
    }
}

impl Request {
    fn data(&self) -> Result<Vec<u8>, Failure> {
        if !(1..=3).contains(&self.chain.len())
            || !self.path.symlink_metadata().is_ok_and(|m| m.is_file())
        {
            return Err(Failure::Io);
        }
        let mut source = Source::Path(&self.path);
        for name in &self.chain {
            let mut archive = Archive::open(source)?;
            let entry = archive
                .list()?
                .entries
                .into_iter()
                .find(|entry| entry.name == *name)
                .ok_or(Failure::Io)?;
            source = Source::Bytes {
                name,
                data: archive.bytes(&entry)?,
            };
        }
        let Source::Bytes { data, .. } = source else {
            return Err(Failure::Io);
        };
        if blake3::hash(&data).as_bytes() != &self.hash {
            return Err(Failure::Io);
        }
        Ok(data)
    }

    fn run(&self) -> Result<Output, Failure> {
        let data = self.data()?;
        match &self.action {
            Action::Render { image, page, scale } => {
                let parser = if *image {
                    None
                } else {
                    Some(crate::PdfParser::load(
                        &crate::library().map_err(|_| Failure::Unsupported)?,
                    )?)
                };
                let source = Source::Bytes {
                    name: self.chain.last().unwrap(),
                    data,
                };
                source
                    .render(*image, parser.as_ref(), *page, *scale)
                    .map(Output::Page)
            }
            Action::Check => Ok(Output::Saved),
            Action::Copy(path) => {
                let mut file = std::fs::File::create_new(path).map_err(|_| Failure::Io)?;
                file.write_all(&data).map_err(|_| Failure::Io)?;
                let mut perms = file.metadata().map_err(|_| Failure::Io)?.permissions();
                perms.set_readonly(true);
                file.set_permissions(perms).map_err(|_| Failure::Io)?;
                Ok(Output::Saved)
            }
        }
    }
    pub(super) fn respond(self, out: &mut impl Write) -> std::io::Result<()> {
        ipc::send(out, &self.run())
    }
}
