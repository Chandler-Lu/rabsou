// SPDX-License-Identifier: AGPL-3.0-only
//! 仅允许由应用指定的网页交给系统默认浏览器。
use egress::Result;

#[tauri::command]
pub(super) fn open_project_page(url: &str) -> Result<()> {
    const PAGES: [&str; 4] = [
        "https://www.yeslu.cn/",
        "https://github.com/Chandler-Lu/rabsou",
        "https://github.com/Chandler-Lu/rabsou/releases/latest",
        "https://github.com/Chandler-Lu/rabsou/releases",
    ];
    let page = PAGES
        .into_iter()
        .find(|&page| page == url)
        .ok_or("未知的网页地址")?;
    open(page)
}

pub(super) fn open(address: &'static str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::NSWorkspace;
        use objc2_foundation::{NSString, NSURL};
        let page = NSString::from_str(address);
        if NSURL::URLWithString(&page)
            .is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url))
        {
            return Ok(());
        }
    }
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        use windows::core::{PCWSTR, w};
        let page: Vec<u16> = address.encode_utf16().chain([0]).collect();
        // 页地址在调用期间有效，操作和参数均由程序固定。
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(page.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if result.0 as isize > 32 {
            return Ok(());
        }
    }
    Err("无法打开网页，请检查默认浏览器")
}
