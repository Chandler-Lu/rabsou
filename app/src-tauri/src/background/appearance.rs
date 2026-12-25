// SPDX-License-Identifier: AGPL-3.0-only
//! 界面、彩色托盘和运行中的应用图标共用一份色板。
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::LazyLock};
use tauri::{AppHandle, Theme, image::Image};

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ColorMode {
    Light,
    Dark,
    #[default]
    #[serde(other)]
    System,
}

impl ColorMode {
    pub(super) fn theme(self) -> Option<Theme> {
        match self {
            Self::Light => Some(Theme::Light),
            Self::Dark => Some(Theme::Dark),
            Self::System => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub(super) enum ThemeColor {
    Red,
    Orange,
    Yellow,
    Green,
    Cyan,
    Blue,
    Purple,
    #[default]
    #[serde(other)]
    Default,
}

static PALETTE: LazyLock<HashMap<ThemeColor, [u8; 3]>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../icons/palette.json")).expect("内置图标色板无效")
});

impl ThemeColor {
    pub(super) fn icon<'a>(self, source: &Image<'a>) -> Image<'a> {
        if self == Self::Default {
            return source.clone();
        }
        let base = PALETTE[&Self::Default];
        let tint = PALETTE[&self];
        let mut pixels = source.rgba().to_vec();
        for pixel in pixels.chunks_exact_mut(4) {
            // 兔子线条和眼睛的红通道均为 255。按底色的覆盖比例改色，保留边缘和透明度。
            let weight = i32::from(255 - pixel[0].max(base[0]));
            if weight == 0 || pixel[3] == 0 {
                continue;
            }
            for i in 0..3 {
                let delta = i32::from(tint[i]) - i32::from(base[i]);
                let value = i32::from(pixel[i]) + delta * weight / i32::from(255 - base[0]);
                pixel[i] = value.clamp(0, 255) as u8;
            }
        }
        Image::new_owned(pixels, source.width(), source.height())
    }

    #[cfg(target_os = "macos")]
    fn dock_svg(self) -> String {
        // 原图的底板宽 120，中心为 (64, 64)。Dock 专用画布中底板占 824 / 1024。
        let side = 120.0 * 1024.0 / 824.0;
        let origin = 64.0 - side / 2.0;
        let [r, g, b] = PALETTE[&self];
        include_str!("../../icons/icon.svg")
            .replace("0 0 128 128", &format!("{origin} {origin} {side} {side}"))
            .replace("#11675c", &format!("#{r:02x}{g:02x}{b:02x}"))
    }

    #[cfg(target_os = "macos")]
    pub(super) fn apply_icon(self, _app: &AppHandle) -> Result<(), &'static str> {
        use objc2::{AllocAnyThread, MainThreadMarker};
        use objc2_app_kit::{NSApplication, NSImage};
        use objc2_foundation::NSData;

        let main = MainThreadMarker::new().ok_or("无法更新应用图标")?;
        let data = NSData::with_bytes(self.dock_svg().as_bytes());
        let image = NSImage::initWithData(NSImage::alloc(), &data).ok_or("无法更新应用图标")?;
        // 已在主线程上构造有效的 NSImage，AppKit 持有设置后的图标。
        unsafe { NSApplication::sharedApplication(main).setApplicationIconImage(Some(&image)) };
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn apply_icon(self, app: &AppHandle) -> Result<(), &'static str> {
        use tauri::Manager;
        let window = app.get_webview_window("main").ok_or("无法更新应用图标")?;
        let icon = app.default_window_icon().ok_or("无法更新应用图标")?;
        window
            .set_icon(self.icon(icon))
            .map_err(|_| "无法更新应用图标")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn dock_keeps_a_centered_824_pixel_tile_for_every_color() {
        for color in PALETTE.keys() {
            let svg = color.dock_svg();
            let view = svg
                .split_once("viewBox=\"")
                .unwrap()
                .1
                .split('"')
                .next()
                .unwrap();
            let dims: Vec<f64> = view
                .split_whitespace()
                .map(|n| n.parse().unwrap())
                .collect();
            for axis in 0..2 {
                let scale = 1024.0 / dims[axis + 2];
                assert!(((4.0 - dims[axis]) * scale - 100.0).abs() < 0.001);
                assert!((120.0 * scale - 824.0).abs() < 0.001);
            }
        }
    }

    #[test]
    fn eight_icons_share_the_rabbit_eyes_and_antialiased_edges() {
        let original = tauri::include_image!("icons/icon.png");
        assert_eq!(PALETTE.len(), 8);
        assert_eq!(PALETTE[&ThemeColor::Default], [17, 103, 92]);
        assert_eq!(ThemeColor::Default.icon(&original).rgba(), original.rgba());
        for (&color, &rgb) in PALETTE.iter() {
            let image = color.icon(&original);
            let mut has_tile = false;
            for (before, after) in original
                .rgba()
                .chunks_exact(4)
                .zip(image.rgba().chunks_exact(4))
            {
                assert_eq!(before[3], after[3]);
                if before[0] == 255 || before[3] == 0 {
                    assert_eq!(before, after);
                } else if before == [17, 103, 92, 255] {
                    assert_eq!(after[..3], rgb);
                    has_tile = true;
                }
            }
            assert!(has_tile);
        }
    }
}
