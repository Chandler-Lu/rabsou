// SPDX-License-Identifier: AGPL-3.0-only
//! 按扫描、解析、筛选、核对的顺序定位漏搜原因。可导出字段在独立类型中逐项列出。
use super::{SearchSpec, Session};
use indexer::Kind;
use serde::Serialize;
use std::{path::Path, sync::Arc, time::UNIX_EPOCH};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnosis {
    pub id: u64,
    pub code: String,
    pub root_id: Option<i64>,
    pub file_id: Option<i64>,
    pub rule: Option<String>,
    pub limit: Option<String>,
    pub suggestion: Option<SearchSpec>,
    pub report: Report,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    models: Option<Vec<ModelHealth>>,
    app: &'static str,
    os: String,
    ext: String,
    size: u64,
    parser: Option<&'static str>,
    parser_version: Option<u32>,
    status: Option<String>,
    legacy_index: bool,
    flags: Vec<&'static str>,
    steps: Vec<String>,
    query: Vec<Shape>,
}

// 报告可分享，只保留已选模型的枚举值，名称、摘要、路径和提示原文留在本机。
#[derive(Serialize)]
struct ModelHealth {
    kind: local_models::Kind,
    source: local_models::Source,
    state: local_models::State,
}

fn health(status: local_models::Status) -> Vec<ModelHealth> {
    status
        .models
        .into_iter()
        .filter(|m| match m.kind {
            local_models::Kind::Ocr => m.id == status.ocr,
            local_models::Kind::Embedding => Some(&m.id) == status.embedding.as_ref(),
        })
        .map(|m| ModelHealth {
            kind: m.kind,
            source: m.source,
            state: m.state,
        })
        .collect()
}

#[derive(Serialize)]
struct Shape {
    groups: usize,
    terms: Vec<search::TermShape>,
    regex: bool,
    word: bool,
    case: bool,
    name_only: bool,
    approximate: bool,
    synonyms: bool,
}

impl Diagnosis {
    pub fn include_models(&mut self, status: local_models::Status) {
        self.report.models = Some(health(status))
    }

    fn finish(mut self, code: &str) -> Self {
        self.code = code.to_owned();
        self.report.steps.push(self.code.clone());
        self
    }
    fn ok(&mut self) {
        self.report.steps.push("ok".into());
    }
}

fn parse_state(status: &str, failure: Option<indexer::Failure>) -> Option<String> {
    match status {
        "pending" | "parsing" => Some("pending".into()),
        "skipped" => Some("deferred".into()),
        "failed" => Some(format!(
            "failed:{}",
            serde_json::to_value(failure.unwrap_or(indexer::Failure::Io))
                .unwrap()
                .as_str()
                .unwrap()
        )),
        _ => None,
    }
}

fn flags(bits: u32) -> Vec<&'static str> {
    ["truncated", "pending_ocr", "garbled", "low_confidence"]
        .into_iter()
        .enumerate()
        .filter_map(|(i, key)| (bits & (1 << i) != 0).then_some(key))
        .collect()
}

fn relax(spec: &SearchSpec, code: &str) -> SearchSpec {
    let mut next = spec.clone();
    for layer in &mut next.within {
        update(layer, code);
    }
    update(&mut next, code);
    next
}
fn update(s: &mut SearchSpec, code: &str) {
    match code {
        "case" => s.case_sensitive = false,
        "whole_word" => s.word = false,
        "excluded_term" if !s.regex => s.text = search::without_exclusions(&s.text),
        "cross_line" if s.regex => s.text = format!("(?s){}", s.text),
        "typo" if !s.regex => s.approximate = true,
        _ => {}
    }
}

fn explain(
    spec: &SearchSpec,
    name: &str,
    body: &str,
    distance: usize,
    dict: &search::Dictionary,
) -> (&'static str, Option<SearchSpec>) {
    for code in [
        "case",
        "whole_word",
        "excluded_term",
        "line_break",
        "cross_line",
        "typo",
    ] {
        let candidate = relax(spec, code);
        let grid = Arc::new(search::Lattice);
        let Ok(q) = candidate.compile_layers(distance, dict, (code == "typo").then_some(&grid))
        else {
            continue;
        };
        if code == "line_break" {
            if spec.regex {
                continue;
            }
            // 英文单词在行尾被截断时，插入空格仍会拆开单词。只对单词查询再核对无空格拼接。
            if body.contains('\n')
                && (q.matches_file(name, Some(&body.replace('\n', " ")))
                    || (candidate.within.is_empty()
                        && search::cross_line_pattern(&candidate.text).is_some()
                        && q.matches_file(name, Some(&body.replace('\n', "")))))
            {
                let mut suggestion = candidate;
                if suggestion.within.is_empty()
                    && !suggestion.regex
                    && let Some(pattern) = search::cross_line_pattern(&suggestion.text)
                {
                    suggestion.text = pattern;
                    suggestion.regex = true;
                    if suggestion
                        .compile()
                        .is_ok_and(|q| q.matches_file(name, Some(body)))
                    {
                        return (code, Some(suggestion));
                    }
                }
                return (code, None);
            }
        } else if q.matches_file(name, Some(body)) {
            return (code, Some(candidate));
        }
    }
    ("not_in_text", None)
}

fn verified_code(candidate: bool, in_results: Option<bool>) -> &'static str {
    if !candidate {
        "index_stale"
    } else if in_results == Some(false) {
        "engine_bug"
    } else {
        "matched"
    }
}

impl Session {
    pub fn extracted(
        &self,
        generation: u64,
        file_id: i64,
        offset: usize,
    ) -> Result<(String, Option<usize>), &'static str> {
        if generation != self.status.generation {
            return Err("文件清单已更新");
        }
        let id = self
            .files
            .get(file_id)
            .and_then(|f| f.text_id)
            .ok_or("无法读取预览")?;
        let raw = self
            .engine
            .diagnostic_body(id)
            .map_err(|_| "无法读取预览")?;
        let rest = raw.get(offset..).ok_or("无法读取预览")?;
        let part: String = rest.chars().take(32768).collect();
        let next = offset + part.len();
        Ok((part, (next < raw.len()).then_some(next)))
    }

    pub fn diagnose(
        &self,
        generation: u64,
        path: &Path,
        spec: &SearchSpec,
        distance: usize,
        dict: &search::Dictionary,
        os: String,
    ) -> Result<Diagnosis, &'static str> {
        if generation != self.status.generation {
            return Err("文件清单已更新");
        }
        let query = spec.compile_configured(distance, dict)?;
        let shape = spec
            .within
            .iter()
            .chain(std::iter::once(spec))
            .map(|s| {
                let (groups, terms) = search::shape(&s.text, s.regex);
                Shape {
                    groups,
                    terms,
                    regex: s.regex,
                    word: s.word,
                    case: s.case_sensitive,
                    name_only: s.name_only,
                    approximate: s.approximate,
                    synonyms: s.synonyms,
                }
            })
            .collect();
        let path = std::path::absolute(path).map_err(|_| "原文件不可用")?;
        // 尚未扫描或已被移走的文件可能不存在，仍需解析父级卷的实际路径。
        let path = path
            .ancestors()
            .find_map(|parent| {
                let actual = parent.canonicalize().ok()?;
                let tail = path.strip_prefix(parent).ok()?;
                Some(if tail.as_os_str().is_empty() {
                    actual
                } else {
                    actual.join(tail)
                })
            })
            .unwrap_or(path);
        let kind = self.formats.for_path(&path);
        let meta = path.metadata().ok();
        let mut d = Diagnosis {
            id: 0,
            code: String::new(),
            root_id: None,
            file_id: None,
            rule: None,
            limit: None,
            suggestion: None,
            report: Report {
                models: None,
                app: env!("CARGO_PKG_VERSION"),
                os,
                ext: kind
                    .and_then(|_| path.extension()?.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase(),
                size: meta.as_ref().map_or(0, |m| m.len()),
                parser: kind.map(Kind::parser),
                parser_version: kind.map(Kind::version),
                status: None,
                legacy_index: self.engine.uses_legacy_index(),
                flags: vec![],
                steps: vec![],
                query: shape,
            },
        };
        let Some((root, relative)) = self
            .status
            .roots
            .iter()
            .filter_map(|r| {
                let base = Path::new(&r.path);
                let canonical = base.canonicalize().unwrap_or_else(|_| base.into());
                let rest = path.strip_prefix(canonical).ok()?;
                Some((r, rest))
            })
            .min_by_key(|(_, p)| p.components().count())
        else {
            return Ok(d.finish("outside_project"));
        };
        d.root_id = Some(root.id);
        d.ok();
        if let Some(rule) = indexer::exclusion(relative, &root.excludes) {
            let code = if rule.is_empty() {
                "excluded_builtin"
            } else {
                d.rule = Some(rule);
                "excluded_rule"
            };
            return Ok(d.finish(code));
        }
        d.ok();
        if self.formats.ignored(&path) {
            return Ok(d.finish("ignored_ext"));
        }
        if !root.archives
            && (kind == Some(Kind::Archive)
                || path
                    .ancestors()
                    .skip(1)
                    .take_while(|p| p.starts_with(Path::new(&root.path)))
                    .any(|p| self.formats.for_path(p) == Some(Kind::Archive) && p.is_file()))
        {
            return Ok(d.finish("archives_off"));
        }
        if kind.is_none() {
            return Ok(d.finish("unsupported_format"));
        }
        d.ok();
        let Some(file) = self
            .files
            .iter()
            .filter(|f| f.root == root.id)
            .map(indexer::FileRow::record)
            .find(|f| Path::new(&f.relative) == relative)
        else {
            return Ok(d.finish("not_scanned"));
        };
        d.file_id = Some(file.id);
        d.ok();
        d.limit = self.limit_detail(&file);
        // 成员路径是虚拟路径。核对磁盘上的最外层包，报告仍使用成员大小。
        let (meta, size, expected_time) = if let Some(member) = &file.member {
            d.report.size = file.size;
            (member.outer_path.metadata().ok(), member.size, member.mtime)
        } else {
            (meta, file.size, file.mtime)
        };
        let mtime = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .map(|m| m.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64);
        if root.offline
            || !file.available()
            || meta.is_none_or(|m| m.len() != size)
            || mtime != Some(expected_time)
        {
            return Ok(d.finish("stale"));
        }
        d.ok();
        let (status, bits, version) = self
            .engine
            .file_state(file.id)
            .map_err(|_| "文件清单已更新")?;
        d.report.parser_version = version.or(d.report.parser_version);
        d.report.flags = flags(bits);
        // 文档正文已入库，内嵌图片队列与扫描 PDF 的深度解析各自推进。
        if self.recognizing_text(file.id).is_some() {
            d.report.flags.insert(0, "embedded_pending");
        }
        d.report.status = Some(status.clone());
        if let Some(code) = parse_state(&status, file.failure) {
            return Ok(d.finish(&code));
        }
        d.ok();
        if !spec
            .within
            .iter()
            .chain(std::iter::once(spec))
            .all(|layer| layer.filter.accepts(&file))
        {
            let mut suggestion = spec.clone();
            suggestion.filter = Default::default();
            for layer in &mut suggestion.within {
                layer.filter = Default::default();
            }
            d.suggestion = Some(suggestion);
            return Ok(d.finish("filtered_out"));
        }
        d.ok();
        if let Some(&code) = d.report.flags.first() {
            return Ok(d.finish(code));
        }
        d.ok();
        let Some(id) = file.text_id else {
            return Ok(d.finish("pending"));
        };
        let body = self
            .engine
            .diagnostic_body(id)
            .map_err(|_| "无法读取预览")?;
        if !query.matches_file(&file.name, Some(&body)) {
            let (code, suggestion) = explain(spec, &file.name, &body, distance, dict);
            d.suggestion = suggestion;
            return Ok(d.finish(code));
        }
        let active = self
            .active
            .lock()
            .unwrap()
            .as_ref()
            .filter(|a| {
                !a.cancelled()
                    && a.spec.get().is_some_and(|s| {
                        serde_json::to_value(s).ok() == serde_json::to_value(spec).ok()
                    })
            })
            .cloned();
        if active.as_ref().is_some_and(|a| a.hits.get().is_none()) {
            return Ok(d.finish("counting"));
        }
        let in_results = active
            .as_ref()
            .and_then(|a| a.hits.get())
            .map(|v| v.iter().any(|h| h.id == file.id));
        let candidate = self
            .engine
            .file_candidate(&query, &file.name, id)
            .map_err(|_| "文件清单已更新")?;
        Ok(d.finish(verified_code(candidate, in_results)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_health_excludes_names_ids_and_paths() {
        let temp = tempfile::tempdir().unwrap();
        let mut status = local_models::status(temp.path()).unwrap();
        let custom = status
            .models
            .iter_mut()
            .find(|m| m.kind == local_models::Kind::Embedding)
            .unwrap();
        custom.name = "合成路径/内部模型".into();
        custom.id = "custom-private".into();
        custom.source = local_models::Source::Path;
        custom.state = local_models::State::Unreachable;
        status.embedding = Some(custom.id.clone());
        let report = serde_json::to_value(health(status)).unwrap();
        assert_eq!(report.as_array().unwrap().len(), 2);
        assert_eq!(
            report[1],
            serde_json::json!({"kind":"embedding","source":"path","state":"unreachable"})
        );
        assert!(!report.to_string().contains("private"));
    }
    #[test]
    fn ordered_relaxations() {
        assert_eq!(verified_code(false, Some(false)), "index_stale");
        assert_eq!(verified_code(true, Some(false)), "engine_bug");
        assert_eq!(verified_code(true, None), "matched");
        for (input, body, expected) in [
            ("ABC", "abc", "case"),
            ("abc", "abcde", "whole_word"),
            ("甲 -乙", "甲乙", "excluded_term"),
            ("测试", "测\n试", "line_break"),
            ("battery", "bat\ntery", "line_break"),
            ("甲.*乙", "甲\n乙", "cross_line"),
            ("battery", "battrey", "typo"),
            ("苹果", "香蕉", "not_in_text"),
        ] {
            let spec = SearchSpec {
                text: input.into(),
                regex: expected == "cross_line",
                case_sensitive: expected == "case",
                word: expected == "whole_word",
                ..Default::default()
            };
            let (code, next) = explain(&spec, "x", body, 10, &Default::default());
            assert_eq!(code, expected);
            if let Some(next) = next {
                let grid = Arc::default();
                assert!(
                    next.compile_layers(10, &Default::default(), Some(&grid))
                        .unwrap()
                        .matches_file("x", Some(body))
                );
            }
        }
        for (status, code) in [
            ("parsing", "pending"),
            ("pending", "pending"),
            ("skipped", "deferred"),
        ] {
            assert_eq!(parse_state(status, None).as_deref(), Some(code));
        }
        assert_eq!(
            flags(15),
            ["truncated", "pending_ocr", "garbled", "low_confidence"]
        );
    }
}
