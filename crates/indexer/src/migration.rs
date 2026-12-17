// SPDX-License-Identifier: AGPL-3.0-only
//! 项目迁移只匹配明确的原路径、用户目录相对路径和同卷路径。不按名称遍历磁盘。
use crate::{
    roots::relative_path,
    roots::{location, validate_excludes},
    volumes,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use store::{
    Reader,
    catalog::VolumeKind,
    projects::{self, Change, Location, Restore, RestoredProject, SavedPath},
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paths {
    pub active: Option<String>,
    pub items: Vec<ProjectPaths>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectPaths {
    pub name: String,
    pub folders: Vec<SavedPath>,
}

fn now() -> Result<i64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_millis()
        .try_into()?)
}

impl Paths {
    pub fn capture(data: &Path, home: Option<&Path>) -> Result<Self> {
        let db = Reader::open(data)?;
        let projects = db.projects()?;
        let active = projects.current().map(|p| p.name.clone());
        let roots = db
            .roots()?
            .into_iter()
            .map(|r| {
                let path = r.display_path();
                (
                    r.id,
                    SavedPath {
                        home: home.and_then(|base| relative_path(base, &path).ok()),
                        path: path.to_string_lossy().into_owned(),
                        volume: (r.kind != VolumeKind::Internal).then_some((r.uid, r.relative)),
                        excludes: r.excludes,
                    },
                )
            })
            .collect::<BTreeMap<_, _>>();
        let mut items = Vec::new();
        for p in projects.items {
            let mut folders = p.missing;
            for id in p.roots {
                folders.push(
                    roots
                        .get(&id)
                        .ok_or_else(|| anyhow::anyhow!("目录已变更"))?
                        .clone(),
                );
            }
            items.push(ProjectPaths {
                name: p.name,
                folders,
            });
        }
        Ok(Self { active, items })
    }

    pub fn validate(&self) -> Result<()> {
        let mut names = BTreeSet::new();
        for p in &self.items {
            ensure!(
                !p.name.trim().is_empty()
                    && p.name.trim() == p.name
                    && !p.name.contains(char::is_control)
                    && names.insert(&p.name),
                "项目名称无效"
            );
            for folder in &p.folders {
                ensure!(
                    !folder.path.is_empty() && !folder.path.contains('\0'),
                    "文件夹路径无效"
                );
                validate_excludes(&folder.excludes)?;
            }
        }
        ensure!(
            self.active.as_ref().is_none_or(|a| names.contains(a)),
            "当前项目无效"
        );
        Ok(())
    }

    pub fn locate(self, data: &Path, home: Option<&Path>) -> Result<Restore> {
        self.validate()?;
        let mut mounted = None;
        let mut items = Vec::new();
        for p in self.items {
            let mut folders = Vec::new();
            for folder in p.folders {
                let found = if let Some((uid, relative)) = &folder.volume {
                    let volumes =
                        mounted.get_or_insert_with(|| volumes::mounted().unwrap_or_default());
                    volumes
                        .iter()
                        .find(|v| v.uid == *uid)
                        .and_then(|v| below(&v.mount, relative))
                        .and_then(|path| locate(data, &path))
                        .filter(|loc| loc.uid == *uid)
                } else {
                    locate(data, Path::new(&folder.path)).or_else(|| {
                        let path = below(home?, folder.home.as_deref()?)?;
                        if !path.canonicalize().ok()?.starts_with(home?) {
                            return None;
                        }
                        locate(data, &path)
                    })
                };
                folders.push((folder, found));
            }
            items.push(RestoredProject {
                name: p.name,
                folders,
            });
        }
        Ok(Restore {
            active: self.active,
            items,
            now: now()?,
        })
    }
}

fn below(base: &Path, relative: &str) -> Option<PathBuf> {
    let path = Path::new(relative);
    path.components()
        .all(|part| matches!(part, Component::Normal(_)))
        .then(|| base.join(path))
}

fn locate(data: &Path, path: &Path) -> Option<Location> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    #[cfg(windows)]
    if matches!(path.components().next(),Some(Component::Prefix(p)) if !matches!(p.kind(),std::path::Prefix::Disk(_)|std::path::Prefix::VerbatimDisk(_)))
    {
        return None;
    }
    let found = location(data, path).ok()?;
    std::fs::read_dir(path).ok()?;
    Some(found)
}

pub fn resolve(data: &Path, project: i64, path: String, replacement: Option<&Path>) -> Result<()> {
    let replacement = replacement
        .map(|p| {
            ensure!(p.is_absolute(), "请填写完整路径");
            std::fs::read_dir(p)?;
            location(data, p)
        })
        .transpose()?;
    projects::change(
        data,
        Change::Resolve {
            project,
            path,
            replacement,
            now: now()?,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn relocates_home_merges_once_and_repairs_missing_after_restart() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let base = tmp.path().canonicalize()?;
        let source = base.join("source");
        let target = base.join("target");
        for data in [&source, &target] {
            drop(store::Writer::create(data)?);
        }
        let home = base.join("home");
        let moved = base.join("new");
        let stable = base.join("stable");
        let absent = base.join("absent");
        for p in [&home.join("docs"), &stable, &absent] {
            fs::create_dir_all(p)?;
        }
        crate::save_project(
            &source,
            None,
            "示例".into(),
            &[home.join("docs"), absent.clone(), stable.clone()],
        )
        .unwrap();
        let id = Reader::open(&source)?
            .roots()?
            .into_iter()
            .find(|r| r.path() == Some(absent.clone()))
            .unwrap()
            .id;
        crate::update_excludes(&source, id, &["*.tmp".into()])?;
        let bytes = serde_json::to_vec(&Paths::capture(&source, Some(&home))?)?;
        fs::rename(&home, &moved)?;
        fs::remove_dir(&absent)?;
        for _ in 0..2 {
            let backup: Paths = serde_json::from_slice(&bytes)?;
            let project = backup.locate(&target, Some(&moved))?;
            store::egress::save_with_projects(&target, "{}", &[], Some(project))?;
        }
        let projects = Reader::open(&target)?.projects()?;
        assert_eq!(projects.items.len(), 1);
        let p = projects.current().unwrap();
        assert_eq!((p.roots.len(), p.missing.len()), (2, 1));
        let unresolved = Paths::capture(&target, Some(&moved))?;
        assert_eq!(unresolved.items[0].folders.len(), 3);
        let path = p.missing[0].path.clone();
        assert!(resolve(&target, p.id, path.clone(), Some(&absent)).is_err());
        let fixed = base.join("fixed");
        fs::create_dir(&fixed)?;
        resolve(&target, p.id, path, Some(&fixed))?;
        let reader = Reader::open(&target)?;
        let updated = reader.projects()?;
        let item = updated.current().unwrap();
        assert_eq!((item.roots.len(), item.missing.len()), (3, 0));
        assert!(reader.roots()?.iter().any(|r| r.excludes == ["*.tmp"]));
        assert!(below(&moved, "../outside").is_none());
        Ok(())
    }
}
