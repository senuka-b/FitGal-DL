//! Clean shutdown: stop the queue, then the library, close the browser, then exit.
//!
//! Closing the window or asking the app to exit does not quit at once. It
//! sends a request to the shutdown task, which pauses every download, saves
//! the queue, saves the library (the play time of a running game is added),
//! closes the browser and only then ends the app. The whole thing
//! is capped at [`SHUTDOWN_CAP`]; past that the app exits anyway, because a
//! hung browser must not keep it alive. A second request while shutting down
//! changes nothing.
//!
//! A request may also ask to install an update once the app has stopped. The
//! installer runs only after the queue saved cleanly: it may replace this very
//! program, so `state.json` must already be on disk. The files that were
//! running are written to a resume note first, so the next start can go on.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::bridge::BridgeFlush;
use fitgal_core::library::LibraryHandle;
use fitgal_core::queue::{FileId, QueueError, QueueHandle};
use fitgal_core::resolve::{BrowserLauncher, LazyResolver};
use fitgal_core::store::resume_note::save_resume_note;
use tauri::AppHandle;
use tauri::async_runtime::JoinHandle;
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use tokio::sync::mpsc;
use tokio::time::timeout;

/// The longest the app waits for the queue and browser to stop.
pub const SHUTDOWN_CAP: Duration = Duration::from_secs(10);

/// Installs an update and, where needed, restarts the app. It returns only on
/// failure, or on Windows, where the process is ending anyway.
pub type Installer = Box<dyn FnOnce() -> Result<(), String> + Send>;

/// What the app does once everything has stopped.
pub enum ShutdownThen {
    /// Just exit.
    Exit,
    /// Install the update, if the queue saved cleanly; otherwise just exit.
    InstallUpdate(Installer),
}

/// Asks the shutdown task to start. Cheap to clone; clones share one
/// "already requested" flag.
#[derive(Clone)]
pub struct ShutdownTrigger {
    sender: mpsc::Sender<ShutdownThen>,
    /// Set by the first request. The channel alone cannot tell: its slot frees
    /// as soon as the shutdown task reads the message.
    requested: Arc<AtomicBool>,
}

impl ShutdownTrigger {
    /// Requests a shutdown. Only the first request, of either kind, counts;
    /// later ones do nothing.
    pub fn request(&self) {
        if self.requested.swap(true, Ordering::AcqRel) {
            return;
        }
        // A closed channel means the shutdown task is already gone.
        let _ = self.sender.try_send(ShutdownThen::Exit);
    }

    /// Requests a shutdown that ends by running `installer`. Returns false if
    /// a shutdown was already requested, even one the task has begun to
    /// handle (the installer is then dropped unused).
    pub fn request_install(&self, installer: Installer) -> bool {
        if self.requested.swap(true, Ordering::AcqRel) {
            return false;
        }
        self.sender
            .try_send(ShutdownThen::InstallUpdate(installer))
            .is_ok()
    }
}

/// The trigger and the receiver the shutdown task waits on.
fn shutdown_channel() -> (ShutdownTrigger, mpsc::Receiver<ShutdownThen>) {
    let (sender, receiver) = mpsc::channel(1);
    let requested = Arc::new(AtomicBool::new(false));
    (ShutdownTrigger { sender, requested }, receiver)
}

/// How stopping the queue went.
#[derive(Debug)]
enum StopOutcome {
    /// Saved cleanly; holds the files that were running or queued.
    Saved(Vec<FileId>),
    /// The final save of `state.json` failed.
    SaveFailed,
    /// The queue failed in some other way.
    OtherError,
    /// The stop took longer than [`SHUTDOWN_CAP`].
    TimedOut,
}

/// What to do after the stop.
#[derive(Debug, PartialEq, Eq)]
enum AfterStop {
    /// Exit quietly.
    Exit,
    /// Tell the user the save failed, then exit (a normal exit).
    WarnSaveThenExit,
    /// An update was requested but the save was not confirmed: tell the user
    /// it was skipped, then exit without installing.
    WarnUpdateSkippedThenExit,
    /// Write the resume note, then run the installer.
    WriteNoteAndInstall,
}

/// Decides what follows the stop. Only a clean save may lead to an install:
/// without `state.json` on disk the installer must not run, and the user is told.
fn after_stop(wants_install: bool, stop: &StopOutcome) -> AfterStop {
    match (wants_install, stop) {
        (true, StopOutcome::Saved(_)) => AfterStop::WriteNoteAndInstall,
        (true, _) => AfterStop::WarnUpdateSkippedThenExit,
        (false, StopOutcome::SaveFailed) => AfterStop::WarnSaveThenExit,
        (false, _) => AfterStop::Exit,
    }
}

/// Stops the queue, then the library, waits for the resolver worker to hand
/// the resolver back, and closes the browser. Returns the files that were
/// running or queued; a library or browser that fails to stop is only logged.
pub async fn stop_all(
    queue: &QueueHandle,
    library: &LibraryHandle,
    worker: tokio::task::JoinHandle<LazyResolver>,
    flush: &BridgeFlush,
) -> Result<Vec<FileId>, QueueError> {
    stop_with(queue, library, worker, flush).await
}

/// [`stop_all`] for any launcher, so tests can use a fake browser.
async fn stop_with<L: BrowserLauncher>(
    queue: &QueueHandle,
    library: &LibraryHandle,
    worker: tokio::task::JoinHandle<LazyResolver<L>>,
    flush: &BridgeFlush,
) -> Result<Vec<FileId>, QueueError> {
    let result: Result<Vec<FileId>, QueueError> = queue.shutdown().await;
    // The bridge may still hold queue events, such as the end of a move whose
    // library paths it has yet to rebase; the library must not stop before.
    flush.flush().await;
    // The library goes after the queue: it only saves what it holds.
    if let Err(error) = library.shutdown().await {
        tracing::error!(%error, "the library did not shut down cleanly");
    }
    // The worker ends once the queue manager has dropped its client.
    match worker.await {
        Ok(resolver) => {
            if let Err(error) = resolver.close().await {
                tracing::warn!(%error, "the browser did not close cleanly");
            }
        }
        Err(error) => tracing::error!(%error, "the resolver worker failed"),
    }
    result
}

/// Seconds since the Unix epoch; a clock set before it reads as 0.
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Starts the shutdown task and returns the trigger that wakes it. After the
/// stop it aborts the event bridge and exits the app with code 0, or runs the
/// update installer first when one was requested and the queue saved cleanly.
pub fn spawn_shutdown(
    app: AppHandle,
    queue: QueueHandle,
    library: LibraryHandle,
    worker: tokio::task::JoinHandle<LazyResolver>,
    bridge: JoinHandle<()>,
    flush: BridgeFlush,
    data_dir: PathBuf,
) -> ShutdownTrigger {
    let (trigger, mut requests) = shutdown_channel();
    tauri::async_runtime::spawn(async move {
        let Some(then) = requests.recv().await else {
            return;
        };
        let installer: Option<Installer> = match then {
            ShutdownThen::Exit => None,
            ShutdownThen::InstallUpdate(installer) => Some(installer),
        };
        tracing::info!(install = installer.is_some(), "shutting down");
        let stop: StopOutcome =
            match timeout(SHUTDOWN_CAP, stop_all(&queue, &library, worker, &flush)).await {
                Err(_) => {
                    tracing::error!("shutdown took longer than the cap; exiting anyway");
                    StopOutcome::TimedOut
                }
                Ok(Err(QueueError::SaveFailed)) => {
                    tracing::error!("the queue did not shut down cleanly: the final save failed");
                    StopOutcome::SaveFailed
                }
                Ok(Err(error)) => {
                    tracing::error!(%error, "the queue did not shut down cleanly");
                    StopOutcome::OtherError
                }
                Ok(Ok(files)) => StopOutcome::Saved(files),
            };
        match (after_stop(installer.is_some(), &stop), stop, installer) {
            (AfterStop::WriteNoteAndInstall, StopOutcome::Saved(files), Some(installer)) => {
                write_resume_note(&data_dir, files).await;
                bridge.abort();
                run_installer(&app, installer).await;
            }
            (AfterStop::WarnSaveThenExit, ..) => {
                warn_save_failed(&app).await;
                bridge.abort();
            }
            (AfterStop::WarnUpdateSkippedThenExit, ..) => {
                warn_update_skipped(&app).await;
                bridge.abort();
            }
            _ => bridge.abort(),
        }
        app.exit(0);
    });
    trigger
}

/// Saves the files to start again after the update. A failure is only logged:
/// the update still goes ahead, and the files simply stay paused.
async fn write_resume_note(data_dir: &Path, files: Vec<FileId>) {
    let dir: PathBuf = data_dir.to_path_buf();
    let saved =
        tauri::async_runtime::spawn_blocking(move || save_resume_note(&dir, &files, unix_now()))
            .await;
    match saved {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::error!(%error, "the resume note was not saved"),
        Err(error) => tracing::error!(%error, "the resume note task failed"),
    }
}

/// Runs the installer on a blocking thread. If it comes back with an error,
/// tells the user; the caller then exits the app.
async fn run_installer(app: &AppHandle, installer: Installer) {
    let outcome = tauri::async_runtime::spawn_blocking(installer).await;
    let message: String = match outcome {
        Ok(Ok(())) => return,
        Ok(Err(message)) => message,
        Err(error) => error.to_string(),
    };
    tracing::error!(%message, "the update could not be installed");
    show_error(
        app,
        "The update could not be installed. FitGal-DL will close; start it again to keep using the current version.",
    )
    .await;
}

/// Tells the user the last save failed.
async fn warn_save_failed(app: &AppHandle) {
    show_error(
        app,
        "The download list could not be saved. Recent changes may be lost.",
    )
    .await;
}

/// Tells the user the update was skipped because the save was not confirmed.
async fn warn_update_skipped(app: &AppHandle) {
    show_error(
        app,
        "The update was not installed because the download list could not be confirmed saved. It will be offered again at the next start.",
    )
    .await;
}

/// Shows a blocking error dialog on a blocking thread.
async fn show_error(app: &AppHandle, message: &'static str) {
    let app: AppHandle = app.clone();
    let shown = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .message(message)
            .title("FitGal-DL")
            .kind(MessageDialogKind::Error)
            .blocking_show()
    })
    .await;
    if let Err(error) = shown {
        tracing::warn!(%error, "the error dialog did not run");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use fitgal_core::download::{ReqwestFetcher, RetryPolicy};
    use fitgal_core::error::ResolveError;
    use fitgal_core::library::{LibraryError, LibraryOptions, spawn_library};
    use fitgal_core::links::{ParsedLink, parse_link};
    use fitgal_core::queue::worker::spawn_resolver_worker;
    use fitgal_core::queue::{FileStatus, Origin, QueueConfig, QueueHandle, spawn_queue};
    use fitgal_core::resolve::{
        BrowserLauncher, ChromeOptions, LazyResolver, LinkResolver, Resolved,
    };
    use fitgal_core::store::{STATE_FILE, Settings};
    use tempfile::TempDir;
    use tokio::sync::{mpsc, watch};

    /// A browser whose resolve never finishes, like a page waiting for a click.
    struct HangingBrowser;

    impl LinkResolver for HangingBrowser {
        async fn resolve(&mut self, _link: &ParsedLink) -> Result<Resolved, ResolveError> {
            std::future::pending().await
        }
    }

    /// Records whether the fake browser was launched and closed.
    struct RecordingLauncher {
        launched: Arc<AtomicBool>,
        closed: Arc<AtomicBool>,
    }

    impl BrowserLauncher for RecordingLauncher {
        type Browser = HangingBrowser;

        async fn launch(&self, _options: ChromeOptions) -> Result<HangingBrowser, ResolveError> {
            self.launched.store(true, Ordering::SeqCst);
            Ok(HangingBrowser)
        }

        fn is_alive(&self, _browser: &HangingBrowser) -> bool {
            true
        }

        async fn close(&self, _browser: HangingBrowser) -> Result<(), ResolveError> {
            self.closed.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    #[tokio::test]
    async fn shutdown_returns_the_resolver_after_the_queue_stops() {
        let dir = TempDir::new().unwrap();
        let (_sender, receiver) = watch::channel(Settings::default());
        let launched = Arc::new(AtomicBool::new(false));
        let closed = Arc::new(AtomicBool::new(false));
        let launcher = RecordingLauncher {
            launched: Arc::clone(&launched),
            closed: Arc::clone(&closed),
        };
        let resolver = LazyResolver::with_launcher(launcher, receiver, dir.path().into());
        let (events, worker_events) = mpsc::unbounded_channel();
        let (client, worker) = spawn_resolver_worker(resolver, events);
        let queue: QueueHandle = spawn_queue(QueueConfig {
            state_dir: dir.path().to_path_buf(),
            max_concurrent: 3,
            fetcher: ReqwestFetcher::new().unwrap(),
            retry: RetryPolicy::default(),
            resolver: client,
            worker_events,
            save_counter: None,
            schedule: fitgal_core::window::Schedule::default(),
            clock: std::sync::Arc::new(fitgal_core::window::SystemClock),
            extractor: std::sync::Arc::new(fitgal_core::extract::ToolExtractor::new()),
            auto_extract: false,
            extract_target: fitgal_core::extract::ExtractTarget::Subfolder,
        })
        .await
        .unwrap();
        let link = parse_link("https://fuckingfast.co/abc#a.rar").unwrap();
        let game = queue
            .add_game(
                "Game".into(),
                dir.path().join("game"),
                vec![link],
                Origin::Pasted,
                Vec::new(),
            )
            .await
            .unwrap();
        queue
            .start(fitgal_core::queue::Target::Game(game))
            .await
            .unwrap();
        wait_until_resolving(&queue).await;
        wait_until_launched(&launched).await;

        let library = spawn_library(crate::setup::library_config(
            dir.path(),
            LibraryOptions::default(),
        ))
        .await
        .unwrap();

        let result = tokio::time::timeout(
            SHUTDOWN_CAP,
            stop_with(&queue, &library, worker, &BridgeFlush::detached()),
        )
        .await;

        let interrupted = result.unwrap().unwrap();
        assert_eq!(interrupted.len(), 1);
        assert!(dir.path().join(STATE_FILE).exists());
        assert!(launched.load(Ordering::SeqCst));
        assert!(closed.load(Ordering::SeqCst));
        // The library stopped too: it no longer answers.
        assert_eq!(library.snapshot().await, Err(LibraryError::Stopped));
    }

    /// Polls the queue until the first file holds a slot and is resolving.
    async fn wait_until_resolving(queue: &QueueHandle) {
        for _ in 0..200 {
            let snapshot = queue.snapshot().await.unwrap();
            if snapshot.games[0].files[0].status == FileStatus::Resolving {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the file never started resolving");
    }

    /// Polls until the fake browser has been launched.
    async fn wait_until_launched(launched: &AtomicBool) {
        for _ in 0..200 {
            if launched.load(Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the browser was never launched");
    }

    #[tokio::test]
    async fn a_second_request_does_not_start_a_second_shutdown() {
        let (trigger, mut requests) = shutdown_channel();

        trigger.request();
        trigger.request();
        drop(trigger);

        assert!(matches!(requests.recv().await, Some(ShutdownThen::Exit)));
        assert!(requests.recv().await.is_none());
    }

    #[tokio::test]
    async fn an_install_after_the_request_was_taken_is_refused() {
        let (trigger, mut requests) = shutdown_channel();

        trigger.request();
        assert!(matches!(requests.recv().await, Some(ShutdownThen::Exit)));
        let accepted: bool = trigger.request_install(Box::new(|| Ok(())));

        assert!(!accepted);
    }

    #[tokio::test]
    async fn first_request_wins_exit_then_install() {
        let (trigger, mut requests) = shutdown_channel();

        trigger.request();
        let accepted: bool = trigger.request_install(Box::new(|| Ok(())));
        drop(trigger);

        assert!(!accepted);
        assert!(matches!(requests.recv().await, Some(ShutdownThen::Exit)));
        assert!(requests.recv().await.is_none());
    }

    #[test]
    fn after_stop_installs_only_after_a_clean_save() {
        let saved = || StopOutcome::Saved(vec![]);
        assert_eq!(after_stop(true, &saved()), AfterStop::WriteNoteAndInstall);
        assert_eq!(
            after_stop(true, &StopOutcome::SaveFailed),
            AfterStop::WarnUpdateSkippedThenExit
        );
        assert_eq!(
            after_stop(true, &StopOutcome::TimedOut),
            AfterStop::WarnUpdateSkippedThenExit
        );
        assert_eq!(
            after_stop(true, &StopOutcome::OtherError),
            AfterStop::WarnUpdateSkippedThenExit
        );
        assert_eq!(after_stop(false, &StopOutcome::TimedOut), AfterStop::Exit);
        assert_eq!(after_stop(false, &StopOutcome::OtherError), AfterStop::Exit);
        assert_eq!(after_stop(false, &saved()), AfterStop::Exit);
        assert_eq!(
            after_stop(false, &StopOutcome::SaveFailed),
            AfterStop::WarnSaveThenExit
        );
    }
}
