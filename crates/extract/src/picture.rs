// SPDX-License-Identifier: AGPL-3.0-only
//! 独立解析进程内解码位图，缩放到识别上限，并统一到不透明的白色纸面。
use super::{Failure, RenderedPage};
use image::{ImageFormat, ImageReader, Limits, imageops::FilterType};
use image_webp::{ColorType, WebPEncoder};
use std::{fs::File, io::BufReader};

pub fn render_image(file: File, page: u32) -> Result<RenderedPage, Failure> {
    if page != 0 {
        return Err(Failure::Empty);
    }
    let mut input = ImageReader::new(BufReader::new(file))
        .with_guessed_format()
        .map_err(|_| Failure::Io)?;
    if !matches!(
        input.format(),
        Some(
            ImageFormat::Png
                | ImageFormat::Jpeg
                | ImageFormat::Tiff
                | ImageFormat::Bmp
                | ImageFormat::WebP
        )
    ) {
        return Err(Failure::Corrupt);
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    limits.max_image_width = Some(32768);
    limits.max_image_height = Some(32768);
    input.limits(limits);
    let mut image = input.decode().map_err(|_| Failure::Corrupt)?;
    if image.width().max(image.height()) > 4000 {
        image = image.resize(4000, 4000, FilterType::Triangle);
    }
    let mut rgba = image.into_rgba8();
    for pixel in rgba.pixels_mut() {
        let alpha = pixel[3] as u16;
        if alpha != 255 {
            for value in &mut pixel.0[..3] {
                *value = 255 - ((255 - u16::from(*value)) * alpha / 255) as u8
            }
            pixel[3] = 255;
        }
    }
    let mut webp = Vec::new();
    WebPEncoder::new(&mut webp)
        .encode(rgba.as_raw(), rgba.width(), rgba.height(), ColorType::Rgba8)
        .map_err(|_| Failure::Corrupt)?;
    Ok(RenderedPage {
        count: 1,
        webp,
        glyphs: vec![],
    })
}
