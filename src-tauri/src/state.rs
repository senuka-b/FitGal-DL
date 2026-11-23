//! What the commands share: cheap-to-clone handles and immutable paths.
//!
//! Nothing here is behind a lock. Each handle talks to a task that owns its
//! data (the queue, the settings owner, the resolver worker).

#![allow(dead_code, reason = "read by commands added in the commands step")]

use fitgal_core::queue::QueueHandle;
use fitgal_core::queue::worker::WindowControl;
use std::path::PathBuf;
use tracing_appender::non_blocking::WorkerGuard;

use crate::settings::SettingsHandle;

/// The app's shared state, managed by Tauri and handed to every command.
pub struct AppState {
    /// Talks to the download queue.
    pub queue: QueueHandle,
    /// Reads and changes the settings.
    pub settings: SettingsHandle,
    /// Asks the resolver worker to show the browser window.
    pub window: WindowControl,
    /// The app-data folder (`state.json`, `settings.json`, logs, browser profile).
    pub data_dir: PathBuf,
}

/// Keeps the log writer alive for the app's whole life. Managed on its own,
/// because nothing but its `Drop` matters.
pub struct LogGuard(pub WorkerGuard);
