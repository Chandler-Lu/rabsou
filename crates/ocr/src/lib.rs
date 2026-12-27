// SPDX-License-Identifier: AGPL-3.0-only
//! 本地文字识别和规范文本合并。
mod custom;
pub mod models;
pub mod onnx;
use models::Model;
use oar_ocr::oarocr::{OAROCR, OAROCRBuilder};
use std::{path::Path, sync::OnceLock};
use text::OcrLine;

impl Model {
    pub fn engine(self) -> &'static str {
        match self {
            Self::Medium => "ppocrv6-medium",
            Self::Small => "ppocrv6-small",
        }
    }
}

fn runtime() -> bool {
    static INIT: OnceLock<bool> = OnceLock::new();
    *INIT.get_or_init(|| {
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let name = if cfg!(target_os = "macos") {
            "libonnxruntime.dylib"
        } else {
            "onnxruntime.dll"
        };
        let mut path = exe.with_file_name(name);
        if !path.is_file()
            && cfg!(target_os = "macos")
            && let Some(dir) = exe.parent().and_then(Path::parent)
        {
            path = dir.join("Resources").join(name);
        }
        if !path.is_file() {
            return false;
        }
        let Ok(builder) = ort::init_from(path) else {
            return false;
        };
        let Ok(env) = builder.with_telemetry(false).build() else {
            return false;
        };
        env.set_log_level(ort::logging::LogLevel::Error);
        oar_ocr::core::inference::set_ort_environment(env).is_ok()
    })
}

pub use image::RgbImage;
pub struct Recognizer(OAROCR);

pub fn decode_webp(webp: &[u8]) -> models::Result<RgbImage> {
    image::load_from_memory_with_format(webp, image::ImageFormat::WebP)
        .map(|image| image.into_rgb8())
        .map_err(|_| "无法读取识别图像")
}

fn configure(builder: OAROCRBuilder, threads: Option<usize>) -> OAROCRBuilder {
    use oar_ocr::core::config::OrtSessionConfig;
    match threads {
        None => builder,
        Some(n) => builder.ort_session(
            OrtSessionConfig::new()
                .with_intra_threads(n)
                .with_inter_threads(1),
        ),
    }
}

impl Recognizer {
    pub fn open(data: &Path, model: Model) -> models::Result<Self> {
        Self::open_with_threads(data, model, None)
    }

    pub fn open_with_threads(
        data: &Path,
        model: Model,
        threads: Option<usize>,
    ) -> models::Result<Self> {
        let [det, rec, dict] = model.verified(data).ok_or("缺少可用的本地模型")?;
        if !runtime() {
            return Err("未能加载本地识别运行库");
        }
        configure(OAROCRBuilder::new(det, rec, dict), threads)
            .build()
            .map(Self)
            .map_err(|_| "创建本地识别任务失败")
    }

    /// 输入只来自解析子进程渲染的有界页面。
    pub fn page(&self, webp: &[u8]) -> models::Result<Vec<OcrLine>> {
        self.rgb(decode_webp(webp)?)
    }

    pub fn rgb(&self, image: RgbImage) -> models::Result<Vec<OcrLine>> {
        let (width, height) = (image.width() as f32, image.height() as f32);
        let result = self
            .0
            .predict(vec![image])
            .map_err(|_| "识别失败")?
            .pop()
            .ok_or("没有识别结果")?;
        let mut lines = Vec::new();
        for region in result.text_regions {
            let b = region.bounding_box;
            let Some(raw) = region.text else { continue };
            let text = raw.trim().to_string();
            let rect = [
                b.x_min() / width,
                b.y_min() / height,
                b.x_max() / width,
                b.y_max() / height,
            ]
            .map(|x| x.clamp(0., 1.));
            let conf = region.confidence.unwrap_or(0.).clamp(0., 1.);
            if !text.is_empty() && rect[0] < rect[2] && rect[1] < rect[3] && conf.is_finite() {
                lines.push(OcrLine { text, rect, conf });
            }
        }
        Ok(lines)
    }
}

/// 保留有文字层的页面和批注，按页序插入识别结果。
pub fn merge(original: &mut text::CanonicalText, ocr: text::CanonicalText, replace: &[bool]) {
    use text::{Loc, TextBuilder};
    if ocr.text.is_empty() {
        return;
    }
    if original.text.is_empty() {
        *original = ocr;
        return;
    }
    let mut out = TextBuilder::default();
    let mut current = None;
    let mut cursor = 0;
    let append = |out: &mut TextBuilder, loc: Loc, s: &str| {
        for (i, part) in s.split('\n').enumerate() {
            if i > 0 {
                out.boundary();
            }
            out.push(loc, part);
        }
    };
    let add_pages = |out: &mut TextBuilder, cursor: &mut usize, until: u32| {
        if *cursor == ocr.spans.len() {
            return;
        }
        let start = *cursor;
        while let Some(span) = ocr.spans.get(*cursor) {
            if matches!(span.loc,Loc::Ocr{page,..} if page>until) {
                break;
            }
            *cursor += 1;
        }
        if *cursor > start {
            out.boundary();
            for i in start..*cursor {
                let s = ocr.spans[i];
                let end = ocr
                    .spans
                    .get(i + 1)
                    .map_or(ocr.text.len(), |n| n.start as usize);
                append(out, s.loc, &ocr.text[s.start as usize..end]);
            }
            out.boundary();
        }
    };
    for (i, s) in original.spans.iter().enumerate() {
        if let Loc::Pdf { page, .. } = s.loc {
            if current != Some(page) {
                add_pages(&mut out, &mut cursor, page);
                current = Some(page);
            }
            if replace.get(page as usize) == Some(&true) {
                continue;
            }
        }
        let end = original
            .spans
            .get(i + 1)
            .map_or(original.text.len(), |n| n.start as usize);
        append(&mut out, s.loc, &original.text[s.start as usize..end]);
    }
    add_pages(&mut out, &mut cursor, u32::MAX);
    let partial = original.partial || ocr.partial;
    *original = out.finish();
    original.partial |= partial;
}

#[test]
fn merge_preserves_page_order_notes_and_ocr_boxes() {
    use text::{Loc, TextBuilder};
    let mut out = TextBuilder::default();
    out.push(
        Loc::Pdf {
            page: 0,
            char_start: 1,
        },
        "首页",
    );
    out.boundary();
    out.push(
        Loc::Pdf {
            page: 1,
            char_start: 0,
        },
        "损坏",
    );
    out.boundary();
    out.push(Loc::Whole, "批注");
    out.boundary();
    out.push(
        Loc::Pdf {
            page: 3,
            char_start: 2,
        },
        "尾页",
    );
    let mut original = out.finish();
    let mut rows = TextBuilder::default();
    for (page, body) in [(1, "修复"), (2, "扫描文字")] {
        rows.push(Loc::Ocr { page, box_index: 0 }, body);
        rows.boundary();
    }
    merge(&mut original, rows.finish(), &[false, true, false, false]);
    assert_eq!(original.text, "首页\n修复\n批注\n扫描文字\n尾页");
    assert_eq!(
        original.loc_at(original.text.find("扫描").unwrap()),
        Some(Loc::Ocr {
            page: 2,
            box_index: 0
        })
    );
}

/// 将渲染后的白底 WebP 转成 PNG，按接口给出的字节上限等比缩放。
pub fn page_png(webp: &[u8], max_bytes: Option<usize>) -> models::Result<(Vec<u8>, u32, u32)> {
    rgb_png(decode_webp(webp)?, max_bytes)
}

pub fn rgb_png(
    mut image: RgbImage,
    max_bytes: Option<usize>,
) -> models::Result<(Vec<u8>, u32, u32)> {
    use image::{ImageFormat, imageops::FilterType};
    loop {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut bytes, ImageFormat::Png)
            .map_err(|_| "无法转换识别图像")?;
        let (w, h) = image.dimensions();
        if max_bytes.is_none_or(|limit| bytes.get_ref().len() <= limit) {
            return Ok((bytes.into_inner(), w, h));
        }
        if w.min(h) <= 20 {
            return Err("文件超过识别服务限制");
        }
        image = image::imageops::resize(&image, w * 3 / 4, h * 3 / 4, FilterType::Triangle);
    }
}

#[test]
fn encoded_page_respects_the_byte_limit_and_reports_the_actual_pixel_size() {
    use image::{ImageFormat, Rgb, RgbImage};
    let source = RgbImage::from_fn(192, 128, |x, y| Rgb([x as u8, y as u8, (x * y) as u8]));
    let mut webp = std::io::Cursor::new(Vec::new());
    source.write_to(&mut webp, ImageFormat::WebP).unwrap();
    let (full, w, h) = page_png(webp.get_ref(), None).unwrap();
    assert_eq!((w, h), (192, 128));
    assert_eq!(page_png(webp.get_ref(), Some(full.len())).unwrap().0, full);
    let limit = full.len() - 1;
    let (small, w, h) = page_png(webp.get_ref(), Some(limit)).unwrap();
    let image = image::load_from_memory(&small).unwrap();
    assert!(small.len() <= limit && w < 192 && h < 128);
    assert_eq!((w, h), (image.width(), image.height()));
    assert_eq!(
        page_png(webp.get_ref(), Some(1)).unwrap_err(),
        "文件超过识别服务限制"
    );
}
