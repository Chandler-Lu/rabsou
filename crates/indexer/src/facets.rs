// SPDX-License-Identifier: AGPL-3.0-only
//! 只累加已经核对并发送的文件，各批次和最终输出共用一份计数。
use crate::{FileFilter, FileRecord};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Serialize, Clone, Default, Debug)]
pub struct Bucket {
    pub key: String,
    pub label: String,
    pub count: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Bucket>,
}

#[derive(Serialize, Default)]
pub struct Facets {
    pub types: Vec<Bucket>,
    pub folders: Vec<Bucket>,
    pub years: Vec<Bucket>,
    pub approx: usize,
}

pub fn local_time(millis: u64) -> Option<[i32; 6]> {
    let seconds = libc::time_t::try_from(millis / 1000).ok()?;
    let mut out = std::mem::MaybeUninit::<libc::tm>::uninit();
    // 平台函数将完整的本地时间写入调用方独占的缓冲区，失败时不读取它。
    unsafe {
        #[cfg(unix)]
        if libc::localtime_r(&seconds, out.as_mut_ptr()).is_null() {
            return None;
        }
        #[cfg(windows)]
        if libc::localtime_s(out.as_mut_ptr(), &seconds) != 0 {
            return None;
        }
        let t = out.assume_init();
        Some([
            t.tm_year + 1900,
            t.tm_mon + 1,
            t.tm_mday,
            t.tm_hour,
            t.tm_min,
            t.tm_sec,
        ])
    }
}

// 每个本地年份只调用一次系统的时间转换，夏令时由系统处理。
fn year_start(year: i32) -> u64 {
    midnight(year, 1, 1).unwrap_or(0).max(0) as u64
}

/// 按本机时区独立换算相邻两个午夜，覆盖夏令时切换日。
pub fn midnight(year: i32, month: i32, day: i32) -> Option<i64> {
    #[cfg(windows)]
    unsafe extern "C" {
        fn _mktime64(tm: *mut libc::tm) -> i64;
    }
    // tm 的各字段为整数或指针，零值有效。mktime 会写回完整日历信息。
    unsafe {
        let mut t: libc::tm = std::mem::zeroed();
        t.tm_year = year - 1900;
        t.tm_mon = month - 1;
        t.tm_mday = day;
        t.tm_isdst = -1;
        #[cfg(windows)]
        let secs = _mktime64(&mut t);
        #[cfg(unix)]
        let secs = libc::mktime(&mut t);
        (secs != -1).then_some(secs.checked_mul(1000)?)
    }
}

fn category(ext: &str) -> &'static str {
    match ext {
        "pdf" => "pdf",
        "doc" | "docx" | "docm" | "dotx" | "dotm" | "wps" | "wpt" | "rtf" | "odt" | "ott"
        | "pages" => "word",
        "xls" | "xlsx" | "xlsm" | "xltx" | "xltm" | "xlsb" | "et" | "ett" | "csv" | "ods"
        | "ots" | "numbers" => "excel",
        "ppt" | "pptx" | "pptm" | "potx" | "potm" | "ppsx" | "ppsm" | "dps" | "dpt" | "odp"
        | "otp" | "key" => "powerpoint",
        "html" | "xhtml" | "htm" | "eml" | "epub" | "mht" | "mhtml" | "msg" => "web",
        "png" | "jpg" | "jpeg" | "tif" | "tiff" | "webp" | "bmp" | "gif" | "heic" | "heif"
        | "hif" => "image",
        "ofd" => "ofd",
        "" => "text",
        _ if matches!(
            extract::Kind::for_path(std::path::Path::new(&format!("file.{ext}"))),
            Some(extract::Kind::Plain)
        ) =>
        {
            "text"
        }
        _ => "other",
    }
}

fn bucket(key: String, count: usize) -> Bucket {
    Bucket {
        label: key.clone(),
        key,
        count,
        children: vec![],
    }
}
fn top(mut rows: Vec<Bucket>, year: bool) -> Vec<Bucket> {
    if year {
        rows.sort_unstable_by(|a, b| b.key.cmp(&a.key));
    } else {
        rows.sort_unstable_by(|a, b| b.count.cmp(&a.count).then(a.key.cmp(&b.key)));
    }
    if rows.len() > 50 {
        let count = rows.drain(49..).map(|b| b.count).sum();
        rows.push(bucket("*".into(), count));
    }
    rows
}

#[derive(Default)]
pub struct Distribution {
    exts: HashMap<String, usize>,
    folders: HashMap<(i64, String), usize>,
    years: HashMap<i32, usize>,
    calendar: Vec<(std::ops::Range<u64>, i32)>,
    roots: HashMap<i64, String>,
    scope: HashMap<i64, Vec<String>>,
}

impl Distribution {
    pub fn new<'a>(
        filters: impl Iterator<Item = &'a FileFilter>,
        roots: impl Iterator<Item = (i64, String)>,
    ) -> Self {
        let mut counts = Self {
            roots: roots.collect(),
            ..Self::default()
        };
        for filter in filters {
            for &id in &filter.root_ids {
                counts.scope.entry(id).or_default();
            }
            for f in &filter.folders {
                counts
                    .scope
                    .entry(f.root_id)
                    .or_default()
                    .push(f.prefix.clone());
            }
        }
        counts
    }

    pub fn add(&mut self, f: &FileRecord) {
        *self.exts.entry(f.ext.to_ascii_lowercase()).or_default() += 1;
        let year = self
            .calendar
            .iter()
            .find(|(span, _)| span.contains(&f.mtime))
            .map(|(_, y)| *y);
        if let Some(year) = year.or_else(|| {
            let [year, ..] = local_time(f.mtime)?;
            self.calendar
                .push((year_start(year)..year_start(year + 1), year));
            Some(year)
        }) {
            *self.years.entry(year).or_default() += 1;
        }
        let prefix = if let Some(choices) = self.scope.get(&f.root) {
            let parent = choices
                .iter()
                .filter(|p| {
                    f.relative
                        .strip_prefix(p.as_str())
                        .is_some_and(|s| s.starts_with('/'))
                })
                .map(|p| p.len() + 1)
                .max()
                .unwrap_or(0);
            let Some((child, _)) = f.relative[parent..].split_once('/') else {
                return;
            };
            &f.relative[..parent + child.len()]
        } else {
            ""
        };
        *self.folders.entry((f.root, prefix.to_owned())).or_default() += 1;
    }

    pub fn snapshot(&self) -> Facets {
        let mut types = HashMap::new();
        for (ext, &count) in &self.exts {
            let key = category(ext);
            let group = types.entry(key).or_insert_with(|| bucket(key.into(), 0));
            group.count += count;
            group.children.push(bucket(ext.clone(), count));
        }
        let types = types
            .into_values()
            .map(|mut group| {
                group.children = top(group.children, false);
                group
            })
            .collect();
        let folders = self
            .folders
            .iter()
            .map(|((id, prefix), &count)| {
                let label = if prefix.is_empty() {
                    self.roots
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| id.to_string())
                } else {
                    prefix.rsplit('/').next().unwrap_or_default().into()
                };
                Bucket {
                    key: format!("{id}/{prefix}"),
                    label,
                    count,
                    children: vec![],
                }
            })
            .collect();
        Facets {
            types: top(types, false),
            folders: top(folders, false),
            years: top(
                self.years
                    .iter()
                    .map(|(y, n)| bucket(y.to_string(), *n))
                    .collect(),
                true,
            ),
            approx: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FolderScope;

    #[test]
    fn office_variants_keep_their_family_and_parser() {
        for (family, extensions) in [
            ("word", "docm dotx dotm wpt"),
            ("excel", "xlsm xltx xltm xlsb ett"),
            ("powerpoint", "pptm potx potm ppsx ppsm dpt"),
        ] {
            for ext in extensions.split_whitespace() {
                let path = std::path::PathBuf::from(format!("test.{}", ext.to_ascii_uppercase()));
                let kind = extract::Kind::for_path(&path).unwrap();
                assert_eq!(category(ext), family);
                assert_eq!(
                    kind.parser(),
                    if matches!(ext, "wpt" | "ett" | "dpt") {
                        "legacy"
                    } else {
                        "office"
                    }
                );
            }
        }
    }

    #[test]
    fn local_year_boundaries() {
        for year in [2000, 2024, 2027] {
            let start = year_start(year);
            assert_eq!(local_time(start).unwrap()[0], year);
            assert_eq!(local_time(start - 1).unwrap()[0], year - 1);
        }
    }

    #[test]
    fn buckets_match_filters_and_folder_boundaries() {
        let files: Vec<_> = (0..10000)
            .map(|i| FileRecord {
                member: None,
                id: i,
                root: i % 3 + 1,
                name: "x".into(),
                path: Default::default(),
                relative: format!("组{}/子{}/x", i % 13, i % 4),
                ext: [
                    "PDF", "wps", "csv", "dps", "py", "html", "jpg", "ofd", "unknown",
                ][i as usize % 9]
                    .into(),
                size: 1,
                mtime: 1700000000000 + i as u64 * 1000,
                text_id: None,
                external: None,
                failure: None,
                partial: false,
            })
            .collect();
        // 取可重复的随机命中集合，重新套用每个桶的实际筛选条件。
        let mut seed = 20270131u64;
        for _ in 0..16 {
            let mut counts = Distribution::default();
            let sample: Vec<_> = files
                .iter()
                .filter(|_| {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    seed >> 61 == 0
                })
                .collect();
            for file in &sample {
                counts.add(file);
            }
            let view = counts.snapshot();
            let verify = |filter: FileFilter, count| {
                assert_eq!(sample.iter().filter(|f| filter.accepts(f)).count(), count)
            };
            for row in view.types {
                for child in &row.children {
                    verify(
                        FileFilter {
                            exts: vec![child.key.clone()],
                            ..Default::default()
                        },
                        child.count,
                    );
                }
                verify(
                    FileFilter {
                        exts: row.children.into_iter().map(|b| b.key).collect(),
                        ..Default::default()
                    },
                    row.count,
                );
            }
            for row in view.folders {
                let id = row.key.split_once('/').unwrap().0.parse().unwrap();
                verify(
                    FileFilter {
                        root_ids: vec![id],
                        ..Default::default()
                    },
                    row.count,
                );
            }
            for row in view.years {
                let year = row.key.parse().unwrap();
                verify(
                    FileFilter {
                        mtime_from: Some(year_start(year) as i64),
                        mtime_to: Some(year_start(year + 1) as i64 - 1),
                        ..Default::default()
                    },
                    row.count,
                );
            }
        }
        let mut counts = Distribution::default();
        let start = std::time::Instant::now();
        for file in files.iter().cycle().take(100000) {
            counts.add(file);
        }
        let view = counts.snapshot();
        println!("十倍分布=100000 耗时={}ms", start.elapsed().as_millis());
        assert_eq!(view.types.len(), 9);
        assert_eq!(view.years[0].count, 100000);
        for group in view.types {
            let filter = FileFilter {
                exts: group.children.into_iter().map(|b| b.key).collect(),
                ..Default::default()
            };
            assert_eq!(group.count, filter.select(&files).len() * 10);
        }
        let mut filter = FileFilter {
            root_ids: vec![1],
            ..Default::default()
        };
        let mut counts = Distribution::new(std::iter::once(&filter), std::iter::empty());
        for f in files.iter().filter(|f| filter.accepts(f)) {
            counts.add(f);
        }
        for folder in counts.snapshot().folders {
            filter.folders = vec![FolderScope {
                root_id: 1,
                prefix: folder.label,
            }];
            assert_eq!(folder.count, filter.select(&files).len());
        }
        filter.root_ids = vec![2];
        assert!(filter.select(&files).is_empty());
    }
}
