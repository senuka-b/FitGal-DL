//! The commands the webview can call. Each validates input, calls
//! `fitgal-core` and maps errors through [`AppError`]; none holds logic.

use fitgal_core::queue::QueueSnapshot;
use tauri::State;

use crate::error::AppError;
use crate::state::AppState;

/// A copy of everything the queue holds.
#[tauri::command]
pub async fn snapshot(state: State<'_, AppState>) -> Result<QueueSnapshot, AppError> {
    Ok(state.queue.snapshot().await?)
}
