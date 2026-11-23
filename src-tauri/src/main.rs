//! FitGal-DL's desktop app: the Tauri shell around `fitgal-core`.
//!
//! The shell only starts things up and passes messages: commands validate
//! input and call the core, and all download logic lives in the core crate.

// Release builds on Windows are GUI apps: no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod error;
mod logging;
mod settings;
mod setup;
mod state;

use tauri::{AppHandle, Manager};

/// Brings the main window to the front, e.g. when a second copy of the app is started.
fn focus_main_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    for result in [window.unminimize(), window.show(), window.set_focus()] {
        if let Err(error) = result {
            tracing::warn!(%error, "could not focus the main window");
        }
    }
}

fn main() {
    tauri::Builder::default()
        // Registered first: a second copy of the app exits inside this plugin,
        // before any setup, so it creates no log file and no queue.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            focus_main_window(app);
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(setup::setup)
        .invoke_handler(tauri::generate_handler![commands::snapshot])
        .run(tauri::generate_context!())
        .expect("the Tauri app should run");
}
