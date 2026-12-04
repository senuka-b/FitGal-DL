//! Build script: generates Tauri's context and the permission for each of
//! the app's own commands, so the capability file can allow them one by one.

use tauri_build::{AppManifest, Attributes};

/// Every command the webview may call. Keep in step with `generate_handler!`
/// in `main.rs` and with `capabilities/default.json`.
const COMMANDS: &[&str] = &[
    "snapshot",
    "parse_links",
    "fetch_page",
    "browse_search",
    "browse_list",
    "browse_post",
    "browse_image",
    "add_game",
    "set_game_scheduled",
    "extract",
    "cancel_extract",
    "set_game_delete_archives",
    "set_game_delete_mode",
    "start",
    "pause",
    "retry",
    "redownload",
    "remove",
    "bulk_action",
    "replace_link",
    "add_links",
    "edit_files",
    "get_settings",
    "set_settings",
    "open_folder",
    "show_browser",
    "library_snapshot",
    "library_probe",
    "library_verify",
    "library_cancel_verify",
    "library_install_anyway",
    "library_launch_setup",
    "library_mark_installed",
    "library_set_install_folder",
    "library_set_executable",
    "library_clear_executable",
    "library_play",
    "library_set_launch",
    "library_runners",
    "library_set_cover",
    "library_clear_cover",
    "library_cover",
    "add_local_games",
    "scan_folder",
    "game_folder_for_exe",
    "path_kinds",
    "move_game_folder",
    "cancel_move",
    "steam_lookup",
    "update_status",
    "download_update",
    "install_update",
    "open_release_page",
];

/// Where the built frontend goes, relative to this crate (`frontendDist` in
/// `tauri.conf.json`).
const FRONTEND_DIST: &str = "../dist";

fn main() {
    // Tauri's context macro needs the frontend folder to exist. Creating it
    // here lets `cargo clippy` and `cargo test` run on a fresh checkout
    // without a `pnpm build` first. A real build overwrites it.
    std::fs::create_dir_all(FRONTEND_DIST).expect("the frontend folder should be creatable");
    println!("cargo:rerun-if-changed={FRONTEND_DIST}");

    tauri_build::try_build(Attributes::new().app_manifest(AppManifest::new().commands(COMMANDS)))
        .expect("failed to run the Tauri build script");
}
