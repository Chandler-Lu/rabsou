// SPDX-License-Identifier: AGPL-3.0-only
//! 独立解析进程内解码位图，缩放到识别上限，并统一到不透明的白色纸面。
use super::{Failure, RenderedPage};
use image::{DynamicImage, ImageError, ImageFormat, ImageReader, Limits, imageops::FilterType};
use image_webp::{ColorType, WebPEncoder};
use std::io::{BufReader, Read, Seek};

pub(super) const MAX_SIDE: u32 = 4000;
const MAX_DECODE_BYTES: u64 = 400 * 1024 * 1024;

fn decode_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    limits.max_image_width = Some(32768);
    limits.max_image_height = Some(32768);
    limits
}

fn decode_error(error: ImageError) -> Failure {
    match error {
        ImageError::Limits(_) => Failure::ImageLimit,
        ImageError::Unsupported(_) => Failure::Unsupported,
        ImageError::IoError(e) if e.kind() != std::io::ErrorKind::UnexpectedEof => Failure::Io,
        _ => Failure::Corrupt,
    }
}

fn fit(image: DynamicImage, side: u32) -> DynamicImage {
    let (w, h) = (image.width(), image.height());
    if w.max(h) <= side {
        return image;
    }
    // 双向滤波会先创建“原宽 × 目标高度”的浮点 RGBA 缓冲区。
    // 两边均超限时改用像素块平均，直接写入目标图，避免额外占用数百 MiB。
    if w.min(h) > side {
        image.thumbnail(side, side)
    } else {
        image.resize(side, side, FilterType::Triangle)
    }
}

pub fn render_image(file: impl Read + Seek, page: u32) -> Result<RenderedPage, Failure> {
    if page != 0 {
        return Err(Failure::Empty);
    }
    encode(decode(file)?.into_rgba8())
}

fn decode(file: impl Read + Seek) -> Result<DynamicImage, Failure> {
    let mut input = ImageReader::new(BufReader::new(file))
        .with_guessed_format()
        .map_err(|_| Failure::Io)?;
    if !matches!(
        input.format(),
        Some(
            ImageFormat::Png
                | ImageFormat::Gif
                | ImageFormat::Jpeg
                | ImageFormat::Tiff
                | ImageFormat::Bmp
                | ImageFormat::WebP
        )
    ) {
        return Err(Failure::Corrupt);
    }
    input.limits(decode_limits());
    let image = input.decode().map_err(decode_error)?;
    Ok(fit(image, MAX_SIDE))
}

pub fn picture_rgb(data: &[u8]) -> Result<image::RgbImage, Failure> {
    let image = decode(std::io::Cursor::new(data))?;
    if !image.color().has_alpha() {
        return Ok(image.into_rgb8());
    }
    let mut rgba = image.into_rgba8();
    flatten(&mut rgba);
    Ok(DynamicImage::ImageRgba8(rgba).into_rgb8())
}

fn flatten(rgba: &mut image::RgbaImage) {
    for pixel in rgba.pixels_mut() {
        let alpha = pixel[3] as u16;
        if alpha != 255 {
            for value in &mut pixel.0[..3] {
                *value = 255 - ((255 - u16::from(*value)) * alpha / 255) as u8
            }
            pixel[3] = 255;
        }
    }
}

pub(super) fn encode(mut rgba: image::RgbaImage) -> Result<RenderedPage, Failure> {
    flatten(&mut rgba);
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

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ExtendedColorType, Rgb, RgbImage, codecs::jpeg::JpegEncoder};
    use std::{fs::File, io::Write};

    #[test]
    fn large_image_downsampling_averages_pixels_and_preserves_aspect_ratio() {
        let source = RgbImage::from_fn(12, 9, |x, y| {
            Rgb([((x % 3) * 90) as u8, (y * 3) as u8, 255])
        });
        let target = fit(source.into(), 4).into_rgb8();
        assert_eq!(target.dimensions(), (4, 3));
        assert_eq!(target[(0, 0)].0, [90, 3, 255]);
        assert_eq!(target[(3, 2)].0, [90, 21, 255]);
        assert_eq!(fit(DynamicImage::new_rgb8(2, 9), 4).height(), 4);
        assert_eq!(fit(DynamicImage::new_rgb8(3, 2), 4).width(), 3);
    }

    fn sample(bytes: &[u8]) -> File {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(bytes).unwrap();
        file.rewind().unwrap();
        file
    }

    #[test]
    fn large_rgb_buffer_fits_but_decode_budget_stays_bounded() {
        let mut limits = decode_limits();
        limits.reserve(12_000 * 9_000 * 3).unwrap();
        assert_eq!(
            limits.reserve(128 * 1024 * 1024).map_err(decode_error),
            Err(Failure::ImageLimit)
        );
        assert_eq!(
            serde_json::to_string(&Failure::ImageLimit).unwrap(),
            "\"imagelimit\""
        );
    }

    #[test]
    fn jpeg_limits_are_distinct_from_invalid_data() {
        let mut bytes = Vec::new();
        JpegEncoder::new(&mut bytes)
            .encode(&[0, 0, 0], 1, 1, ExtendedColorType::Rgb8)
            .unwrap();
        let disk = render_image(sample(&bytes), 0).unwrap();
        let member = crate::Source::Bytes {
            name: "照片.JPG",
            data: bytes.clone(),
        };
        assert_eq!(disk.webp, member.render(true, None, 0, 1.0).unwrap().webp);
        // 用合成 JPEG 帧头检查超限，不分配整张大图。
        let frame = bytes
            .windows(2)
            .position(|tag| tag == [0xff, 0xc0])
            .unwrap();
        for (w, h) in [(13_000_u16, 12_000_u16), (32_769, 1), (1, 32_769)] {
            bytes[frame + 5..frame + 7].copy_from_slice(&h.to_be_bytes());
            bytes[frame + 7..frame + 9].copy_from_slice(&w.to_be_bytes());
            assert!(matches!(
                render_image(sample(&bytes), 0),
                Err(Failure::ImageLimit)
            ));
        }
        assert!(matches!(
            render_image(sample(&bytes[..8]), 0),
            Err(Failure::Corrupt)
        ));
    }
}
