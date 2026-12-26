// SPDX-License-Identifier: AGPL-3.0-only
//! 输出顺序由调用方的快照确定。并行提取当前批次的摘要，按原序写入临时文件。
use crate::{FileRecord, facets::local_time};
use anyhow::{Result, ensure};
use rayon::prelude::*;
use rust_xlsxwriter::Workbook;
use std::{
    collections::HashMap,
    io::{BufWriter, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(serde::Deserialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Csv,
    Xlsx,
}

pub struct Row<'a> {
    pub file: &'a FileRecord,
    pub hit: search::Hit,
    pub offline: bool,
    pub approx: bool,
}
pub struct Labels {
    pub headers: [&'static str; 12],
    pub sheets: [&'static str; 2],
    pub modes: [&'static str; 2],
    pub yes_no: [&'static str; 2],
    pub info: [&'static str; 5],
}
pub const ZH: Labels = Labels {
    headers: [
        "序号",
        "文件名",
        "完整路径",
        "项目内相对路径",
        "类型",
        "大小（字节）",
        "修改时间",
        "匹配度",
        "命中次数",
        "匹配方式",
        "是否离线",
        "首条摘录",
    ],
    sheets: ["搜索结果", "检索条件"],
    modes: ["精确", "近似"],
    yes_no: ["否", "是"],
    info: ["查询文字", "选项与筛选", "项目", "导出时间", "结果数"],
};

pub fn timestamp(ms: u64) -> String {
    let Some([y, m, d, h, min, s]) = local_time(ms) else {
        return String::new();
    };
    format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02}:{s:02}")
}
pub fn now() -> String {
    timestamp(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
    )
}

fn csv_line(out: &mut impl Write, fields: &[&str]) -> Result<()> {
    for (i, s) in fields.iter().enumerate() {
        if i > 0 {
            out.write_all(b",")?;
        }
        out.write_all(b"\"")?;
        if s.starts_with(['=', '+', '-', '@', '\t', '\r', '\n']) {
            out.write_all(b"'")?;
        }
        if s.contains('"') {
            out.write_all(s.replace('"', "\"\"").as_bytes())?;
        } else {
            out.write_all(s.as_bytes())?;
        }
        out.write_all(b"\"")?;
    }
    out.write_all(b"\r\n")?;
    Ok(())
}

pub struct Export<'a> {
    pub rows: &'a [Row<'a>],
    pub project: &'a str,
    pub text: &'a str,
    pub spec: &'a str,
    pub labels: &'a Labels,
}

impl Export<'_> {
    pub fn write(
        &self,
        path: &Path,
        format: Format,
        snippet: impl Fn(&Row) -> Result<String> + Sync,
        cancelled: impl Fn() -> bool + Sync,
        mut progress: impl FnMut(usize),
    ) -> Result<()> {
        ensure!(
            format == Format::Csv || self.rows.len() <= 1_048_575,
            "结果过多，请导出 CSV"
        );
        let tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
        let mut writer = BufWriter::new(tmp.as_file());
        let l = self.labels;
        let mut book = Workbook::new();
        let sheet = if format == Format::Xlsx {
            let sheet = book.add_worksheet_with_constant_memory()?;
            sheet
                .set_name(l.sheets[0])?
                .set_freeze_panes(1, 0)?
                .autofilter(0, 0, self.rows.len() as u32, 11)?;
            for (i, name) in l.headers.iter().enumerate() {
                sheet.set_column_width(
                    i as u16,
                    [9., 30., 55., 38., 12., 16., 22., 12., 12., 15., 12., 72.][i],
                )?;
                sheet.write_string(0, i as u16, *name)?;
            }
            Some(sheet)
        } else {
            writer.write_all(b"\xef\xbb\xbf")?;
            csv_line(&mut writer, &l.headers)?;
            None
        };
        let mut sheet = sheet;
        let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build()?;
        let mut dates = HashMap::new();
        let mut count = 0;
        for batch in self.rows.chunks(500) {
            let snippets = pool.install(|| {
                batch
                    .par_iter()
                    .map(|row| {
                        ensure!(!cancelled(), "已取消导出");
                        let raw = snippet(row)?;
                        Ok(raw
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ")
                            .chars()
                            .take(240)
                            .collect::<String>())
                    })
                    .collect::<Result<Vec<_>>>()
            })?;
            for (row, excerpt) in batch.iter().zip(snippets) {
                count += 1;
                let f = row.file;
                let date = dates
                    .entry(f.mtime / 1000)
                    .or_insert_with(|| timestamp(f.mtime));
                let fields: [&str; 12] = [
                    &count.to_string(),
                    &f.name,
                    &f.path.to_string_lossy(),
                    &f.relative,
                    &f.ext,
                    &f.size.to_string(),
                    date,
                    &format!("{:.3}", row.hit.score),
                    &row.hit.count.to_string(),
                    l.modes[row.approx as usize],
                    l.yes_no[row.offline as usize],
                    &excerpt,
                ];
                if let Some(sheet) = sheet.as_mut() {
                    for (col, value) in fields.iter().enumerate() {
                        let pos = count as u32;
                        match col {
                            0 | 5 | 8 => {
                                sheet.write_number(pos, col as u16, value.parse::<f64>()?)?;
                            }
                            7 => {
                                sheet.write_number_with_format(
                                    pos,
                                    7,
                                    value.parse::<f64>()?,
                                    &rust_xlsxwriter::Format::new().set_num_format("0.000"),
                                )?;
                            }
                            _ => {
                                sheet.write_string(pos, col as u16, *value)?;
                            }
                        }
                    }
                } else {
                    csv_line(&mut writer, &fields)?;
                }
            }
            progress(count);
        }
        ensure!(!cancelled(), "已取消导出");
        if format == Format::Xlsx {
            let info = book.add_worksheet();
            info.set_name(l.sheets[1])?
                .set_column_width(0, 24.)?
                .set_column_width(1, 80.)?;
            let mut pos = 0;
            for (key, value) in l.info.iter().zip([
                self.text,
                self.spec,
                self.project,
                &now(),
                &count.to_string(),
            ]) {
                let mut chars = value.chars().peekable();
                loop {
                    let part: String = chars.by_ref().take(16000).collect();
                    info.write_string(pos, 0, *key)?
                        .write_string(pos, 1, part)?;
                    pos += 1;
                    if chars.peek().is_none() {
                        break;
                    }
                }
            }
            book.save_to_writer(&mut writer)?;
        }
        writer.flush()?;
        drop(writer);
        tmp.as_file().sync_all()?;
        ensure!(!cancelled(), "已取消导出");
        tmp.persist(path)?;
        Ok(())
    }
}

#[test]
fn csv_escapes_formula_prefixes_and_double_quotes() {
    let mut bytes = vec![];
    csv_line(&mut bytes, &["=a", "+b", "-c", "@d", "\tx", "\ry", "a,\"b"]).unwrap();
    assert_eq!(
        String::from_utf8(bytes).unwrap(),
        "\"'=a\",\"'+b\",\"'-c\",\"'@d\",\"'\tx\",\"'\ry\",\"a,\"\"b\"\r\n"
    );
}

/// 抽取表所有单元格强制使用文本类型，文件名、字段和值均不解释为公式。
pub fn text_workbook(path: &Path, sheets: &[(&str, Vec<Vec<String>>)]) -> Result<()> {
    let tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    let mut book = Workbook::new();
    for (name, rows) in sheets {
        let sheet = book.add_worksheet();
        sheet.set_name(*name)?.set_freeze_panes(1, 1)?;
        if let Some(header) = rows.first() {
            sheet.autofilter(
                0,
                0,
                rows.len().saturating_sub(1) as u32,
                header.len().saturating_sub(1) as u16,
            )?;
            for col in 0..header.len() {
                sheet.set_column_width(col as u16, if col == 1 || col >= 4 { 38. } else { 24. })?;
            }
        }
        for (i, row) in rows.iter().enumerate() {
            for (j, text) in row.iter().enumerate() {
                sheet.write_string(i as u32, j as u16, text)?;
            }
        }
    }
    book.save_to_writer(tmp.as_file())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}
