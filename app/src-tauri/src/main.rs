// SPDX-License-Identifier: AGPL-3.0-only
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("应用启动失败");
    std::process::ExitCode::SUCCESS
}
