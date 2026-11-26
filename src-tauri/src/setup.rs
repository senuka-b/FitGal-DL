//! Startup, in the order the app needs it: app-data folder, logging,
//! settings, resolver, queue, settings owner, shared state.
//!
//! This is startup code, so it may fail loudly. A bad settings file or
//! queue file is reported to the user in a dialog and the app then exits,
//! rather than running with data it does not understand.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fitgal_core::download::{ReqwestFetcher, RetryPolicy};
use fitgal_core::import::fetcher::PageFetcher;
use fitgal_core::queue::worker::{WindowControl, spawn_resolver_worker};
use fitgal_core::queue::{QueueConfig, QueueHandle, spawn_queue};
use fitgal_core::resolve::LazyResolver;
use fitgal_core::store::{Settings, app_data_dir, load_settings};
use fitgal_core::window::SystemClock;
use tauri::{App, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use crate::bridge::spawn_bridge;
use crate::logging::init_logging;
use crate::settings::{SettingsHandle, spawn_settings_owner};
use crate::shutdown::{ShutdownTrigger, spawn_shutdown};
use crate::state::{AppState, LogGuard, MAIN_WINDOW};

/// What starting the resolver worker and the queue produced.
struct Core {
    queue: QueueHandle,
    pages: PageFetcher,
    window: WindowControl,
    /// The resolver worker. It ends once the queue lets go of its client, and
    /// then hands back the resolver so the browser can be closed.
    worker: JoinHandle<LazyResolver>,
}

/// Tauri's `setup` hook.
pub fn setup(app: &mut App) -> Result<(), Box<dyn Error>> {
    let data_dir: PathBuf = app_data_dir()?;
    std::fs::create_dir_all(&data_dir)?;
    app.manage(LogGuard {
        _writer: init_logging(&data_dir),
    });
    tracing::info!(data_dir = %data_dir.display(), "starting");

    let settings: Settings = match load_settings(&data_dir) {
        Ok(settings) => settings,
        Err(error) => {
            abort_startup(app, &format!("The settings could not be read: {error}."));
            return Ok(());
        }
    };
    let (settings_sender, settings_receiver) = watch::channel(settings.clone());

    let core: Core = match start_core(&data_dir, &settings, settings_receiver) {
        Ok(core) => core,
        Err(error) => {
            abort_startup(app, &format!("The app could not start: {error}."));
            return Ok(());
        }
    };
    let settings_handle: SettingsHandle =
        spawn_settings_owner(data_dir, settings_sender, core.queue.clone());
    // Subscribe before the state is managed, so no event is missed once the
    // page can call a command.
    let bridge: tauri::async_runtime::JoinHandle<()> = spawn_bridge(
        app.handle().clone(),
        core.queue.subscribe(),
        settings_handle.subscribe(),
    );
    let shutdown: ShutdownTrigger = spawn_shutdown(
        app.handle().clone(),
        core.queue.clone(),
        core.worker,
        bridge,
    );
    app.manage(AppState {
        queue: core.queue,
        pages: core.pages,
        settings: settings_handle,
        window: core.window,
        shutdown,
    });
    Ok(())
}

/// Starts the resolver worker and the queue. Both spawn tasks, so this runs
/// inside Tauri's async runtime. The browser is not launched here: the lazy
/// resolver starts it at the first resolve.
fn start_core(
    data_dir: &Path,
    settings: &Settings,
    settings_receiver: watch::Receiver<Settings>,
) -> Result<Core, Box<dyn Error>> {
    tauri::async_runtime::block_on(async {
        let (events, worker_events) = mpsc::unbounded_channel();
        let resolver = LazyResolver::new(settings_receiver, data_dir.to_path_buf());
        let (client, worker) = spawn_resolver_worker(resolver, events);
        let window: WindowControl = client.window_control();
        let queue: QueueHandle = spawn_queue(QueueConfig {
            state_dir: data_dir.to_path_buf(),
            max_concurrent: settings.max_concurrent,
            fetcher: ReqwestFetcher::new()?,
            retry: RetryPolicy::default(),
            resolver: client,
            worker_events,
            save_counter: None,
            schedule: settings.schedule,
            clock: Arc::new(SystemClock),
            // Task 8 wires these from the settings file.
            extractor: Arc::new(fitgal_core::extract::ToolExtractor::new()),
            auto_extract: true,
            extract_target: fitgal_core::extract::ExtractTarget::Subfolder,
        })
        .await?;
        Ok(Core {
            queue,
            pages: PageFetcher::new()?,
            window,
            worker,
        })
    })
}

/// Tells the user why the app cannot start, hides the window, and exits
/// once the dialog is closed.
fn abort_startup(app: &App, message: &str) {
    tracing::error!(message, "startup failed");
    if let Some(window) = app.get_webview_window(MAIN_WINDOW)
        && let Err(error) = window.hide()
    {
        tracing::warn!(%error, "could not hide the main window");
    }
    let handle = app.handle().clone();
    app.dialog()
        .message(message)
        .title("FitGal-DL")
        .kind(MessageDialogKind::Error)
        .show(move |_| handle.exit(1));
}
