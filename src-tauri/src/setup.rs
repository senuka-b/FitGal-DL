//! Startup, in the order the app needs it: app-data folder, logging,
//! settings, resolver, queue, library, settings owner, shared state.
//!
//! This is startup code, so it may fail loudly. A bad settings file or
//! queue file is reported to the user in a dialog and the app then exits,
//! rather than running with data it does not understand.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fitgal_core::download::{ReqwestFetcher, RetryPolicy};
use fitgal_core::extract::ToolExtractor;
use fitgal_core::import::fetcher::PageFetcher;
use fitgal_core::library::page_cover::PageCovers;
use fitgal_core::library::runner::TokioRunner;
use fitgal_core::library::{LibraryConfig, LibraryHandle, LibraryOptions, spawn_library};
use fitgal_core::queue::worker::{WindowControl, spawn_resolver_worker};
use fitgal_core::queue::{
    FileId, FileStatus, QueueConfig, QueueHandle, QueueSnapshot, Target, spawn_queue,
};
use fitgal_core::resolve::LazyResolver;
use fitgal_core::steam::SteamClient;
use fitgal_core::store::resume_note::take_resume_note;
use fitgal_core::store::{Settings, app_data_dir, load_settings};
use fitgal_core::window::SystemClock;
use tauri::{App, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use crate::bridge::{rebase_recovered_move, spawn_bridge};
use crate::logging::init_logging;
use crate::settings::{SettingsHandle, library_options, spawn_settings_owner};
use crate::shutdown::{ShutdownTrigger, spawn_shutdown, unix_now};
use crate::state::{AppState, LogGuard, MAIN_WINDOW};
use crate::updater::{UpdaterHandle, spawn_updater};

/// What starting the resolver worker and the queue produced.
struct Core {
    queue: QueueHandle,
    library: LibraryHandle,
    pages: PageFetcher,
    steam: SteamClient,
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
    crate::hypr::place_main_window();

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
    // An update that stopped downloads leaves a note; start those files again.
    let interrupted: Vec<FileId> = take_resume_note(&data_dir, unix_now());
    if !interrupted.is_empty() {
        let queue: QueueHandle = core.queue.clone();
        tauri::async_runtime::spawn(async move { resume_after_update(&queue, interrupted).await });
    }
    // A crash after a move's save may have left the library's paths on the
    // old folder; point them at the new one (a rebase is safe to repeat).
    if let Some(recovered) = core.queue.recovered_move().cloned() {
        let library: LibraryHandle = core.library.clone();
        tauri::async_runtime::spawn(async move {
            rebase_recovered_move(&library, &recovered).await;
        });
    }
    let data_dir_for_shutdown: PathBuf = data_dir.clone();
    let settings_handle: SettingsHandle = spawn_settings_owner(
        data_dir,
        settings_sender,
        core.queue.clone(),
        core.library.clone(),
    );
    // The bridge subscribes before the state is managed, so no event is
    // missed once the page can call a command.
    let (bridge, bridge_flush) = spawn_bridge(
        app.handle().clone(),
        core.queue.clone(),
        core.library.clone(),
        settings_handle.subscribe(),
    );
    let shutdown: ShutdownTrigger = spawn_shutdown(
        app.handle().clone(),
        core.queue.clone(),
        core.library.clone(),
        core.worker,
        bridge,
        bridge_flush,
        data_dir_for_shutdown,
    );
    let updater: UpdaterHandle = spawn_updater(app.handle().clone(), shutdown.clone());
    app.manage(AppState {
        queue: core.queue,
        library: core.library,
        pages: core.pages,
        page_covers: PageCovers::new(),
        steam: core.steam,
        settings: settings_handle,
        window: core.window,
        shutdown,
        updater,
    });
    Ok(())
}

/// Starts the resolver worker, the queue and the library. All spawn tasks, so
/// this runs inside Tauri's async runtime. The browser is not launched here:
/// the lazy resolver starts it at the first resolve.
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
            extractor: Arc::new(ToolExtractor::new()),
            auto_extract: settings.auto_extract,
            extract_target: settings.extract_target,
        })
        .await?;
        let library: LibraryHandle =
            spawn_library(library_config(data_dir, library_options(settings))).await?;
        Ok(Core {
            queue,
            library,
            pages: PageFetcher::new()?,
            steam: SteamClient::new()?,
            window,
            worker,
        })
    })
}

/// The listed files that are paused right now. The update note lists files that
/// were running or queued when the app stopped; the queue saves them as paused.
/// A file the user changed since, or one that no longer exists, is left alone.
fn files_to_resume(snapshot: &QueueSnapshot, listed: &[FileId]) -> Vec<FileId> {
    snapshot
        .games
        .iter()
        .flat_map(|game| &game.files)
        .filter(|file| file.status == FileStatus::Paused && listed.contains(&file.id))
        .map(|file| file.id)
        .collect()
}

/// Starts again the files an update interrupted. Errors are only logged.
async fn resume_after_update(queue: &QueueHandle, files: Vec<FileId>) {
    let snapshot: QueueSnapshot = match queue.snapshot().await {
        Ok(snapshot) => snapshot,
        Err(error) => {
            tracing::warn!(%error, "could not read the queue to resume after the update");
            return;
        }
    };
    for id in files_to_resume(&snapshot, &files) {
        if let Err(error) = queue.start(Target::File(id)).await {
            tracing::warn!(%error, "could not resume a file after the update");
        }
    }
}

/// The library's start-up configuration: real processes, the real `PATH`, the
/// user's home folder and (on Windows) the Program Files folders.
pub fn library_config(data_dir: &Path, options: LibraryOptions) -> LibraryConfig {
    LibraryConfig {
        data_dir: data_dir.to_path_buf(),
        runner: Arc::new(TokioRunner),
        options,
        is_windows: cfg!(windows),
        lookup: Arc::new(find_on_path),
        home: directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf()),
        program_files: program_files_dirs(),
    }
}

/// The first file called `name` in the folders of `PATH`.
fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
    find_in_dirs(&dirs, name)
}

/// The first file called `name` in `dirs`, searched in order.
fn find_in_dirs(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter()
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// The Windows `%ProgramFiles%` folders; empty where the variables do not exist.
fn program_files_dirs() -> Vec<PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;
    use fitgal_core::extract::{DeleteMode, Extraction};
    use fitgal_core::queue::state::GameStatus;
    use fitgal_core::queue::{FileView, GameId, GameView};
    use tempfile::TempDir;

    /// A file view with only the id and status that matter here.
    fn file_view(game_id: GameId, status: FileStatus) -> FileView {
        FileView {
            id: FileId::new(),
            game_id,
            filename: "a.rar".into(),
            link_id: "x".into(),
            status,
            bytes_done: 0,
            bytes_total: None,
            attempts: 0,
            last_error: None,
        }
    }

    #[test]
    fn resume_starts_only_paused_listed_files() {
        let game_id = GameId::new();
        let paused = file_view(game_id, FileStatus::Paused);
        let done = file_view(game_id, FileStatus::Done);
        let waiting = file_view(game_id, FileStatus::WaitingForSchedule);
        let unlisted_paused = file_view(game_id, FileStatus::Paused);
        let listed: Vec<FileId> = vec![paused.id, done.id, FileId::new(), waiting.id];
        let snapshot = QueueSnapshot {
            games: vec![GameView {
                id: game_id,
                name: "Game".into(),
                folder: PathBuf::from("/tmp/game"),
                created_at: 0,
                status: GameStatus::Paused,
                bytes_done: 0,
                bytes_total: None,
                files: vec![paused.clone(), done, waiting, unlisted_paused],
                file_groups: vec![],
                origin: None,
                release: None,
                scheduled: false,
                extraction: Extraction::NotStarted,
                delete_archives: false,
                delete_mode: DeleteMode::default(),
                moving: None,
                left_out: Vec::new(),
                left_out_groups: Vec::new(),
            }],
            max_concurrent: 3,
            resolver_waiting: None,
        };

        assert_eq!(files_to_resume(&snapshot, &listed), vec![paused.id]);
    }

    #[test]
    fn a_program_is_found_in_the_first_folder_that_has_it() {
        let first = TempDir::new().unwrap();
        let second = TempDir::new().unwrap();
        std::fs::write(second.path().join("wine"), b"x").unwrap();
        std::fs::write(first.path().join("other"), b"x").unwrap();
        let dirs: Vec<PathBuf> = vec![first.path().to_path_buf(), second.path().to_path_buf()];

        assert_eq!(
            find_in_dirs(&dirs, "wine"),
            Some(second.path().join("wine"))
        );
        assert_eq!(find_in_dirs(&dirs, "missing"), None);
    }

    #[test]
    fn a_folder_with_the_name_is_not_a_program() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join("wine")).unwrap();

        assert_eq!(find_in_dirs(&[dir.path().to_path_buf()], "wine"), None);
    }
}
