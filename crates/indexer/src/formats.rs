// SPDX-License-Identifier: AGPL-3.0-only
//! 每轮扫描固定一份格式映射。只接受内置目标，保留文件的原名和实际路径。
use crate::Kind;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io, path::Path};

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "BTreeMap<String, String>")]
pub struct Formats(BTreeMap<String, String>);

fn valid(ext: &str) -> bool {
    (1..=16).contains(&ext.len())
        && ext
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
}

impl TryFrom<BTreeMap<String, String>> for Formats {
    type Error = &'static str;

    fn try_from(rules: BTreeMap<String, String>) -> Result<Self, Self::Error> {
        if rules.len() > 200 {
            return Err("格式规则最多 200 条");
        }
        for (ext, target) in &rules {
            if !valid(ext) {
                return Err("扩展名须为 1 到 16 个小写英文字母、数字、短横线或下划线");
            }
            if target != "ignore" && Kind::for_extension(target).is_none() {
                return Err("请选择内置扩展名或忽略");
            }
        }
        Ok(Self(rules))
    }
}

impl Formats {
    pub fn load(data: &Path) -> io::Result<Self> {
        #[derive(Deserialize)]
        struct Settings {
            #[serde(default)]
            formats: Formats,
        }
        match fs::read(data.join("settings.json")) {
            Ok(bytes) => serde_json::from_slice::<Settings>(&bytes)
                .map(|s| s.formats)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "格式设置无效")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub(crate) fn target(&self, path: &Path) -> Option<&str> {
        if self.0.is_empty() {
            return None;
        }
        self.0
            .get(&path.extension()?.to_str()?.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn for_path(&self, path: &Path) -> Option<Kind> {
        match self.target(path) {
            Some(target) => Kind::for_extension(target),
            None => Kind::for_path(path),
        }
    }

    pub fn ignored(&self, path: &Path) -> bool {
        self.target(path) == Some("ignore")
    }

    pub fn has_rule(&self, ext: &str) -> bool {
        self.0.contains_key(ext)
    }

    /// 结果保留原扩展名用于筛选，预览按实际目标呈现。
    pub fn alias(&self, ext: &str) -> Option<&str> {
        self.0
            .get(ext)
            .map(String::as_str)
            .filter(|target| *target != "ignore")
    }

    pub(crate) fn unknown(&self, path: &Path) -> Option<String> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        (valid(&ext) && !self.has_rule(&ext)).then_some(ext)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unknown {
    pub ext: String,
    pub count: usize,
}

pub(crate) type Counts = BTreeMap<String, usize>;

fn ranked(counts: Counts) -> Vec<Unknown> {
    let mut items: Vec<_> = counts
        .into_iter()
        .map(|(ext, count)| Unknown { ext, count })
        .collect();
    items.sort_by_key(|v| std::cmp::Reverse(v.count));
    items
}

// 同属 Office 的不同目标需要指定不同的读取器，缓存也必须分开。
impl Formats {
    pub(crate) fn parser(&self, path: &Path, kind: Kind) -> std::borrow::Cow<'static, str> {
        if matches!(kind, Kind::Office | Kind::Legacy)
            && let Some(target) = self.target(path)
        {
            return format!("{}@{target}", kind.parser()).into();
        }
        kind.parser().into()
    }
}

pub(crate) type Statistics = BTreeMap<i64, Counts>;

/// 分项目累计。父目录与子目录在同一项目时，只采用子目录自己的排除规则与计数。
pub(crate) fn count_unknown(
    stats: &mut Statistics,
    projects: &store::projects::Projects,
    paths: &BTreeMap<std::path::PathBuf, i64>,
    root: i64,
    path: &Path,
    ext: String,
) {
    for project in projects.items.iter().filter(|p| p.roots.contains(&root)) {
        if path
            .ancestors()
            .skip(1)
            .find_map(|dir| paths.get(dir).filter(|id| project.roots.contains(id)))
            == Some(&root)
        {
            *stats
                .entry(project.id)
                .or_default()
                .entry(ext.clone())
                .or_default() += 1;
        }
    }
}

pub(crate) fn summarize(roots: &BTreeMap<i64, Statistics>) -> BTreeMap<i64, Vec<Unknown>> {
    let mut totals = Statistics::new();
    for stats in roots.values() {
        for (&project, counts) in stats {
            let row = totals.entry(project).or_default();
            for (ext, n) in counts {
                *row.entry(ext.clone()).or_default() += n;
            }
        }
    }
    totals
        .into_iter()
        .map(|(id, row)| (id, ranked(row)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn includes_only_unique_builtins_and_resolves_one_level() {
        let mut seen = std::collections::BTreeSet::new();
        for &(kind, exts) in crate::BUILTINS {
            for &ext in exts {
                assert!(valid(ext) && seen.insert(ext));
                assert_eq!(
                    Kind::for_path(Path::new(&format!("a.{}", ext.to_ascii_uppercase()))),
                    Some(kind)
                );
            }
        }
        assert_eq!(crate::BUILTINS.len(), Kind::ALL.len());
        let formats: Formats = serde_json::from_str(
            r#"{"txt":"ignore","nfo":"txt","xml":"html","wpt":"wps","s-1_":"pdf"}"#,
        )
        .unwrap();
        for (name, kind) in [
            ("Makefile", Some(Kind::Plain)),
            ("CMakeLists.txt", None),
            ("x.NFO", Some(Kind::Plain)),
            ("a.XML", Some(Kind::Html)),
            ("a.WPT", Some(Kind::Legacy)),
            ("a.s-1_", Some(Kind::Pdf)),
            ("a.b.txt", None),
        ] {
            assert_eq!(formats.for_path(Path::new(name)), kind);
        }
        assert_eq!(formats.for_path(Path::new("a.s-1_")).unwrap().version(), 2);
    }

    #[test]
    fn validates_names_targets_and_rule_limit() {
        for name in ["", ".log", "A", "a b", "文档", "txt/", "abcdefghijklmnopq"] {
            assert!(Formats::try_from(BTreeMap::from([(name.into(), "txt".into())])).is_err());
        }
        for target in ["", "TXT", "nfo", "plain", ".txt", "Ignore"] {
            assert!(Formats::try_from(BTreeMap::from([("nfo".into(), target.into())])).is_err());
        }
        let mut values: BTreeMap<_, _> = (0..200)
            .map(|i| (format!("{i:016}"), "txt".to_owned()))
            .collect();
        assert!(Formats::try_from(values.clone()).is_ok());
        values.insert("more".into(), "ignore".into());
        assert!(Formats::try_from(values).is_err());
    }
}
