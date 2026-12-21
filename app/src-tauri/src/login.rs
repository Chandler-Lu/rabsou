// SPDX-License-Identifier: AGPL-3.0-only
//! 每次打开设置时读取当前用户的系统登录项。仅在用户修改开关并保存时写入。
use serde::Serialize;

const FAILED: &str = "无法更新开机自启，请检查系统登录项和应用权限。";
const APPROVAL: &str = "请在系统设置的登录项中允许兔搜开机自启。";

#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum LoginStatus {
    Disabled,
    Enabled,
    Approval,
}

#[tauri::command]
pub(super) fn get_login_status() -> Result<LoginStatus, &'static str> {
    platform::status()
}

pub(super) fn with_change(
    requested: Option<bool>,
    persist: impl FnOnce() -> Result<(), &'static str>,
) -> Result<Option<&'static str>, &'static str> {
    let Some(enable) = requested else {
        return persist().map(|()| None);
    };
    let previous = platform::status()?;
    let changed = enable != (previous != LoginStatus::Disabled);
    let current = if changed {
        platform::set(enable)?
    } else {
        previous
    };
    if let Err(error) = persist() {
        if changed {
            platform::set(!enable)?;
        }
        return Err(error);
    }
    Ok((current == LoginStatus::Approval).then_some(APPROVAL))
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{FAILED, LoginStatus};
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::NSError;

    #[link(name = "ServiceManagement", kind = "framework")]
    unsafe extern "C" {}

    fn service() -> Result<Retained<AnyObject>, &'static str> {
        // SMAppService.mainAppService 由系统为当前应用包提供。
        let value: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(SMAppService), mainAppService] };
        value.ok_or(FAILED)
    }

    pub(super) fn status() -> Result<LoginStatus, &'static str> {
        let app = service()?;
        // SMAppServiceStatus 的底层类型是 NSInteger。
        let state: isize = unsafe { msg_send![&*app, status] };
        decode(state)
    }

    fn decode(state: isize) -> Result<LoginStatus, &'static str> {
        match state {
            // 新应用首次登记前也可能返回 NotFound，仍允许用户发起注册。
            0 | 3 => Ok(LoginStatus::Disabled),
            1 => Ok(LoginStatus::Enabled),
            2 => Ok(LoginStatus::Approval),
            _ => Err(FAILED),
        }
    }

    pub(super) fn set(enable: bool) -> Result<LoginStatus, &'static str> {
        let app = service()?;
        // 两个方法均返回 BOOL，错误参数允许为空，向界面提供统一的本地化提示。
        let error = std::ptr::null_mut::<*mut NSError>();
        let ok: bool = unsafe {
            if enable {
                msg_send![&*app, registerAndReturnError: error]
            } else {
                msg_send![&*app, unregisterAndReturnError: error]
            }
        };
        let current = status()?;
        if !ok && current != LoginStatus::Approval {
            return Err(FAILED);
        }
        if enable != (current != LoginStatus::Disabled) {
            return Err(FAILED);
        }
        Ok(current)
    }

    #[test]
    fn new_bundle_can_register_and_approval_is_visible() {
        assert_eq!(decode(0), Ok(LoginStatus::Disabled));
        assert_eq!(decode(3), Ok(LoginStatus::Disabled));
        assert_eq!(decode(1), Ok(LoginStatus::Enabled));
        assert_eq!(decode(2), Ok(LoginStatus::Approval));
        assert!(decode(-1).is_err());
    }
}

#[cfg(windows)]
mod platform {
    use super::{FAILED, LoginStatus};
    use std::{io, path::Path};
    use winreg::{
        RegKey,
        enums::{HKEY_CURRENT_USER, KEY_SET_VALUE},
    };

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "RabSou";

    fn command(path: &Path) -> Result<String, &'static str> {
        let value = format!(r#""{}""#, path.to_str().ok_or(FAILED)?);
        if value.encode_utf16().count() > 260 {
            return Err("应用路径过长，请将兔搜移到较短的路径后重新开启自启。");
        }
        Ok(value)
    }

    pub(super) fn status() -> Result<LoginStatus, &'static str> {
        let value = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(RUN)
            .and_then(|key| key.get_value::<String, _>(NAME));
        match value {
            Ok(_) => Ok(LoginStatus::Enabled),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(LoginStatus::Disabled),
            Err(_) => Err(FAILED),
        }
    }

    pub(super) fn set(enable: bool) -> Result<LoginStatus, &'static str> {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        if enable {
            let exe = std::env::current_exe().map_err(|_| FAILED)?;
            let value = command(&exe)?;
            user.create_subkey_with_flags(RUN, KEY_SET_VALUE)
                .and_then(|(key, _)| key.set_value(NAME, &value))
                .map_err(|_| FAILED)?;
            Ok(LoginStatus::Enabled)
        } else {
            user.open_subkey_with_flags(RUN, KEY_SET_VALUE)
                .and_then(|key| key.delete_value(NAME))
                .map_err(|_| FAILED)?;
            Ok(LoginStatus::Disabled)
        }
    }

    #[test]
    fn quotes_the_complete_executable_path_and_checks_windows_limit() {
        let path = Path::new(r"C:\Rab Sou\兔搜\rabsou.exe");
        assert_eq!(command(path).unwrap(), r#""C:\Rab Sou\兔搜\rabsou.exe""#);
        assert!(command(Path::new(&"a".repeat(259))).is_err());
    }
}
