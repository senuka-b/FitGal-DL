//! Clean shutdown: stop the queue, then the library, close the browser, then exit.
//!
//! Closing the window or asking the app to exit does not quit at once. It
//! sends a request to the shutdown task, which pauses every download, saves
//! the queue, saves the library (the play time of a running game is added),
//! closes the browser and only then ends the app. The whole thing
//! is capped at [`SHUTDOWN_CAP`]; past that the app exits anyway, because a
//! hung browser must not keep it alive. A second request while shutting down
//! changes nothing.

use std::time::Duration;

use fitgal_core::library::LibraryHandle;
use fitgal_core::queue::{QueueError, QueueHandle};
use fitgal_core::resolve::{BrowserLauncher, LazyResolver};
use tauri::AppHandle;
use tauri::async_runtime::JoinHandle;
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use tokio::sync::mpsc;
use tokio::time::timeout;

/// The longest the app waits for the queue and browser to stop.
pub const SHUTDOWN_CAP: Duration = Duration::from_secs(10);

/// Asks the shutdown task to start. Cheap to clone.
#[derive(Clone)]
pub struct ShutdownTrigger {
    sender: mpsc::Sender<()>,
}

impl ShutdownTrigger {
    /// Requests a shutdown. Only the first request counts: the channel holds
    /// one message, so later requests are dropped.
    pub fn request(&self) {
        // A full channel means a shutdown is already requested; a closed one
        // means it is already over. Either way there is nothing to do.
        let _ = self.sender.try_send(());
    }
}

/// The trigger and the receiver the shutdown task waits on.
fn shutdown_channel() -> (ShutdownTrigger, mpsc::Receiver<()>) {
    let (sender, receiver) = mpsc::channel(1);
    (ShutdownTrigger { sender }, receiver)
}

/// Stops the queue, then the library, waits for the resolver worker to hand
/// the resolver back, and closes the browser. Returns the queue's result; a
/// library or browser that fails to stop is only logged.
pub async fn stop_all(
    queue: &QueueHandle,
    library: &LibraryHandle,
    worker: tokio::task::JoinHandle<LazyResolver>,
) -> Result<(), QueueError> {
    stop_with(queue, library, worker).await
}

/// [`stop_all`] for any launcher, so tests can use a fake browser.
async fn stop_with<L: BrowserLauncher>(
    queue: &QueueHandle,
    library: &LibraryHandle,
    worker: tokio::task::JoinHandle<LazyResolver<L>>,
) -> Result<(), QueueError> {
    let result: Result<(), QueueError> = queue.shutdown().await.map(|_interrupted| ());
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

/// Starts the shutdown task and returns the trigger that wakes it. After the
/// stop it aborts the event bridge and exits the app with code 0.
pub fn spawn_shutdown(
    app: AppHandle,
    queue: QueueHandle,
    library: LibraryHandle,
    worker: tokio::task::JoinHandle<LazyResolver>,
    bridge: JoinHandle<()>,
) -> ShutdownTrigger {
    let (trigger, mut requests) = shutdown_channel();
    tauri::async_runtime::spawn(async move {
        if requests.recv().await.is_none() {
            return;
        }
        tracing::info!("shutting down");
        match timeout(SHUTDOWN_CAP, stop_all(&queue, &library, worker)).await {
            Err(_) => tracing::error!("shutdown took longer than the cap; exiting anyway"),
            Ok(Err(error)) => {
                tracing::error!(%error, "the queue did not shut down cleanly");
                if error == QueueError::SaveFailed {
                    warn_save_failed(&app).await;
                }
            }
            Ok(Ok(())) => {}
        }
        bridge.abort();
        app.exit(0);
    });
    trigger
}

/// Tells the user the last save failed. The dialog blocks, so it runs on a
/// blocking thread.
async fn warn_save_failed(app: &AppHandle) {
    let app: AppHandle = app.clone();
    let shown = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .message("The download list could not be saved. Recent changes may be lost.")
            .title("FitGal-DL")
            .kind(MessageDialogKind::Error)
            .blocking_show()
    })
    .await;
    if let Err(error) = shown {
        tracing::warn!(%error, "the save-failed dialog did not run");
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

        let result = tokio::time::timeout(SHUTDOWN_CAP, stop_with(&queue, &library, worker)).await;

        assert_eq!(result, Ok(Ok(())));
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

        assert_eq!(requests.recv().await, Some(()));
        assert_eq!(requests.recv().await, None);
    }
}
