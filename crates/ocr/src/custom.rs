// SPDX-License-Identifier: AGPL-3.0-only
use crate::{Recognizer, models::Result, onnx};
use oar_ocr::oarocr::OAROCRBuilder;
use std::io::Write;

impl Recognizer {
    pub fn custom(det: Vec<u8>, rec: Vec<u8>, dict: &[u8], trial: bool) -> Result<Self> {
        Self::custom_with_threads(det, rec, dict, trial, None)
    }

    pub fn custom_with_threads(
        det: Vec<u8>,
        rec: Vec<u8>,
        dict: &[u8],
        trial: bool,
        threads: Option<usize>,
    ) -> Result<Self> {
        const DICT: &str = "字典行数与识别模型不符";
        const FAILED: &str = "创建本地识别任务失败";
        onnx::check(&det)?;
        onnx::check(&rec)?;
        if !crate::runtime() {
            return Err("未能加载本地识别运行库");
        }
        if trial {
            let rows = std::str::from_utf8(dict).map_err(|_| DICT)?.lines().count();
            let session = onnx::session(&rec)?;
            // oar-ocr 的 CTC 解码器补空白标签和空格。
            let classes = session
                .outputs()
                .first()
                .and_then(|o| o.dtype().tensor_shape())
                .filter(|s| s.len() == 3)
                .map(|s| s[2]);
            if rows == 0 || classes != Some(rows as i64 + 2) {
                return Err(DICT);
            }
        }
        // 字典接口只接受路径。临时文件固定本次读取的内容，原始路径始终只读。
        let mut file = tempfile::NamedTempFile::new().map_err(|_| FAILED)?;
        file.write_all(dict).map_err(|_| FAILED)?;
        let engine = crate::configure(OAROCRBuilder::new(det, rec, file.path()), threads)
            .build()
            .map_err(|_| FAILED)?;
        if trial {
            let output = engine.predict(vec![sample()]).map_err(|_| FAILED)?;
            if !output
                .iter()
                .flat_map(|p| &p.text_regions)
                .any(|r| r.text.as_ref().is_some_and(|s| !s.trim().is_empty()))
            {
                return Err("试运行未识别出文字，请检查模型和字典");
            }
        }
        Ok(Self(engine))
    }
}

// 合成数字样张，无需系统字体或用户图片。
fn sample() -> image::RgbImage {
    let mut image = image::RgbImage::from_pixel(440, 128, image::Rgb([255; 3]));
    for (i, segments) in [0x5b, 0x3f, 0x5b, 0x7d, 0x07, 0x7f].into_iter().enumerate() {
        for (bit, (x, y, w, h)) in [
            (6, 0, 34, 8),
            (38, 5, 8, 35),
            (38, 42, 8, 35),
            (6, 74, 34, 8),
            (0, 42, 8, 35),
            (0, 5, 8, 35),
            (6, 37, 34, 8),
        ]
        .into_iter()
        .enumerate()
        {
            if segments & (1 << bit) == 0 {
                continue;
            }
            for dx in x..x + w {
                for dy in y..y + h {
                    image.put_pixel(42 + 62 * i as u32 + dx, 23 + dy, image::Rgb([0; 3]));
                }
            }
        }
    }
    image
}
