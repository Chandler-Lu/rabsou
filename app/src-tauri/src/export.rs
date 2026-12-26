// SPDX-License-Identifier: AGPL-3.0-only
//! 导出只读取本次搜索持有的快照和最后一次排序。
use super::Session;
use indexer::export::{Export, Format, Labels, Row};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

impl Session {
    pub fn export_title(&self, id: u64, format: Format) -> Result<String, &'static str> {
        let active = self.current(id)?;

        if format == Format::Xlsx
            && let (Some(hits), Some(extra)) = (active.hits.get(), active.approximate.get())
            && hits.len() + extra.len() > 1_048_575
        {
            return Err("结果过多，请导出 CSV");
        }
        Ok(active
            .spec
            .get()
            .ok_or("搜索尚未完成")?
            .text
            .chars()
            .filter(|c| !c.is_control() && !r#"\/:*?"<>|"#.contains(*c))
            .take(20)
            .collect())
    }

    pub fn export(
        &self,
        id: u64,
        path: &Path,
        format: Format,
        labels: &Labels,
        stop: &AtomicBool,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<usize, &'static str> {
        self.export_title(id, format)?;
        let active = self.current(id)?;
        let spec = active.spec.get().ok_or("搜索尚未完成")?;
        let query = active.query.get().ok_or("搜索尚未完成")?;
        // 对话框可在首屏排定后打开。后台写出完整查询，等待期间可取消。
        while active.hits.get().is_none() || active.approximate.get().is_none() {
            if active.cancelled() || stop.load(Ordering::Relaxed) {
                return Err("已取消导出");
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        self.export_title(id, format)?;
        let order = *active.order.lock().unwrap();
        let sorted = self
            .files
            .sorted(active.hits.get().ok_or("搜索尚未完成")?, order)
            .map_err(|_| "文件清单已更新")?;
        let extra = self
            .files
            .sorted(active.approximate.get().ok_or("搜索尚未完成")?, order)
            .map_err(|_| "文件清单已更新")?;
        let count = sorted.len();
        let files = sorted
            .iter()
            .chain(&extra)
            .map(|hit| self.files.get(hit.id).ok_or("文件清单已更新"))
            .collect::<Result<Vec<_>, _>>()?;
        let rows: Vec<_> = files
            .iter()
            .zip(sorted.into_iter().chain(extra))
            .enumerate()
            .map(|(i, (file, hit))| Row {
                file,
                hit,
                offline: self.offline(file),
                approx: i >= count,
            })
            .collect();
        let project = self
            .status
            .projects
            .iter()
            .find(|p| Some(p.id) == self.status.project_id)
            .map_or("", |p| p.name.as_str());
        let job = Export {
            rows: &rows,
            project,
            text: &spec.text,
            spec: &serde_json::to_string(spec).map_err(|_| "无法导出结果")?,
            labels,
        };
        let cancelled = || active.cancelled() || stop.load(Ordering::Relaxed);
        job.write(
            path,
            format,
            |row| {
                let query = if row.approx {
                    active.relaxed.get().unwrap_or(query)
                } else {
                    query
                };
                Ok(
                    if row.hit.count > 0
                        && let Some(text) = row.file.text_id
                    {
                        self.engine.snippet(query, text)?.text
                    } else {
                        query.name_snippet(&row.file.name).text
                    },
                )
            },
            cancelled,
            |n| progress(n, rows.len()),
        )
        .map_err(|_| {
            if cancelled() {
                "已取消导出"
            } else {
                "无法导出结果"
            }
        })?;
        Ok(rows.len())
    }
}
