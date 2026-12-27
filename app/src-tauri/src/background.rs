// SPDX-License-Identifier: AGPL-3.0-only
mod appearance;
pub(crate) mod http;
use appearance::{ColorMode, ThemeColor};
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{HotKey, Modifiers},
};
#[cfg(target_os = "macos")]
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy as Policy};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    fs,
    path::Path,
    sync::{Mutex, mpsc},
};
use tauri::{
    AppHandle, Manager, State,
    image::Image,
    menu::{Menu, MenuBuilder},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

const TRAY: &str = "rabsou";
const INVALID: &str = "请按下修饰键和字母、数字或空格的组合";
const CONFLICT: &str = "无法注册全局快捷键，可能已被占用，请换一组";
const SAVE: &str = "无法保存设置，请检查数据目录权限";

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum TrayStyle {
    #[default]
    Color,
    Monochrome,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Language {
    #[serde(rename = "zh-CN")]
    Simplified,
    #[serde(rename = "zh-TW")]
    Traditional,
    En,
    Ja,
    #[default]
    #[serde(other)]
    System,
}

impl Language {
    fn title(self) -> &'static str {
        match self {
            Self::En | Self::Ja => "RabSou",
            _ => "兔搜",
        }
    }

    fn menu(self, app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
        let (show, exit) = match self {
            Self::Traditional => ("顯示兔搜", "結束兔搜"),
            Self::En => ("Show RabSou", "Quit RabSou"),
            Self::Ja => ("RabSou を表示", "RabSou を終了"),
            _ => ("显示兔搜", "退出兔搜"),
        };
        MenuBuilder::new(app)
            .text("show_search", show)
            .separator()
            .text("exit_search", exit)
            .build()
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub(super) struct Answers {
    pub verify: bool,
}
impl Default for Answers {
    fn default() -> Self {
        Self { verify: true }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
struct Guide {
    step: u8,
    finished: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Settings {
    #[serde(skip_serializing_if = "Option::is_none")]
    guide: Option<Guide>,
    #[serde(skip_serializing_if = "String::is_empty")]
    last_version: String,
    formats: indexer::Formats,
    pub search: crate::history::Preferences,
    pub answers: Answers,
    http: http::Config,
    language: Language,
    theme_color: ThemeColor,
    color_mode: ColorMode,
    // 由 WebView 报告的系统语言只在本次运行中有效。
    #[serde(skip)]
    system_language: Language,
    background: bool,
    silent_start: bool,
    tray_style: TrayStyle,
    hide_dock: bool,
    system_proxy: bool,
    disable_update_checks: bool,
    auto_update_checks: bool,
    hide_deep_prompt: bool,
    shortcut: String,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    warning: Option<&'static str>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            guide: None,
            last_version: String::new(),
            formats: Default::default(),
            search: Default::default(),
            answers: Default::default(),
            http: Default::default(),
            language: Default::default(),
            theme_color: Default::default(),
            color_mode: Default::default(),
            system_language: Default::default(),
            background: false,
            silent_start: false,
            tray_style: Default::default(),
            hide_dock: false,
            system_proxy: false,
            disable_update_checks: false,
            auto_update_checks: true,
            hide_deep_prompt: false,
            shortcut: String::new(),
            warning: None,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Patch {
    guide: Option<Guide>,
    formats: Option<indexer::Formats>,
    search: Option<crate::history::Preferences>,
    answers: Option<Answers>,
    language: Option<Language>,
    theme_color: Option<ThemeColor>,
    color_mode: Option<ColorMode>,
    mcp: Option<McpEdit>,
    background: Option<bool>,
    silent_start: Option<bool>,
    auto_start: Option<bool>,
    tray_style: Option<TrayStyle>,
    hide_dock: Option<bool>,
    system_proxy: Option<bool>,
    disable_update_checks: Option<bool>,
    auto_update_checks: Option<bool>,
    hide_deep_prompt: Option<bool>,
    shortcut: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct McpEdit {
    project_ids: Vec<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct McpSettings {
    project_ids: Vec<i64>,
    command: Option<String>,
}

fn mcp_command() -> Option<String> {
    let path = std::env::current_exe()
        .ok()?
        .with_file_name(format!("rabsou-mcp{}", std::env::consts::EXE_SUFFIX));
    path.is_file()
        .then(|| path.into_os_string().into_string().ok())?
}

#[tauri::command]
pub(super) fn get_mcp_settings(app: AppHandle) -> Result<McpSettings, &'static str> {
    let dir = super::data_dir(&app)?;
    let project_ids = if dir.join("main.db").is_file() {
        store::Reader::open(&dir)
            .and_then(|db| db.mcp_projects())
            .map_err(|_| "无法读取 MCP 授权")?
    } else {
        Default::default()
    };
    Ok(McpSettings {
        project_ids: project_ids.into_iter().collect(),
        command: mcp_command(),
    })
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

impl Settings {
    pub(super) fn portable(mut self) -> Self {
        self.guide = None;
        self.last_version.clear();
        self.auto_update_checks = false;
        self
    }

    fn startup(&mut self, has_projects: bool) {
        // 旧版曾提供全面禁用更新检查的设置，继续尊重这项选择。
        self.auto_update_checks &= !self.disable_update_checks;
        self.last_version = env!("CARGO_PKG_VERSION").to_owned();
        if self.guide.is_none_or(|s| !(1..=4).contains(&s.step)) {
            self.guide = Some(Guide {
                step: 1,
                finished: has_projects,
            });
        }
    }
    pub(super) fn locale(&self) -> Language {
        match self.language {
            Language::System => self.system_language,
            other => other,
        }
    }

    pub(super) fn import_patch(&self, same_platform: bool) -> Result<Patch, &'static str> {
        if same_platform {
            shortcut(&self.shortcut)?;
        }
        Ok(Patch {
            guide: None,
            formats: Some(self.formats.clone()),
            search: Some(self.search),
            answers: Some(self.answers),
            language: Some(self.language),
            theme_color: Some(self.theme_color),
            color_mode: Some(self.color_mode),
            mcp: None,
            background: Some(self.background),
            // 登录项和静默启动只由本机用户在设置中更改。
            auto_start: None,
            silent_start: None,
            system_proxy: Some(self.system_proxy),
            disable_update_checks: Some(self.disable_update_checks),
            // 自动联网的选择仅在本机生效。
            auto_update_checks: None,
            // 首轮提示由本机用户决定，导入备份时保留本机选择。
            hide_deep_prompt: None,
            tray_style: Some(self.tray_style),
            shortcut: same_platform.then(|| self.shortcut.clone()),
            hide_dock: (same_platform && cfg!(target_os = "macos")).then_some(self.hide_dock),
        })
    }

    fn tray_visible(&self) -> bool {
        self.background || self.silent_start || (cfg!(target_os = "macos") && self.hide_dock)
    }

    fn patched(&self, patch: Patch) -> Self {
        let disable_update_checks = patch
            .disable_update_checks
            .unwrap_or(self.disable_update_checks);
        Self {
            guide: patch.guide.or(self.guide),
            last_version: self.last_version.clone(),
            formats: patch.formats.unwrap_or_else(|| self.formats.clone()),
            search: patch.search.unwrap_or(self.search),
            answers: patch.answers.unwrap_or(self.answers),
            http: self.http,
            language: patch.language.unwrap_or(self.language),
            theme_color: patch.theme_color.unwrap_or(self.theme_color),
            color_mode: patch.color_mode.unwrap_or(self.color_mode),
            system_language: self.system_language,
            background: patch.background.unwrap_or(self.background),
            silent_start: patch.silent_start.unwrap_or(self.silent_start),
            system_proxy: patch.system_proxy.unwrap_or(self.system_proxy),
            disable_update_checks,
            auto_update_checks: !disable_update_checks
                && patch.auto_update_checks.unwrap_or(self.auto_update_checks),
            hide_deep_prompt: patch.hide_deep_prompt.unwrap_or(self.hide_deep_prompt),
            tray_style: patch.tray_style.unwrap_or(self.tray_style),
            hide_dock: patch.hide_dock.unwrap_or(self.hide_dock),
            shortcut: patch.shortcut.unwrap_or_else(|| self.shortcut.clone()),
            warning: None,
        }
    }
}

fn monochrome(icon: &Image<'_>) -> Image<'static> {
    let mut pixels = icon.rgba().to_vec();
    for pixel in pixels.chunks_exact_mut(4) {
        // 现有标志中，绿底的红通道为 17，兔子和圆点为 255。保留抗锯齿的过渡。
        let coverage = u16::from(pixel[0].saturating_sub(17)) * 255 / 238;
        if cfg!(target_os = "macos") {
            let alpha = (u16::from(pixel[3]) * coverage / 255) as u8;
            pixel.copy_from_slice(&[0, 0, 0, alpha]);
        } else {
            pixel[..3].fill(coverage as u8);
        }
    }
    Image::new_owned(pixels, icon.width(), icon.height())
}

fn opens_search(event: &TrayIconEvent) -> bool {
    matches!(
        event,
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        }
    )
}

fn tray(app: &AppHandle, settings: &Settings) -> tauri::Result<()> {
    let existing = app.tray_by_id(TRAY);
    if !settings.tray_visible() {
        return existing.map_or(Ok(()), |tray| tray.set_visible(false));
    }
    let icon = app
        .default_window_icon()
        .ok_or_else(|| std::io::Error::other("未找到图标"))?;
    let language = settings.locale();
    let menu = language.menu(app)?;
    if let Some(tray) = existing {
        tray.set_menu(Some(menu))?;
        tray.set_tooltip(Some(language.title()))?;
        match settings.tray_style {
            TrayStyle::Color => tray.set_icon(Some(settings.theme_color.icon(icon)))?,
            TrayStyle::Monochrome => tray.set_icon_templated(Some(monochrome(icon)))?,
        }
        return tray.set_visible(true);
    }
    let builder = TrayIconBuilder::with_id(TRAY);
    let builder = match settings.tray_style {
        TrayStyle::Color => builder.icon(settings.theme_color.icon(icon)),
        TrayStyle::Monochrome => builder.icon_templated(monochrome(icon)),
    };
    builder
        .tooltip(language.title())
        .menu(&menu)
        .show_menu_on_left_click(false)
        .show_menu_on_right_click(true)
        .on_tray_icon_event(|tray, event| {
            if opens_search(&event) {
                show(tray.app_handle());
            }
        })
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show_search" => show(app),
            "exit_search" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn apply_dock_policy(
    hidden: bool,
    current: Policy,
    set: impl FnOnce(Policy) -> bool,
) -> Result<(), &'static str> {
    let (target, error) = if hidden {
        (Policy::Accessory, "无法隐藏 Dock 图标")
    } else {
        (Policy::Regular, "无法恢复 Dock 图标")
    };
    if current == target || set(target) {
        Ok(())
    } else {
        Err(error)
    }
}

#[cfg(target_os = "macos")]
fn sync_dock(hidden: bool) -> Result<(), &'static str> {
    // tao 0.38 会跳过显示后一秒内的隐藏请求。直接核对并更新 AppKit 的实际策略。
    let main = objc2::MainThreadMarker::new().ok_or("无法更新菜单栏或托盘图标")?;
    let app = NSApplication::sharedApplication(main);
    apply_dock_policy(hidden, app.activationPolicy(), |policy| {
        app.setActivationPolicy(policy)
    })
}

#[cfg(target_os = "macos")]
fn sync_saved_dock(app: &AppHandle) {
    let state = app.state::<Mutex<Background>>();
    let hidden = state.lock().unwrap().settings.hide_dock;
    let _ = sync_dock(hidden);
}

fn apply_icons(app: &AppHandle, old: &Settings, new: &Settings) -> Result<(), &'static str> {
    // 隐藏 Dock 前确保菜单栏可用，反向切换时先恢复 Dock。
    #[cfg(target_os = "macos")]
    if old.hide_dock && !new.hide_dock {
        sync_dock(false)?;
    }
    let changed = old.locale() != new.locale();
    if changed && let Some(window) = app.get_webview_window("main") {
        window
            .set_title(new.locale().title())
            .map_err(|_| "无法更新窗口标题")?;
    }
    let recolor = old.theme_color != new.theme_color;
    if changed
        || old.tray_visible() != new.tray_visible()
        || old.tray_style != new.tray_style
        || (recolor && new.tray_visible() && new.tray_style == TrayStyle::Color)
    {
        tray(app, new).map_err(|_| "无法更新菜单栏或托盘图标")?;
    }
    if recolor {
        new.theme_color.apply_icon(app)?;
    }
    #[cfg(target_os = "macos")]
    if new.hide_dock {
        sync_dock(true)?;
    }
    Ok(())
}

// Tauri 开发模式在 setup 之后会写回默认 Dock 图标。
#[cfg(all(dev, target_os = "macos"))]
pub(super) fn restore_dev_icon(app: &AppHandle) {
    let color = get_settings(app.state()).theme_color;
    if color != ThemeColor::Default {
        let _ = color.apply_icon(app);
    }
}

pub(super) fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        *app.state::<super::Desktop>().wake.lock().unwrap() = Some(std::time::Instant::now());
        #[cfg(target_os = "macos")]
        {
            sync_saved_dock(app);
            let _ = app.show();
        }
        let _ = window.unminimize();
        // Windows 可从应用外隐藏窗口。先同步 tao 的可见标记，确保 show 会实际显示窗口。
        #[cfg(windows)]
        if matches!(window.is_visible(), Ok(false)) {
            let _ = window.hide();
        }
        let _ = window.show();
        let _ = window.set_focus();
        let _ = window.eval("window.dispatchEvent(new Event('rabsou-show'))");
    }
}

#[derive(Default)]
pub(super) struct Background {
    settings: Settings,
    key: Option<HotKey>,
    server: Option<egress::loopback::Server>,
}

// Windows 快捷键管理器持有窗口句柄。只在创建窗口的主线程上注册、注销和销毁。
thread_local! {
    static HOTKEYS: RefCell<Option<GlobalHotKeyManager>> = const { RefCell::new(None) };
}

fn register(key: HotKey) -> Result<(), &'static str> {
    HOTKEYS.with_borrow_mut(|manager| {
        if manager.is_none() {
            *manager = Some(GlobalHotKeyManager::new().map_err(|_| CONFLICT)?);
        }
        manager
            .as_ref()
            .unwrap()
            .register(key)
            .map_err(|_| CONFLICT)
    })
}

fn unregister(key: Option<HotKey>) {
    HOTKEYS.with_borrow(|manager| {
        if let (Some(manager), Some(key)) = (manager, key) {
            let _ = manager.unregister(key);
        }
    });
}

pub(super) fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    let mut state = Background::default();
    if let Ok(dir) = super::data_dir(&handle) {
        state.settings = read(&dir);
        let old = state.settings.clone();
        let has_projects = dir.join("main.db").is_file()
            && store::Reader::open(&dir)
                .and_then(|db| db.projects())
                .is_ok_and(|p| !p.items.is_empty());
        state.settings.startup(has_projects);
        if old != state.settings && save(&dir, &state.settings).is_err() {
            state.settings.warning = Some(SAVE);
        }
        http::restore(&dir, &mut state);
        let _ = store::user::User::open(&dir);
    }
    egress::set_system_proxy(state.settings.system_proxy);
    if state.settings.color_mode != ColorMode::System {
        handle.set_theme(state.settings.color_mode.theme());
    }
    if let Err(error) = apply_icons(&handle, &Settings::default(), &state.settings) {
        let _ = apply_icons(&handle, &state.settings, &Settings::default());
        state.settings.background = false;
        state.settings.silent_start = false;
        state.settings.hide_dock = false;
        state.settings.warning = Some(error);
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
        Ok(Some(key)) if register(key).is_ok() => state.key = Some(key),
        Ok(None) => {}
        _ => {
            state.settings.shortcut.clear();
            state.settings.warning = Some(CONFLICT);
        }
    }
    // 先建好托盘再决定是否显示窗口。图标创建失败时保留可访问的主窗口。
    let silent = state.settings.silent_start && app.tray_by_id(TRAY).is_some();
    app.manage(Mutex::new(state));
    if !silent && let Some(window) = app.get_webview_window("main") {
        window.show()?;
        let _ = window.set_focus();
    }
    Ok(())
}

pub(super) fn window_event(window: &tauri::Window, event: &tauri::WindowEvent) {
    if let tauri::WindowEvent::DragDrop(event) = event {
        let value = match event {
            tauri::DragDropEvent::Enter { paths, .. } if paths.len() == 1 && paths[0].is_dir() => {
                serde_json::json!({"enter":true})
            }
            tauri::DragDropEvent::Drop { paths, .. } if paths.len() == 1 => {
                serde_json::json!({"path":paths[0],"folder":paths[0].is_dir()})
            }
            tauri::DragDropEvent::Leave | tauri::DragDropEvent::Drop { .. } => {
                serde_json::Value::Null
            }
            _ => return,
        };
        if let Some(view) = window.get_webview_window(window.label()) {
            let _ = view.eval(format!(
                "window.dispatchEvent(new CustomEvent('rabsou-drop',{{detail:{value}}}))"
            ));
        }
    }
    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
        let state = window.state::<Mutex<Background>>();
        let background = state.lock().unwrap().settings.background;
        if background && window.hide().is_ok() {
            api.prevent_close();
            #[cfg(target_os = "macos")]
            sync_saved_dock(window.app_handle());
            if let Ok(session) = window.state::<super::Desktop>().display_session() {
                std::thread::spawn(move || session.release_pages());
            }
        }
    }
}

pub(super) fn shutdown(app: &AppHandle) {
    app.state::<super::Desktop>()
        .temporary
        .lock()
        .unwrap()
        .take();
    let mut state = app.state::<Mutex<Background>>().inner().lock().unwrap();
    state.server.take();
    let key = state.key.take();
    unregister(key);
    HOTKEYS.take();
}

#[tauri::command]
pub(super) fn set_system_language(
    app: AppHandle,
    state: State<'_, Mutex<Background>>,
    language: Language,
) -> Result<(), &'static str> {
    let mut state = state.lock().unwrap();
    let mut next = state.settings.clone();
    next.system_language = language;
    apply_icons(&app, &state.settings, &next)?;
    state.settings = next;
    Ok(())
}

#[tauri::command]
pub(super) fn get_settings(state: State<'_, Mutex<Background>>) -> Settings {
    state.lock().unwrap().settings.clone()
}

// 手动模式也会改变 WebView 感知的系统外观。预览时同步原生窗口，取消后由界面恢复。
#[tauri::command]
pub(super) fn preview_color_mode(app: AppHandle, mode: ColorMode) {
    app.set_theme(mode.theme());
}

#[tauri::command]
pub(super) async fn check_update(
    state: State<'_, Mutex<Background>>,
) -> Result<egress::update::Update, &'static str> {
    if state.lock().unwrap().settings.disable_update_checks {
        return Err("已关闭更新检查");
    }
    tauri::async_runtime::spawn_blocking(|| egress::update::check(env!("CARGO_PKG_VERSION")))
        .await
        .map_err(|_| "检查更新失败")?
}

#[derive(Serialize)]
pub(super) struct FormatSettings {
    rules: indexer::Formats,
    unknown: Vec<indexer::Unknown>,
    builtins: std::collections::BTreeMap<&'static str, &'static [&'static str]>,
}

#[tauri::command]
pub(super) fn formats_get(app: AppHandle) -> FormatSettings {
    let rules = get_settings(app.state()).formats;
    let desktop = app.state::<super::Desktop>();
    let project = desktop.session().ok().and_then(|s| s.status.project_id);
    let mut unknown = project
        .and_then(|id| desktop.unknown.lock().unwrap().get(&id).cloned())
        .unwrap_or_default();
    // 保存后，扫描完成前先从上次统计中移除已处理的扩展名。
    unknown.retain(|item| !rules.has_rule(&item.ext));
    let builtins = indexer::BUILTINS
        .iter()
        .map(|(kind, extensions)| (kind.parser(), *extensions))
        .collect();
    FormatSettings {
        rules,
        unknown,
        builtins,
    }
}

#[tauri::command]
pub(super) fn formats_set(
    app: AppHandle,
    rules: std::collections::BTreeMap<String, String>,
) -> Result<FormatSettings, &'static str> {
    let formats = indexer::Formats::try_from(rules)?;
    set_settings(
        app.clone(),
        Patch {
            formats: Some(formats),
            ..Default::default()
        },
    )?;
    Ok(formats_get(app))
}

#[tauri::command]
pub(super) fn set_settings(app: AppHandle, patch: Patch) -> Result<Settings, &'static str> {
    let (tx, rx) = mpsc::sync_channel(1);
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let _ = tx.send(apply_settings(handle, patch));
    })
    .map_err(|_| SAVE)?;
    rx.recv().map_err(|_| SAVE)?
}

// MCP 授权保存在项目库中。仅切换 MCP 时无需改写桌面偏好。
fn persist(
    dir: &Path,
    old: &Settings,
    new: &Settings,
    mcp: Option<McpEdit>,
) -> Result<(), &'static str> {
    if new != old {
        save(dir, new)?;
    }
    if let Some(edit) = mcp
        && store::projects::set_mcp_projects(dir, &edit.project_ids).is_err()
    {
        if new != old {
            save(dir, old)?;
        }
        return Err("无法保存 MCP 授权，请检查项目和索引库权限。");
    }
    Ok(())
}

fn apply_settings(app: AppHandle, mut patch: Patch) -> Result<Settings, &'static str> {
    let dir = super::data_dir(&app)?;
    let state = app.state::<Mutex<Background>>();
    let mut state = state.lock().unwrap();
    let mcp = patch.mcp.take();
    let auto_start = patch.auto_start.take();
    if mcp
        .as_ref()
        .is_some_and(|edit| !edit.project_ids.is_empty())
        && mcp_command().is_none()
    {
        return Err("未找到 MCP 程序，请重新安装完整的兔搜。");
    }
    let settings = state.settings.patched(patch);
    if settings.guide.is_some_and(|g| !(1..=4).contains(&g.step)) {
        return Err("引导步骤无效");
    }
    if !(1..=100).contains(&settings.search.near_default) {
        return Err("NEAR 距离须为 1 到 100 的整数");
    }
    let key = shortcut(&settings.shortcut)?;
    let changed = key != state.key;
    // 新组合注册成功并落盘后才释放旧键。发生冲突时旧组合仍可唤出。
    if changed && let Some(k) = key {
        register(k)?;
    }
    let result = apply_icons(&app, &state.settings, &settings).and_then(|()| {
        super::login::with_change(auto_start, || {
            persist(&dir, &state.settings, &settings, mcp)
        })
    });
    if let Err(error) = result {
        if changed {
            unregister(key);
        }
        let _ = apply_icons(&app, &settings, &state.settings);
        return Err(error);
    }
    if changed {
        unregister(state.key);
    }
    egress::set_system_proxy(settings.system_proxy);
    if state.settings.color_mode != settings.color_mode {
        app.set_theme(settings.color_mode.theme());
    }
    state.key = key;
    let formats_changed = state.settings.formats != settings.formats;
    state.settings = settings.clone();
    drop(state);
    if formats_changed
        && let Some(sender) = app
            .state::<super::Desktop>()
            .controller
            .lock()
            .unwrap()
            .as_mut()
    {
        // 即使控制通道正在重连，下一轮扫描也会重新读取已保存的映射。
        let _ = sender.send(indexer::Control::FormatsChanged);
    }
    let mut response = settings;
    response.warning = result?;
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_survives_partial_edits_restart_and_cross_platform_import() {
        let dir = tempfile::tempdir().unwrap();
        let old: Settings =
            serde_json::from_str(r#"{"background":true,"trayStyle":"monochrome"}"#).unwrap();
        assert_eq!(old.theme_color, ThemeColor::Default);
        assert_eq!(old.color_mode.theme(), None);
        let unknown: Settings = serde_json::from_str(
            r#"{"themeColor":"future","colorMode":"future","shortcut":"Ctrl+K"}"#,
        )
        .unwrap();
        assert_eq!(unknown.theme_color, ThemeColor::Default);
        assert_eq!(unknown.color_mode, ColorMode::System);
        assert_eq!(unknown.shortcut, "Ctrl+K");

        let next = old
            .patched(serde_json::from_str(r#"{"themeColor":"cyan","colorMode":"dark"}"#).unwrap());
        assert_eq!(next.tray_style, TrayStyle::Monochrome);
        assert_eq!(next.color_mode.theme(), Some(tauri::Theme::Dark));
        let edited = next.patched(serde_json::from_str(r#"{"language":"en"}"#).unwrap());
        save(dir.path(), &edited).unwrap();
        let restored = read(dir.path());
        assert_eq!(restored, edited);
        let imported = old.patched(restored.import_patch(false).unwrap());
        assert_eq!(imported.theme_color, ThemeColor::Cyan);
        assert_eq!(imported.color_mode, ColorMode::Dark);
        assert_eq!(imported.tray_style, TrayStyle::Monochrome);
        let light = imported.patched(serde_json::from_str(r#"{"colorMode":"light"}"#).unwrap());
        assert_eq!(light.color_mode.theme(), Some(tauri::Theme::Light));
        assert_eq!(light.theme_color, ThemeColor::Cyan);
        let reset = light.patched(
            serde_json::from_str(r#"{"themeColor":"default","colorMode":"system"}"#).unwrap(),
        );
        assert_eq!(reset.theme_color, ThemeColor::Default);
        assert_eq!(reset.color_mode.theme(), None);
    }

    #[test]
    fn answers_verify_by_default_and_remember_opt_out() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(settings.answers.verify);
        let edited =
            settings.patched(serde_json::from_str(r#"{"answers":{"verify":false}}"#).unwrap());
        let restored: Settings =
            serde_json::from_slice(&serde_json::to_vec(&edited).unwrap()).unwrap();
        assert!(!restored.answers.verify);
    }

    #[test]
    fn automatic_update_checks_default_on_and_remember_opt_out() {
        assert!(Settings::default().auto_update_checks);
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.auto_update_checks);
        let disabled = old.patched(serde_json::from_str(r#"{"autoUpdateChecks":false}"#).unwrap());
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), &disabled).unwrap();
        let mut saved = read(dir.path());
        saved.startup(true);
        assert!(!saved.auto_update_checks && !saved.disable_update_checks);
        assert!(!old.clone().portable().auto_update_checks);
        assert!(
            old.patched(saved.import_patch(true).unwrap())
                .auto_update_checks
        );
        assert!(
            !saved
                .patched(old.import_patch(false).unwrap())
                .auto_update_checks
        );
        let mut blocked: Settings =
            serde_json::from_str(r#"{"disableUpdateChecks":true}"#).unwrap();
        blocked.startup(true);
        assert!(!blocked.auto_update_checks);
        let enable = serde_json::from_str(r#"{"autoUpdateChecks":true}"#).unwrap();
        assert!(!blocked.patched(enable).auto_update_checks);
    }

    #[test]
    fn language_defaults_to_system_and_follows_portable_settings() {
        let mut old: Settings = serde_json::from_str(r#"{"background":true}"#).unwrap();
        assert_eq!(old.language, Language::System);
        old.system_language = Language::Ja;
        assert_eq!(old.locale(), Language::Ja);
        let explicit = old.patched(serde_json::from_str(r#"{"language":"zh-TW"}"#).unwrap());
        assert_eq!(explicit.locale(), Language::Traditional);
        assert_eq!(explicit.locale().title(), "兔搜");
        let data = serde_json::to_value(&explicit).unwrap();
        assert_eq!(data["language"], "zh-TW");
        assert!(data.get("systemLanguage").is_none());
        let restored = old.patched(explicit.import_patch(false).unwrap());
        assert_eq!(restored.locale(), Language::Traditional);
        let auto = restored.patched(serde_json::from_str(r#"{"language":"system"}"#).unwrap());
        assert_eq!(auto.locale(), Language::Ja);
        assert_eq!(auto.locale().title(), "RabSou");
        assert!(auto.background);
    }

    #[test]
    fn only_left_release_opens_search() {
        let click = |button, button_state| TrayIconEvent::Click {
            id: TRAY.into(),
            position: Default::default(),
            rect: Default::default(),
            button,
            button_state,
        };
        for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
            assert!(!opens_search(&click(button, MouseButtonState::Down)));
            assert_eq!(
                opens_search(&click(button, MouseButtonState::Up)),
                button == MouseButton::Left
            );
        }
    }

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
    fn old_settings_and_partial_edits_preserve_shortcut() {
        let old: Settings =
            serde_json::from_str(r#"{"background":true,"shortcut":"Alt+Space"}"#).unwrap();
        assert!(!old.hide_dock && !old.system_proxy && !old.disable_update_checks);
        assert_eq!(old.tray_style, TrayStyle::Color);
        let next = old.patched(
            serde_json::from_str(
                r#"{"trayStyle":"monochrome","hideDock":true,"systemProxy":true}"#,
            )
            .unwrap(),
        );
        assert_eq!(next.shortcut, old.shortcut);
        assert!(next.background && next.hide_dock && next.tray_visible());
        assert_eq!(next.tray_style, TrayStyle::Monochrome);
        let hidden = next.patched(serde_json::from_str(r#"{"background":false}"#).unwrap());
        assert!(next.system_proxy && hidden.system_proxy);
        assert_eq!(hidden.tray_visible(), cfg!(target_os = "macos"));
        assert!(!Settings::default().tray_visible());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn dock_follows_preferences_after_rapid_changes_and_external_reset() {
        let mut current = Policy::Accessory;
        for hidden in [false, true] {
            apply_dock_policy(hidden, current, |target| {
                current = target;
                true
            })
            .unwrap();
            assert_eq!(
                current,
                if hidden {
                    Policy::Accessory
                } else {
                    Policy::Regular
                }
            );
        }
        apply_dock_policy(true, current, |_| panic!("重复切换策略")).unwrap();
        // 保存的偏好仍为隐藏，系统策略已恢复为普通应用。
        apply_dock_policy(true, Policy::Regular, |target| target == Policy::Accessory).unwrap();
        assert_eq!(
            apply_dock_policy(true, Policy::Regular, |_| false),
            Err("无法隐藏 Dock 图标")
        );
        assert_eq!(
            apply_dock_policy(false, Policy::Accessory, |_| false),
            Err("无法恢复 Dock 图标")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn template_uses_rabbit_outline_without_the_colored_tile() {
        let icon = tauri::include_image!("icons/icon.png");
        let template = monochrome(&icon);
        let width = template.width() as usize;
        let alpha = |x: usize, y: usize| template.rgba()[(width * y + x) * 4 + 3];
        assert_eq!(alpha(width / 8, width / 2), 0);
        assert_eq!(alpha(width * 66 / 128, width * 65 / 128), 255);
        assert_eq!(alpha(width * 30 / 128, width * 70 / 128), 255);
        assert!(
            template
                .rgba()
                .chunks_exact(4)
                .all(|px| px[..3] == [0, 0, 0])
        );
        assert!(
            template
                .rgba()
                .chunks_exact(4)
                .any(|px| (1..255).contains(&px[3]))
        );
    }

    #[test]
    fn migration_preserves_platform_settings_only_on_a_different_system() {
        let local = Settings {
            shortcut: "Ctrl+Space".into(),
            hide_dock: true,
            ..Default::default()
        };
        let source = Settings {
            background: true,
            system_proxy: true,
            disable_update_checks: true,
            tray_style: TrayStyle::Monochrome,
            shortcut: "Alt+K".into(),
            ..Default::default()
        };
        let portable = local.patched(source.import_patch(false).unwrap());
        assert_eq!(portable.shortcut, local.shortcut);
        assert!(portable.hide_dock && portable.background && portable.system_proxy);
        assert_eq!(portable.tray_style, TrayStyle::Monochrome);
        let same = local.patched(source.import_patch(true).unwrap());
        assert!(same.system_proxy && same.disable_update_checks);
        assert_eq!(same.shortcut, source.shortcut);
        assert_eq!(same.hide_dock, !cfg!(target_os = "macos"));
        let invalid = Settings {
            shortcut: "bad".into(),
            ..Default::default()
        };
        assert!(invalid.import_patch(false).is_ok() && invalid.import_patch(true).is_err());
    }

    #[test]
    fn mcp_grant_is_local_and_failed_edits_restore_desktop_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        drop(store::Writer::create(path).unwrap());
        store::catalog::register(path, "sample", "disk", "reports", 1).unwrap();
        let grant = || store::Reader::open(path).unwrap().mcp_projects().unwrap();
        assert!(grant().is_empty());
        let old = Settings::default();
        let mut patch: Patch =
            serde_json::from_str(r#"{"background":true,"mcp":{"projectIds":[1]}}"#).unwrap();
        let edit = patch.mcp.take();
        let new = old.patched(patch);
        persist(path, &old, &new, edit).unwrap();
        assert_eq!(grant(), [1].into());
        assert_eq!(read(path), new);
        assert!(new.import_patch(true).unwrap().mcp.is_none());
        assert!(
            persist(
                path,
                &new,
                &old,
                Some(McpEdit {
                    project_ids: vec![1, 99]
                })
            )
            .is_err()
        );
        assert_eq!(read(path), new);
        assert_eq!(grant(), [1].into());
        persist(
            path,
            &new,
            &new,
            Some(McpEdit {
                project_ids: vec![],
            }),
        )
        .unwrap();
        assert!(grant().is_empty());
    }

    #[test]
    fn format_rules_survive_settings_edits_and_backup_import() {
        let dir = tempfile::tempdir().unwrap();
        let old: Settings = serde_json::from_str(r#"{"background":true}"#).unwrap();
        assert_eq!(old.formats, indexer::Formats::default());
        let patch: Patch =
            serde_json::from_str(r#"{"formats":{"nfo":"txt","log":"ignore"}}"#).unwrap();
        let next = old.patched(patch);
        assert!(next.background);
        save(dir.path(), &next).unwrap();
        assert_eq!(indexer::Formats::load(dir.path()).unwrap(), next.formats);
        let patched =
            read(dir.path()).patched(serde_json::from_str(r#"{"background":false}"#).unwrap());
        assert_eq!(patched.formats, next.formats);
        let imported = Settings::default().patched(next.import_patch(false).unwrap());
        assert_eq!(imported.formats, next.formats);
        assert!(serde_json::from_str::<Patch>(r#"{"formats":{"a":"b"}}"#).is_err());
    }

    #[test]
    fn startup_options_are_local_and_silent_start_keeps_a_tray_entry() {
        let old: Settings = serde_json::from_str(r#"{"background":false}"#).unwrap();
        assert!(!old.silent_start && !old.tray_visible());
        let patch: Patch =
            serde_json::from_str(r#"{"silentStart":true,"autoStart":true}"#).unwrap();
        assert_eq!(patch.auto_start, Some(true));
        let silent = old.patched(patch);
        assert!(silent.silent_start && silent.tray_visible() && !silent.background);
        let json = serde_json::to_value(&silent).unwrap();
        assert_eq!(json["silentStart"], true);
        assert!(json.get("autoStart").is_none());
        for same_platform in [true, false] {
            let import = silent.import_patch(same_platform).unwrap();
            assert!(import.silent_start.is_none() && import.auto_start.is_none());
            assert!(!old.patched(import).silent_start);
            assert!(
                silent
                    .patched(old.import_patch(same_platform).unwrap())
                    .silent_start
            );
        }
        let awake = silent.patched(serde_json::from_str(r#"{"silentStart":false}"#).unwrap());
        assert!(!awake.tray_visible());
    }

    #[test]
    fn deep_prompt_choice_survives_restart_edits_and_import() {
        let dir = tempfile::tempdir().unwrap();
        let old: Settings = serde_json::from_str(r#"{"background":true}"#).unwrap();
        assert!(!old.hide_deep_prompt);
        let hide = serde_json::from_str(r#"{"hideDeepPrompt":true}"#).unwrap();
        let next = old.patched(hide);
        assert!(next.background && next.hide_deep_prompt);
        save(dir.path(), &next).unwrap();
        let restored = read(dir.path());
        assert!(restored.hide_deep_prompt);
        assert!(
            restored
                .patched(old.import_patch(true).unwrap())
                .hide_deep_prompt
        );
        assert!(
            !old.patched(restored.import_patch(false).unwrap())
                .hide_deep_prompt
        );
    }

    #[test]
    fn guide_is_local_and_upgrades_remain_quiet() {
        let mut old = Settings::default();
        old.startup(true);
        assert!(old.guide.unwrap().finished);
        let mut new = Settings::default();
        new.startup(false);
        assert!(!new.guide.unwrap().finished);
        let incoming = new.clone().portable();
        let json = serde_json::to_value(&incoming).unwrap();
        assert!(json.get("guide").is_none() && json.get("lastVersion").is_none());
        let edited = old.patched(incoming.import_patch(true).unwrap());
        assert_eq!(edited.guide, old.guide);
        new.guide = Some(Guide {
            step: 3,
            finished: false,
        });
        let mut resumed: Settings =
            serde_json::from_value(serde_json::to_value(&new).unwrap()).unwrap();
        resumed.startup(true);
        assert_eq!(resumed.guide, new.guide);
    }

    #[test]
    fn settings_round_trip_and_recover_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()), Settings::default());
        let settings = Settings {
            guide: None,
            last_version: String::new(),
            formats: Default::default(),
            search: Default::default(),
            answers: Answers { verify: false },
            http: Default::default(),
            language: Language::Ja,
            theme_color: ThemeColor::Purple,
            color_mode: ColorMode::Dark,
            system_language: Language::System,
            background: true,
            silent_start: true,
            system_proxy: true,
            disable_update_checks: true,
            auto_update_checks: false,
            hide_deep_prompt: true,
            tray_style: TrayStyle::Monochrome,
            hide_dock: true,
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
