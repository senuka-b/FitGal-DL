//! Build script: generates Tauri's context and the permission for each of
//! the app's own commands, so the capability file can allow them one by one.

use tauri_build::{AppManifest, Attributes};

/// Every command the webview may call. Keep in step with `generate_handler!`
/// in `main.rs` and with `capabilities/default.json`.
const COMMANDS: &[&str] = &[
    "snapshot",
    "parse_links",
    "add_game",
    "start",
    "pause",
    "retry",
    "redownload",
    "remove",
    "get_settings",
    "set_settings",
    "open_folder",
    "show_browser",
];

fn main() {
    tauri_build::try_build(Attributes::new().app_manifest(AppManifest::new().commands(COMMANDS)))
        .expect("failed to run the Tauri build script");
}
