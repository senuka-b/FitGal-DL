//! Desktop notifications: a file needs a click in the browser, an
//! extraction ended, and a file check ended.

use tauri::AppHandle;
use tauri_plugin_notification::NotificationExt;

use crate::bridge::{ExtractNotice, LibraryNotice};

/// Tells the user a file needs a click in the browser window. A failure is
/// logged and dropped: a missed notification must never stop the app.
pub fn waiting_for_click(app: &AppHandle) {
    let result = app
        .notification()
        .builder()
        .title("FitGal-DL")
        .body("A file needs you: click the check in the browser window.")
        .show();
    if let Err(error) = result {
        tracing::warn!(%error, "could not show the notification");
    }
}

/// Tells the user an extraction ended. The text holds the game's name and
/// the outcome only (no password, no paths). A failure to show is logged and dropped.
pub fn extraction_finished(app: &AppHandle, notice: &ExtractNotice) {
    let body: String = if notice.succeeded {
        format!("{} is unpacked.", notice.game)
    } else {
        format!(
            "{} could not be unpacked. Open the app for details.",
            notice.game
        )
    };
    let result = app
        .notification()
        .builder()
        .title("FitGal-DL")
        .body(body)
        .show();
    if let Err(error) = result {
        tracing::warn!(%error, "could not show the notification");
    }
}

/// Tells the user a file check ended. The text holds the game's name and the
/// outcome only (no paths, no file names). A failure to show is logged and dropped.
pub fn library_check_finished(app: &AppHandle, notice: &LibraryNotice) {
    let body: String = if notice.passed {
        format!("{}: Ready to install.", notice.game)
    } else {
        format!(
            "{}: Files do not match. Open the app for details.",
            notice.game
        )
    };
    let result = app
        .notification()
        .builder()
        .title("FitGal-DL")
        .body(body)
        .show();
    if let Err(error) = result {
        tracing::warn!(%error, "could not show the notification");
    }
}
