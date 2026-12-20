// SPDX-License-Identifier: AGPL-3.0-only
//! 使用 WIC 首帧，内存流的生命周期覆盖解码和像素复制。
use super::Failure;
use image::RgbaImage;
use windows::Win32::{Foundation::*, Graphics::Imaging::*, System::Com::*};

fn classify(error: windows::core::Error) -> Failure {
    // WIC 可能直接返回底层媒体组件的“找不到解码器”错误。
    const MF_E_TOPO_CODEC_NOT_FOUND: windows::core::HRESULT =
        windows::core::HRESULT(0xC00D5212u32 as i32);
    match error.code() {
        MF_E_TOPO_CODEC_NOT_FOUND => Failure::Codec,
        WINCODEC_ERR_COMPONENTNOTFOUND
        | WINCODEC_ERR_UNKNOWNIMAGEFORMAT
        | WINCODEC_ERR_COMPONENTINITIALIZEFAILURE
        | WINCODEC_ERR_UNSUPPORTEDOPERATION
        | WINCODEC_ERR_UNSUPPORTEDPIXELFORMAT
        | REGDB_E_CLASSNOTREG => Failure::Codec,
        E_OUTOFMEMORY => Failure::ImageLimit,
        _ => Failure::Corrupt,
    }
}

pub(super) fn decode(bytes: &[u8], limit: u32) -> Result<RgbaImage, Failure> {
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            // 仅在本线程初始化成功时构造守卫，最后一个接口释放后退出 COM。
            unsafe { CoUninitialize() }
        }
    }
    // 所有接口只在解析进程的当前线程使用。字节切片和像素缓冲区分别覆盖流与 CopyPixels 的生命周期。
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(classify)?;
        let _com = Com;
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(classify)?;
        let stream = factory.CreateStream().map_err(classify)?;
        stream.InitializeFromMemory(bytes).map_err(classify)?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .map_err(classify)?;
        let frame = decoder.GetFrame(0).map_err(classify)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h).map_err(classify)?;
        if w == 0 || h == 0 {
            return Err(Failure::Corrupt);
        }
        if u64::from(w) * u64::from(h) > 100 * 1024 * 1024 {
            return Err(Failure::ImageLimit);
        }
        let longest = w.max(h);
        let scaler = factory.CreateBitmapScaler().map_err(classify)?;
        if longest > limit {
            w = ((w as u64 * limit as u64 / longest as u64) as u32).max(1);
            h = ((h as u64 * limit as u64 / longest as u64) as u32).max(1);
        }
        scaler
            .Initialize(&frame, w, h, WICBitmapInterpolationModeFant)
            .map_err(classify)?;
        let converter = factory.CreateFormatConverter().map_err(classify)?;
        converter
            .Initialize(
                &scaler,
                &GUID_WICPixelFormat32bppRGBA,
                WICBitmapDitherTypeNone,
                None,
                0.,
                WICBitmapPaletteTypeCustom,
            )
            .map_err(classify)?;
        let mut pixels = RgbaImage::new(w, h);
        converter
            .CopyPixels(std::ptr::null(), w * 4, pixels.as_mut())
            .map_err(classify)?;
        Ok(pixels)
    }
}
