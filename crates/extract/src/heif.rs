// SPDX-License-Identifier: AGPL-3.0-only
//! HEIC 和 HEIF 只使用系统图像组件，预览和识别共用同一主图。
use super::{Failure, RenderedPage, Source, picture};
use std::io::Read;

pub fn matches(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("heic")
        || ext.eq_ignore_ascii_case("heif")
        || ext.eq_ignore_ascii_case("hif")
}

fn check_header(header: &[u8]) -> Result<(), Failure> {
    if header.len() < 16 || &header[4..8] != b"ftyp" {
        return Err(Failure::Corrupt);
    }
    let size = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
    if size < 16 || !size.is_multiple_of(4) {
        return Err(Failure::Corrupt);
    }
    match &header[8..12] {
        b"heic" | b"heix" | b"mif1" | b"heim" | b"heis" => Ok(()),
        _ => Err(Failure::Unsupported),
    }
}

pub(super) fn probe(source: Source<'_>) -> Result<(), Failure> {
    let mut input = source.reader()?;
    let mut header = [0; 16];
    input
        .read_exact(&mut header)
        .map_err(|_| Failure::Corrupt)?;
    check_header(&header)?;
    #[cfg(target_os = "windows")]
    {
        use std::io::Seek;
        input.rewind().map_err(|_| Failure::Io)?;
        platform::decode(&read(input)?, 1)?;
    }
    Ok(())
}

fn read(input: impl Read) -> Result<Vec<u8>, Failure> {
    const LIMIT: u64 = 128 << 20;
    let mut data = Vec::new();
    input
        .take(LIMIT + 1)
        .read_to_end(&mut data)
        .map_err(|_| Failure::Io)?;
    if data.len() as u64 > LIMIT {
        return Err(Failure::ImageLimit);
    }
    check_header(&data)?;
    Ok(data)
}

pub fn render(input: impl Read, page: u32) -> Result<RenderedPage, Failure> {
    if page != 0 {
        return Err(Failure::Empty);
    }
    let data = read(input)?;
    let rgba = platform::decode(&data, picture::MAX_SIDE)?;
    picture::encode(rgba)
}

#[cfg(target_os = "macos")]
mod platform {
    use super::Failure;
    use image::RgbaImage;
    use objc2_core_foundation::{
        CFBoolean, CFData, CFDictionary, CFNumber, CFString, CFType, CGPoint, CGRect, CGSize,
    };
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    };
    use objc2_image_io::{
        CGImageSource, kCGImageSourceCreateThumbnailFromImageAlways,
        kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceThumbnailMaxPixelSize,
    };

    pub(super) fn decode(bytes: &[u8], limit: u32) -> Result<RgbaImage, Failure> {
        let data = CFData::from_bytes(bytes);
        let size = CFNumber::new_i32(limit as i32);
        let yes = CFBoolean::new(true);
        // 字典的三个键均为 ImageIO 常量，值依次是布尔、布尔、整数。
        let image = unsafe {
            let source = CGImageSource::with_data(&data, None).ok_or(Failure::Corrupt)?;
            let primary = source.primary_image_index();
            if primary >= source.count() {
                return Err(Failure::Corrupt);
            }
            let options = CFDictionary::<CFString, CFType>::from_slices(
                &[
                    kCGImageSourceCreateThumbnailFromImageAlways,
                    kCGImageSourceCreateThumbnailWithTransform,
                    kCGImageSourceThumbnailMaxPixelSize,
                ],
                &[yes.as_ref(), yes.as_ref(), size.as_ref()],
            );
            source
                .thumbnail_at_index(primary, Some(options.as_ref()))
                .ok_or(Failure::Corrupt)?
        };
        let w = CGImage::width(Some(&image));
        let h = CGImage::height(Some(&image));
        if w == 0 || h == 0 || w.max(h) > limit as usize {
            return Err(Failure::ImageLimit);
        }
        let mut pixels = vec![255u8; w * h * 4];
        let space = CGColorSpace::new_device_rgb().ok_or(Failure::Codec)?;
        // 位图借用本地缓冲区。白色背景合成透明像素，释放上下文后再移交缓冲区。
        let context = unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                w,
                h,
                8,
                w * 4,
                Some(&space),
                CGImageAlphaInfo::PremultipliedLast.0,
            )
        }
        .ok_or(Failure::ImageLimit)?;
        let rect = CGRect::new(CGPoint::new(0., 0.), CGSize::new(w as f64, h as f64));
        CGContext::draw_image(Some(&context), rect, Some(&image));
        drop(context);
        RgbaImage::from_raw(w as u32, h as u32, pixels).ok_or(Failure::Corrupt)
    }
}

#[cfg(target_os = "windows")]
#[path = "heif/windows.rs"]
mod platform;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod platform {
    pub(super) fn decode(_: &[u8], _: u32) -> Result<image::RgbaImage, super::Failure> {
        Err(super::Failure::Codec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_sequences_and_avif() {
        for code in [b"msf1", b"hevc", b"hevx", b"avif", b"avis"] {
            let mut header = *b"\0\0\0\x10ftypheic\0\0\0\0";
            header[8..12].copy_from_slice(code);
            assert_eq!(check_header(&header), Err(Failure::Unsupported))
        }
        assert_eq!(check_header(b"heic"), Err(Failure::Corrupt));
    }
}
