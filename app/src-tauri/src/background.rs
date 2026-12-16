// SPDX-License-Identifier: AGPL-3.0-only
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{HotKey, Modifiers},
};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path, sync::Mutex};
use tauri::{AppHandle, Manager, State, menu::MenuBuilder, tray::TrayIconBuilder};

const TRAY: &str = "rabsou";
const INVALID: &str = "请按下修饰键和字母、数字或空格的组合";
const CONFLICT: &str = "无法注册全局快捷键，可能已被占用，请换一组";
const SAVE: &str = "无法保存设置，请检查数据目录权限";

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub(super) struct Settings {
    background: bool,
    shortcut: String,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    warning: Option<&'static str>,
}

#[derive(Deserialize)]
pub(super) struct Patch {
    background: Option<bool>,
    shortcut: Option<String>,
}

fn shortcut(value: &str) -> Result<Option<HotKey>, &'static str> {
    if value.is_empty() {
        return Ok(None);
    }
    let key = value.rsplit('+').next().ok_or(INVALID)?;
    if key != "Space" && !(key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric()) {
        return Err(INVALID);
    }
    let hotkey: HotKey = value.parse().map_err(|_| INVALID)?;
    if !hotkey
        .mods
        .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META)
    {
        return Err(INVALID);
    }
    Ok(Some(hotkey))
}

fn save(dir: &Path, settings: &Settings) -> Result<(), &'static str> {
    fs::create_dir_all(dir).map_err(|_| SAVE)?;
    let file = tempfile::NamedTempFile::new_in(dir).map_err(|_| SAVE)?;
    serde_json::to_writer(file.as_file(), settings).map_err(|_| SAVE)?;
    file.persist(dir.join("settings.json")).map_err(|_| SAVE)?;
    Ok(())
}

fn read(dir: &Path) -> Settings {
    fs::read(dir.join("settings.json"))
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default()
}

fn tray(app: &AppHandle, visible: bool) -> tauri::Result<()> {
    if let Some(tray) = app.tray_by_id(TRAY) {
        return tray.set_visible(visible);
    }
    if visible {
        let menu = MenuBuilder::new(app)
            .text("show_search", "显示兔搜")
            .separator()
            .text("exit_search", "退出兔搜")
            .build()?;
        let icon = app
            .default_window_icon()
            .ok_or_else(|| std::io::Error::other("未找到图标"))?;
        TrayIconBuilder::with_id(TRAY)
            .icon(icon.clone())
            .tooltip("兔搜")
            .menu(&menu)
            .on_menu_event(|app, event| match event.id().as_ref() {
                "show_search" => show(app),
                "exit_search" => app.exit(0),
                _ => {}
            })
            .build(app)?;
    }
    Ok(())
}

pub(super) fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        *app.state::<super::Desktop>().wake.lock().unwrap() = Some(std::time::Instant::now());
        #[cfg(target_os = "macos")]
        let _ = app.show();
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        let _ = window.eval("window.dispatchEvent(new Event('rabsou-show'))");
    }
}

#[derive(Default)]
pub(super) struct Background {
    settings: Settings,
    manager: Option<GlobalHotKeyManager>,
    key: Option<HotKey>,
}

impl Background {
    fn register(&mut self, key: HotKey) -> Result<(), &'static str> {
        if self.manager.is_none() {
            self.manager = Some(GlobalHotKeyManager::new().map_err(|_| CONFLICT)?);
        }
        self.manager
            .as_ref()
            .unwrap()
            .register(key)
            .map_err(|_| CONFLICT)
    }

    fn unregister(&self, key: Option<HotKey>) {
        if let (Some(manager), Some(key)) = (&self.manager, key) {
            let _ = manager.unregister(key);
        }
    }
}

pub(super) fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    let mut state = Background::default();
    if let Ok(dir) = super::data_dir(&handle) {
        state.settings = read(&dir);
    }
    if state.settings.background && tray(&handle, true).is_err() {
        state.settings.background = false;
        state.settings.warning = Some("托盘不可用，关闭窗口时将退出");
    }
    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        if event.state() == HotKeyState::Pressed {
            let app = handle.clone();
            let _ = handle.run_on_main_thread(move || {
                let active = app.state::<Mutex<Background>>().lock().unwrap().key;
                if active.is_some_and(|k| k.id() == event.id()) {
                    show(&app);
                }
            });
        }
    }));
    match shortcut(&state.settings.shortcut) {
        Ok(Some(key)) if state.register(key).is_ok() => state.key = Some(key),
        Ok(None) => {}
        _ => {
            state.settings.shortcut.clear();
            state.settings.warning = Some(CONFLICT);
        }
    }
    app.manage(Mutex::new(state));
    Ok(())
}

pub(super) fn window_event(window: &tauri::Window, event: &tauri::WindowEvent) {
    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
        let background = window
            .state::<Mutex<Background>>()
            .lock()
            .unwrap()
            .settings
            .background;
        if background && window.hide().is_ok() {
            api.prevent_close();
            if let Ok(session) = window.state::<super::Desktop>().session() {
                std::thread::spawn(move || session.release_pages());
            }
        }
    }
}

pub(super) fn shutdown(app: &AppHandle) {
    let mut state = app.state::<Mutex<Background>>().inner().lock().unwrap();
    let key = state.key.take();
    state.unregister(key);
    state.manager.take();
}

#[tauri::command]
pub(super) fn get_settings(state: State<'_, Mutex<Background>>) -> Settings {
    state.lock().unwrap().settings.clone()
}

#[tauri::command]
pub(super) fn set_settings(
    app: AppHandle,
    state: State<'_, Mutex<Background>>,
    patch: Patch,
) -> Result<Settings, &'static str> {
    let dir = super::data_dir(&app)?;
    let mut state = state.lock().unwrap();
    let settings = Settings {
        background: patch.background.unwrap_or(state.settings.background),
        shortcut: patch
            .shortcut
            .unwrap_or_else(|| state.settings.shortcut.clone()),
        warning: None,
    };
    let key = shortcut(&settings.shortcut)?;
    let changed = key != state.key;
    // 新组合注册成功并落盘后才释放旧键。发生冲突时旧组合仍可唤出。
    if changed && let Some(k) = key {
        state.register(k)?;
    }
    let update_tray = settings.background != state.settings.background;
    let result = (|| {
        if update_tray {
            tray(&app, settings.background).map_err(|_| "无法切换托盘状态")?;
        }
        save(&dir, &settings)
    })();
    if let Err(error) = result {
        if changed {
            state.unregister(key);
        }
        if update_tray {
            let _ = tray(&app, state.settings.background);
        }
        return Err(error);
    }
    if changed {
        state.unregister(state.key);
    }
    state.key = key;
    state.settings = settings.clone();
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_is_opt_in_and_requires_a_modifier() {
        assert!(shortcut("").unwrap().is_none());
        for k in ["Space", "K", "Shift+S", "Meta+Enter", "Ctrl+Alt"] {
            assert!(shortcut(k).is_err());
        }
        for k in ["Alt+Space", "Meta+Shift+R", "Ctrl+Alt+8"] {
            assert!(shortcut(k).unwrap().is_some());
        }
    }

    #[test]
    fn settings_round_trip_and_recover_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()), Settings::default());
        let settings = Settings {
            background: true,
            shortcut: "Alt+Space".into(),
            warning: None,
        };
        save(dir.path(), &settings).unwrap();
        assert_eq!(read(dir.path()), settings);
        save(dir.path(), &Settings::default()).unwrap();
        assert_eq!(read(dir.path()), Settings::default());
        fs::write(dir.path().join("settings.json"), "bad").unwrap();
        assert_eq!(read(dir.path()), Settings::default());
    }
}
