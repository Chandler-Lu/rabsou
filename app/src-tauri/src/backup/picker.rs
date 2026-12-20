// SPDX-License-Identifier: AGPL-3.0-only
//! 只处理原生面板返回的文件，网页不能指定读写路径。
use egress::Result;
use std::path::PathBuf;
const FAILED: &str = "无法打开备份文件选择窗口";

#[cfg(target_os = "macos")]
pub(crate) fn choose(save: Option<&str>) -> Result<Option<PathBuf>> {
    use objc2::{MainThreadMarker, rc::Retained};
    use objc2_app_kit::{NSModalResponseOK, NSOpenPanel, NSSavePanel};
    use objc2_foundation::NSString;
    let main = MainThreadMarker::new().ok_or(FAILED)?;
    let panel: Retained<NSSavePanel> = if let Some(name) = save {
        let panel = NSSavePanel::savePanel(main);
        panel.setNameFieldStringValue(&NSString::from_str(name));
        panel.setCanCreateDirectories(true);
        panel
    } else {
        let panel = NSOpenPanel::openPanel(main);
        panel.setCanChooseFiles(true);
        panel.setCanChooseDirectories(false);
        panel.setAllowsMultipleSelection(false);
        panel.into_super()
    };
    if panel.runModal() != NSModalResponseOK {
        return Ok(None);
    }
    panel
        .URL()
        .and_then(|url| url.to_file_path())
        .map(Some)
        .ok_or(FAILED)
}

#[cfg(windows)]
pub(crate) fn choose(save: Option<&str>) -> Result<Option<PathBuf>> {
    use windows::{
        Win32::{
            Foundation::ERROR_CANCELLED,
            System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
            UI::Shell::{
                FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FileOpenDialog, FileSaveDialog,
                IFileDialog, IFileOpenDialog, IFileSaveDialog, SIGDN_FILESYSPATH,
            },
        },
        core::{HSTRING, Interface},
    };
    fn show(save: Option<&str>) -> windows::core::Result<Option<PathBuf>> {
        // 界面线程已初始化 COM，复制路径后释放系统缓冲区。
        unsafe {
            let dialog: IFileDialog = if let Some(name) = save {
                let d: IFileSaveDialog =
                    CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
                d.SetFileName(&HSTRING::from(name))?;
                d.SetDefaultExtension(&HSTRING::from(
                    name.rsplit_once('.').map_or("", |(_, ext)| ext),
                ))?;
                d.SetOptions(d.GetOptions()? | FOS_OVERWRITEPROMPT)?;
                d.cast()?
            } else {
                let d: IFileOpenDialog =
                    CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
                d.cast()?
            };
            dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM)?;
            if let Err(error) = dialog.Show(None) {
                if error.code() == windows::core::HRESULT::from_win32(ERROR_CANCELLED.0) {
                    return Ok(None);
                }
                return Err(error);
            }
            let raw = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = raw.to_string();
            CoTaskMemFree(Some(raw.0.cast()));
            Ok(Some(PathBuf::from(path?)))
        }
    }
    show(save).map_err(|_| FAILED)
}
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn choose(_: Option<&str>) -> Result<Option<PathBuf>> {
    Err(FAILED)
}
