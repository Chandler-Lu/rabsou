// SPDX-License-Identifier: AGPL-3.0-only
//! 同一 Windows 登录会话共用一个桌面窗口。命名事件同时负责选出首个进程和唤醒窗口。
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0},
        System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject},
    },
    core::{PCWSTR, Result, w},
};

pub(super) fn acquire() -> Result<Option<OwnedHandle>> {
    open(w!("Local\\io.github.chandler-lu.rabsou.show"))
}

fn open(name: PCWSTR) -> Result<Option<OwnedHandle>> {
    // 默认安全属性使句柄不可继承。自动复位事件会保留窗口就绪前收到的唤出请求。
    let raw = unsafe { CreateEventW(None, false, false, name)? };
    let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    // CreateEventW 成功后每次调用都返回一个需单独关闭的有效句柄。
    let event = unsafe { OwnedHandle::from_raw_handle(raw.0) };
    if exists {
        unsafe { SetEvent(raw)? };
        Ok(None)
    } else {
        Ok(Some(event))
    }
}

pub(super) fn listen(event: OwnedHandle, app: tauri::AppHandle) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("window-activation".into())
        .spawn(move || {
            let handle = HANDLE(event.as_raw_handle());
            // 线程持有事件直到桌面进程退出，空闲时由系统阻塞等待。
            while unsafe { WaitForSingleObject(handle, INFINITE) } == WAIT_OBJECT_0 {
                let target = app.clone();
                if app
                    .run_on_main_thread(move || super::background::show(&target))
                    .is_err()
                {
                    break;
                }
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::{Win32::Foundation::WAIT_TIMEOUT, core::HSTRING};

    #[test]
    fn relaunch_signals_once_and_final_close_allows_restart() {
        let name = HSTRING::from(format!("Local\\RabSou-test-{}", std::process::id()));
        let name_ptr = PCWSTR(name.as_ptr());
        let first = open(name_ptr).unwrap().unwrap();
        let handle = HANDLE(first.as_raw_handle());
        assert!(open(name_ptr).unwrap().is_none());
        assert_eq!(unsafe { WaitForSingleObject(handle, 0) }, WAIT_OBJECT_0);
        assert_eq!(unsafe { WaitForSingleObject(handle, 0) }, WAIT_TIMEOUT);
        drop(first);
        assert!(open(name_ptr).unwrap().is_some());
    }
}
