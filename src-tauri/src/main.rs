//! FitGal-DL's desktop app: the Tauri shell around `fitgal-core`.
//!
//! The shell only starts things up and passes messages: commands validate
//! input and call the core, and all download logic lives in the core crate.

// Release builds on Windows are GUI apps: no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge;
mod commands;
mod error;
mod hypr;
mod logging;
mod notify;
mod settings;
mod setup;
mod shutdown;
mod state;
mod updater;

use tauri::{AppHandle, Manager, RunEvent, WindowEvent};

use crate::state::{AppState, MAIN_WINDOW};

/// Brings the main window to the front, e.g. when a second copy of the app is started.
fn focus_main_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    for result in [window.unminimize(), window.show(), window.set_focus()] {
        if let Err(error) = result {
            tracing::warn!(%error, "could not focus the main window");
        }
    }
}

/// Turns "close the window" and "exit the app" into a clean shutdown.
///
/// Without the app state (startup failed) there is nothing to stop, so those
/// requests go through. Our own `app.exit(..)` carries an exit code and also
/// goes through; that is how the shutdown task ends the app.
fn handle_run_event(app: &AppHandle, event: RunEvent) {
    match event {
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::CloseRequested { api, .. },
            ..
        } if label == MAIN_WINDOW => {
            let Some(state) = app.try_state::<AppState>() else {
                return;
            };
            api.prevent_close();
            if let Some(window) = app.get_webview_window(MAIN_WINDOW)
                && let Err(error) = window.hide()
            {
                tracing::warn!(%error, "could not hide the main window");
            }
            state.shutdown.request();
        }
        RunEvent::ExitRequested {
            code: None, api, ..
        } => {
            if let Some(state) = app.try_state::<AppState>() {
                api.prevent_exit();
                state.shutdown.request();
            }
        }
        _ => {}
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
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(setup::setup)
        .invoke_handler(tauri::generate_handler![
            commands::snapshot,
            commands::parse_links,
            commands::fetch_page,
            commands::browse_search,
            commands::browse_list,
            commands::browse_post,
            commands::browse_image,
            commands::add_game,
            commands::set_game_scheduled,
            commands::extract,
            commands::cancel_extract,
            commands::set_game_delete_archives,
            commands::set_game_delete_mode,
            commands::start,
            commands::pause,
            commands::retry,
            commands::redownload,
            commands::remove,
            commands::bulk_action,
            commands::replace_link,
            commands::add_links,
            commands::edit_files,
            commands::get_settings,
            commands::set_settings,
            commands::open_folder,
            commands::show_browser,
            commands::library_snapshot,
            commands::library_probe,
            commands::library_verify,
            commands::library_cancel_verify,
            commands::library_install_anyway,
            commands::library_launch_setup,
            commands::library_mark_installed,
            commands::library_set_install_folder,
            commands::library_set_executable,
            commands::library_clear_executable,
            commands::library_play,
            commands::library_set_launch,
            commands::library_runners,
            commands::library_set_cover,
            commands::library_clear_cover,
            commands::library_cover,
            commands::add_local_games,
            commands::scan_folder,
            commands::game_folder_for_exe,
            commands::path_kinds,
            commands::move_game_folder,
            commands::cancel_move,
            commands::steam_lookup,
            commands::update_status,
            commands::download_update,
            commands::install_update,
            commands::open_release_page,
        ])
        .build(tauri::generate_context!())
        .expect("the Tauri app should build")
        .run(handle_run_event);
}
