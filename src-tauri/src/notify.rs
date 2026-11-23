//! Desktop notifications. Only one exists: a file needs a click in the browser.

use tauri::AppHandle;
use tauri_plugin_notification::NotificationExt;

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
