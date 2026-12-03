//! What the commands share: cheap-to-clone handles.
//!
//! Nothing here is behind a lock. Each handle talks to a task that owns its
//! data (the queue, the library, the settings owner, the resolver worker).

use fitgal_core::import::fetcher::PageFetcher;
use fitgal_core::library::LibraryHandle;
use fitgal_core::library::page_cover::PageCovers;
use fitgal_core::queue::QueueHandle;
use fitgal_core::queue::worker::WindowControl;
use fitgal_core::steam::SteamClient;
use tracing_appender::non_blocking::WorkerGuard;

use crate::settings::SettingsHandle;
use crate::shutdown::ShutdownTrigger;
use crate::updater::UpdaterHandle;

/// The label of the app's one window (`tauri.conf.json`).
pub const MAIN_WINDOW: &str = "main";

/// The app's shared state, managed by Tauri and handed to every command.
pub struct AppState {
    /// Talks to the download queue.
    pub queue: QueueHandle,
    /// Talks to the library (checks, setup, install folder, play time, cover).
    pub library: LibraryHandle,
    /// Fetches FitGirl posts and pastes for the page import.
    pub pages: PageFetcher,
    /// Limits how many page covers are fetched at once.
    pub page_covers: PageCovers,
    /// Asks Steam for launch programs; only the Look up command uses it.
    pub steam: SteamClient,
    /// Reads and changes the settings.
    pub settings: SettingsHandle,
    /// Asks the resolver worker to show the browser window.
    pub window: WindowControl,
    /// Asks the shutdown task to stop the queue, the library and the browser, then exit.
    pub shutdown: ShutdownTrigger,
    /// Asks the updater task for the update state and starts its download or install.
    pub updater: UpdaterHandle,
}

/// Keeps the log writer alive for the app's whole life. Managed on its own,
/// because nothing but its `Drop` matters.
pub struct LogGuard {
    /// Flushes the log file when dropped.
    pub _writer: WorkerGuard,
}
