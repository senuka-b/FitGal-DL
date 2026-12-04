//! The settings owner: the one task that writes `settings.json`.
//!
//! Settings are written by one task only, so two saves can never race. A
//! change request goes to the owner through a channel. The owner clamps the
//! values, saves them atomically (on a blocking thread, as it is file I/O),
//! publishes them on a `watch` channel for readers such as the lazy resolver,
//! and tells the queue when the download limit, the download window or the
//! extraction options changed, and the library when its options changed. A
//! failed save changes nothing: nothing is published and the old settings stay
//! in force.

use std::path::{Path, PathBuf};

use directories::{BaseDirs, UserDirs};
use fitgal_core::extract::ExtractTarget;
use fitgal_core::library::{LibraryHandle, LibraryOptions};
use fitgal_core::queue::QueueHandle;
use fitgal_core::store::{Settings, save_settings};
use fitgal_core::window::Schedule;
use tokio::sync::{mpsc, oneshot, watch};

use crate::error::AppError;

/// The folder inside the OS downloads folder where new games are suggested.
const DOWNLOAD_FOLDER_NAME: &str = "FitGal-DL";

/// How many change requests may wait for the owner. Requests come from one
/// settings form, so a small buffer is plenty.
const REQUEST_BUFFER: usize = 4;

/// One request to the owner: the wanted settings and where to send the result.
struct ChangeRequest {
    wanted: Settings,
    reply: oneshot::Sender<Result<Settings, AppError>>,
}

/// How the rest of the app reads and changes the settings. Cheap to clone.
#[derive(Clone)]
pub struct SettingsHandle {
    current: watch::Receiver<Settings>,
    requests: mpsc::Sender<ChangeRequest>,
}

impl SettingsHandle {
    /// The settings in force right now.
    pub fn get(&self) -> Settings {
        self.current.borrow().clone()
    }

    /// A receiver that sees every published change of the settings.
    pub fn subscribe(&self) -> watch::Receiver<Settings> {
        self.current.clone()
    }

    /// Asks the owner to clamp, save and apply `wanted`. Returns the settings
    /// that are now in force, or why they could not be saved.
    pub async fn set(&self, wanted: Settings) -> Result<Settings, AppError> {
        let (reply, answer) = oneshot::channel();
        self.requests
            .send(ChangeRequest { wanted, reply })
            .await
            .map_err(|_| app_stopping())?;
        answer.await.map_err(|_| app_stopping())?
    }
}

/// The error for a request that reaches a settings owner that has ended.
fn app_stopping() -> AppError {
    AppError::new("app_stopping", "The app is closing.")
}

/// Starts the owner task. `current` already holds the settings loaded at
/// startup; the owner is the only one that sends on it from now on. `dir` is
/// the app-data folder that holds `settings.json`.
pub fn spawn_settings_owner(
    dir: PathBuf,
    current: watch::Sender<Settings>,
    queue: QueueHandle,
    library: LibraryHandle,
) -> SettingsHandle {
    let (requests, receiver) = mpsc::channel(REQUEST_BUFFER);
    let handle = SettingsHandle {
        current: current.subscribe(),
        requests,
    };
    tauri::async_runtime::spawn(run_owner(dir, current, queue, library, receiver));
    handle
}

/// Handles change requests one at a time until every handle is dropped.
async fn run_owner(
    dir: PathBuf,
    current: watch::Sender<Settings>,
    queue: QueueHandle,
    library: LibraryHandle,
    mut requests: mpsc::Receiver<ChangeRequest>,
) {
    while let Some(request) = requests.recv().await {
        let result = apply_change(&dir, &current, &queue, &library, request.wanted).await;
        // The caller may have given up waiting; nothing to do then.
        let _ = request.reply.send(result);
    }
}

/// Clamps and saves `wanted`; only after the save succeeds is it published
/// and, if the limit, the download window, the extraction options or the
/// library options changed, sent to the queue or the library.
async fn apply_change(
    dir: &Path,
    current: &watch::Sender<Settings>,
    queue: &QueueHandle,
    library: &LibraryHandle,
    wanted: Settings,
) -> Result<Settings, AppError> {
    let clamped: Settings = wanted.clamped();
    save_off_thread(dir.to_path_buf(), clamped.clone()).await?;

    let old: Settings = current.borrow().clone();
    let old_limit: usize = old.max_concurrent;
    let old_schedule: Schedule = old.schedule;
    current.send_replace(clamped.clone());
    if clamped.max_concurrent != old_limit
        && let Err(error) = queue.set_max_concurrent(clamped.max_concurrent).await
    {
        tracing::warn!(%error, "could not tell the queue the new download limit");
    }
    if clamped.schedule != old_schedule
        && let Err(error) = queue.set_schedule(clamped.schedule).await
    {
        tracing::warn!(%error, "could not tell the queue the new download window");
    }
    if let Some((auto_extract, target)) = changed_extract_options(&old, &clamped)
        && let Err(error) = queue.set_extract_options(auto_extract, target).await
    {
        tracing::warn!(%error, "could not tell the queue the new extraction options");
    }
    if let Some(options) = changed_library_options(&old, &clamped)
        && let Err(error) = library.set_options(options).await
    {
        tracing::warn!(%error, "could not tell the library the new options");
    }
    Ok(clamped)
}

/// The extraction options to send to the queue, if `new` differs from `old`
/// in either of them.
fn changed_extract_options(old: &Settings, new: &Settings) -> Option<(bool, ExtractTarget)> {
    (old.auto_extract != new.auto_extract || old.extract_target != new.extract_target)
        .then_some((new.auto_extract, new.extract_target))
}

/// The library's options as the settings hold them.
pub fn library_options(settings: &Settings) -> LibraryOptions {
    LibraryOptions {
        verify_after_extract: settings.verify_after_extract,
        wine_prefix: settings.wine_prefix.clone(),
        proton_path: settings.proton_path.clone(),
    }
}

/// The library options to send, if `new` differs from `old` in any of them.
fn changed_library_options(old: &Settings, new: &Settings) -> Option<LibraryOptions> {
    let options: LibraryOptions = library_options(new);
    (library_options(old) != options).then_some(options)
}

/// Runs `save_settings` on a blocking thread so file I/O never stalls the runtime.
async fn save_off_thread(dir: PathBuf, settings: Settings) -> Result<(), AppError> {
    let joined = tauri::async_runtime::spawn_blocking(move || save_settings(&dir, &settings)).await;
    match joined {
        Ok(saved) => Ok(saved?),
        Err(error) => {
            tracing::error!(%error, "the settings save task failed");
            Err(AppError::new(
                "settings_save_failed",
                "The settings could not be saved.",
            ))
        }
    }
}

/// The OS downloads folder plus `FitGal-DL`, or `None` if no home folder is known.
pub fn default_download_root() -> Option<PathBuf> {
    let downloads: PathBuf =
        match UserDirs::new().and_then(|dirs| dirs.download_dir().map(PathBuf::from)) {
            Some(dir) => dir,
            None => BaseDirs::new()?.home_dir().join("Downloads"),
        };
    Some(downloads.join(DOWNLOAD_FOLDER_NAME))
}

/// Where new games are suggested: the setting, else the default.
pub fn download_root(settings: &Settings) -> Option<PathBuf> {
    settings
        .download_root
        .clone()
        .or_else(default_download_root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fitgal_core::download::{ReqwestFetcher, RetryPolicy};
    use fitgal_core::library::spawn_library;
    use fitgal_core::queue::worker::spawn_resolver_worker;
    use fitgal_core::queue::{QueueConfig, QueueHandle, spawn_queue};
    use fitgal_core::resolve::LazyResolver;
    use fitgal_core::store::{Settings, load_settings};
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;
    use tokio::sync::{mpsc, watch};

    /// A real queue, library and settings owner in `dir`. The browser is never launched.
    async fn start(dir: &Path, initial: Settings) -> (QueueHandle, SettingsHandle) {
        let (sender, receiver) = watch::channel(initial.clone());
        let (events, worker_events) = mpsc::unbounded_channel();
        let resolver = LazyResolver::new(receiver, dir.to_path_buf());
        let (client, _worker) = spawn_resolver_worker(resolver, events);
        let queue = spawn_queue(QueueConfig {
            state_dir: dir.to_path_buf(),
            max_concurrent: initial.max_concurrent,
            fetcher: ReqwestFetcher::new().unwrap(),
            retry: RetryPolicy::default(),
            resolver: client,
            worker_events,
            save_counter: None,
            schedule: initial.schedule,
            clock: std::sync::Arc::new(fitgal_core::window::SystemClock),
            extractor: std::sync::Arc::new(fitgal_core::extract::ToolExtractor::new()),
            auto_extract: false,
            extract_target: fitgal_core::extract::ExtractTarget::Subfolder,
        })
        .await
        .unwrap();
        let library = spawn_library(crate::setup::library_config(dir, library_options(&initial)))
            .await
            .unwrap();
        let handle = spawn_settings_owner(dir.to_path_buf(), sender, queue.clone(), library);
        (queue, handle)
    }

    #[tokio::test]
    async fn set_clamps_saves_publishes_and_applies_the_limit() {
        let dir = TempDir::new().unwrap();
        let (queue, handle) = start(dir.path(), Settings::default()).await;
        let mut published = handle.subscribe();

        let returned = handle
            .set(Settings {
                max_concurrent: 99,
                token_wait_secs: 0,
                ..Settings::default()
            })
            .await
            .unwrap();

        assert_eq!(returned.max_concurrent, 8);
        assert_eq!(returned.token_wait_secs, 1);
        assert_eq!(load_settings(dir.path()).unwrap(), returned);
        assert_eq!(handle.get(), returned);
        assert!(published.has_changed().unwrap());
        assert_eq!(*published.borrow_and_update(), returned);
        assert_eq!(queue.snapshot().await.unwrap().max_concurrent, 8);
    }

    #[tokio::test]
    async fn set_sends_a_changed_download_window_to_the_queue_and_saves_it() {
        use fitgal_core::queue::{FileStatus, Origin, Target};

        let dir = TempDir::new().unwrap();
        // A window with no days never opens, so the scheduled file waits and
        // nothing is resolved: the browser is never launched.
        let never_open = Schedule {
            enabled: true,
            start_minute: 0,
            end_minute: 300,
            days: [false; 7],
        };
        let initial = Settings {
            schedule: never_open,
            ..Settings::default()
        };
        let (queue, handle) = start(dir.path(), initial).await;
        let links =
            vec![fitgal_core::links::parse_link("https://fuckingfast.co/abc#a.rar").unwrap()];
        let game = queue
            .add_game(
                "G".to_string(),
                dir.path().join("g"),
                links,
                Origin::Pasted,
                Vec::new(),
            )
            .await
            .unwrap();
        queue.set_game_scheduled(game, true).await.unwrap();
        queue.start(Target::All).await.unwrap();
        let before = queue.snapshot().await.unwrap();
        assert_eq!(
            before.games[0].files[0].status,
            FileStatus::WaitingForSchedule
        );

        // Switching the window off must reach the queue: a waiting file
        // of a scheduled game is then paused.
        let returned = handle.set(Settings::default()).await.unwrap();

        let after = queue.snapshot().await.unwrap();
        assert_eq!(after.games[0].files[0].status, FileStatus::Paused);
        assert_eq!(returned.schedule, Schedule::default());
        assert_eq!(
            load_settings(dir.path()).unwrap().schedule,
            Schedule::default()
        );
    }

    #[test]
    fn extract_options_are_sent_only_when_they_changed() {
        use fitgal_core::extract::ExtractTarget;

        let old = Settings::default();
        let same = old.clone();
        let auto_off = Settings {
            auto_extract: false,
            ..old.clone()
        };
        let in_place = Settings {
            extract_target: ExtractTarget::InPlace,
            ..old.clone()
        };

        assert_eq!(changed_extract_options(&old, &same), None);
        assert_eq!(
            changed_extract_options(&old, &auto_off),
            Some((false, ExtractTarget::Subfolder))
        );
        assert_eq!(
            changed_extract_options(&old, &in_place),
            Some((true, ExtractTarget::InPlace))
        );
    }

    #[test]
    fn library_options_are_sent_only_when_they_changed() {
        let old = Settings::default();
        let same = old.clone();
        let verify_off = Settings {
            verify_after_extract: false,
            ..old.clone()
        };
        let prefix = Settings {
            wine_prefix: Some(PathBuf::from("/pfx")),
            ..old.clone()
        };
        let proton = Settings {
            proton_path: Some(PathBuf::from("/proton")),
            ..old.clone()
        };

        assert_eq!(changed_library_options(&old, &same), None);
        assert_eq!(
            changed_library_options(&old, &verify_off),
            Some(LibraryOptions {
                verify_after_extract: false,
                wine_prefix: None,
                proton_path: None,
            })
        );
        assert_eq!(
            changed_library_options(&old, &prefix).and_then(|options| options.wine_prefix),
            Some(PathBuf::from("/pfx"))
        );
        assert_eq!(
            changed_library_options(&old, &proton).and_then(|options| options.proton_path),
            Some(PathBuf::from("/proton"))
        );
    }

    #[tokio::test]
    async fn set_saves_and_publishes_the_library_options() {
        let dir = TempDir::new().unwrap();
        let (_queue, handle) = start(dir.path(), Settings::default()).await;
        let wanted = Settings {
            verify_after_extract: false,
            wine_prefix: Some(PathBuf::from("/pfx")),
            proton_path: Some(PathBuf::from("/proton")),
            ..Settings::default()
        };

        let returned = handle.set(wanted.clone()).await.unwrap();

        assert_eq!(returned, wanted);
        assert_eq!(handle.get(), wanted);
        assert_eq!(load_settings(dir.path()).unwrap(), wanted);
    }

    #[tokio::test]
    async fn a_failed_save_changes_nothing() {
        let dir = TempDir::new().unwrap();
        let (queue, handle) = start(dir.path(), Settings::default()).await;
        // A plain file where the folder should be: the save cannot succeed.
        let blocker: PathBuf = dir.path().join("not-a-folder");
        std::fs::write(&blocker, b"x").unwrap();
        let (sender, _receiver) = watch::channel(Settings::default());
        let library = spawn_library(crate::setup::library_config(
            dir.path(),
            LibraryOptions::default(),
        ))
        .await
        .unwrap();
        let broken = spawn_settings_owner(blocker, sender, queue.clone(), library);
        let before = broken.get();

        let result = broken
            .set(Settings {
                max_concurrent: 7,
                ..Settings::default()
            })
            .await;

        assert_eq!(result.unwrap_err().kind, "settings_save_failed");
        assert_eq!(broken.get(), before);
        assert_eq!(queue.snapshot().await.unwrap().max_concurrent, 3);
        assert_eq!(handle.get(), Settings::default());
    }

    #[test]
    fn download_root_prefers_the_setting() {
        let settings = Settings {
            download_root: Some(PathBuf::from("/chosen")),
            ..Settings::default()
        };

        assert_eq!(download_root(&settings), Some(PathBuf::from("/chosen")));
    }

    #[test]
    fn default_download_root_ends_in_fitgal_dl() {
        let root = default_download_root().expect("a home folder");

        assert!(root.ends_with("FitGal-DL"));
    }
}
