// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use image::{ImageFormat, imageops::FilterType};
use indexer::{Failure, PageRenderer, PageRequest};
use std::{collections::VecDeque, io::Cursor};

const MISSING: &str = "未找到同目录的兔搜主程序，请安装完整的兔搜。";
const RENDER: &str = "无法渲染 PDF 页面。";
const UPDATED: &str = "原文件已更新，请等待索引完成后重新搜索。";

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    source_id: String,
    page: u32,
    width: Option<u32>,
}

#[derive(Clone)]
pub struct Page {
    pub relative: String,
    pub number: u32,
    pub count: u32,
    pub png: Vec<u8>,
}

type Key = ([u8; 32], u32, u32);
#[derive(Default)]
pub(super) struct Cache {
    entries: VecDeque<(Key, Page)>,
    renderer: Option<PageRenderer>,
}

impl Library {
    pub fn page(&self, args: Value) -> Result<Page> {
        let (db, scope) = self.authorized()?;
        let args: Request = serde_json::from_value(args).map_err(|_| "请检查页图参数。")?;
        let width = args.width.unwrap_or(1200);
        if args.page == 0 || !(1..=2000).contains(&width) || args.source_id.len() > 100 {
            return Err("页码从 1 开始，宽度为 1 至 2000 像素。");
        }
        let (id, source) = resolve(&db, &scope, &args.source_id)?;
        let files = indexer::files(&db).map_err(|_| INDEX)?;
        let file = indexer::find_file(&files, id).ok_or(STALE)?;
        if !file.ext.eq_ignore_ascii_case("pdf") {
            return Err("只支持 PDF");
        }
        let hash = db.content_hash(source.text_id).map_err(|_| INDEX)?;
        let key = (hash, args.page, width);
        let exe = std::env::current_exe()
            .map_err(|_| MISSING)?
            .with_file_name(format!("rabsou{}", std::env::consts::EXE_SUFFIX));
        if !exe.is_file() {
            return Err(MISSING);
        }
        let mut cache = self.pages.lock().map_err(|_| RENDER)?;
        check(file)?;
        let page = if let Some(i) = cache.entries.iter().position(|(k, _)| *k == key) {
            if !file.matches_content(&exe, hash) {
                return Err(UPDATED);
            }
            let mut page = cache.entries.remove(i).unwrap().1;
            page.relative = source.relative;
            page
        } else {
            let renderer = cache
                .renderer
                .get_or_insert_with(|| PageRenderer::with_program(exe.clone()));
            let mut scale = (width as f32 / 600.).clamp(0.25, 4.);
            let mut target = width;
            loop {
                let page = if let Some(member) = &file.member {
                    member.pdf_with(&exe, hash, args.page - 1, scale)
                } else {
                    renderer.render(&PageRequest {
                        path: file.path.clone(),
                        hash: Some(hash),
                        page: args.page - 1,
                        scale,
                        picture: None,
                        target: None,
                    })
                }
                .map_err(|e| match e {
                    Failure::Io => UPDATED,
                    Failure::Empty => "页码超出 PDF 范围。",
                    _ => RENDER,
                })?;
                let bitmap = image::load_from_memory_with_format(&page.webp, ImageFormat::WebP)
                    .map_err(|_| RENDER)?;
                let output = if bitmap.width() == target {
                    bitmap
                } else {
                    bitmap.resize(target, 4000, FilterType::Triangle)
                };
                let mut data = Cursor::new(Vec::new());
                output
                    .write_to(&mut data, ImageFormat::Png)
                    .map_err(|_| RENDER)?;
                let png = data.into_inner();
                if png.len() <= 2 * 1024 * 1024 {
                    break Page {
                        relative: source.relative,
                        number: args.page,
                        count: page.count,
                        png,
                    };
                }
                if target < 2 {
                    return Err(RENDER);
                }
                scale = (scale * 0.75).max(0.25);
                target = target * 3 / 4;
            }
        };
        check(file)?;
        let (fresh, again) = self.authorized()?;
        if scope != again || resolve(&fresh, &again, &args.source_id)?.1.relative != page.relative {
            return Err(STALE);
        }
        cache.entries.push_front((key, page.clone()));
        cache.entries.truncate(8);
        Ok(page)
    }
}

fn check(file: &indexer::FileRecord) -> Result<()> {
    if !file.available() {
        return Err("原文件离线。");
    }
    let meta = file.disk_path().symlink_metadata().map_err(|_| UPDATED)?;
    let (size, mtime) = file
        .member
        .as_ref()
        .map_or((file.size, file.mtime), |m| (m.size, m.mtime));
    if !meta.is_file()
        || size != meta.len()
        || meta
            .modified()
            .map_err(|_| UPDATED)?
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            != mtime as u128
    {
        return Err(UPDATED);
    }
    Ok(())
}
