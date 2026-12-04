//! The event bridge: copies queue and library events to the webview.
//!
//! One task listens to the queue's and the library's broadcast channels and
//! emits each event as `queue-event` or `library-event`. A listener that falls
//! behind loses events; it then emits `queue-resync` or `library-resync`, and
//! the page fetches a fresh snapshot. The same task raises the desktop
//! notifications (a file needs a click, an extraction ended, a file check
//! ended) and tells the library what the queue did: look at a finished game,
//! check it after extraction, forget a removed game.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use fitgal_core::extract::Extraction;
use fitgal_core::library::{Install, LibraryEvent, LibraryHandle, LibraryView};
use fitgal_core::queue::{GameId, GameView, QueueEvent, QueueHandle, RecoveredMove};
use fitgal_core::store::Settings;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio::sync::{mpsc, oneshot, watch};

use crate::notify;

/// The webview event that carries one [`QueueEvent`].
const EVENT_NAME: &str = "queue-event";

/// The webview event that asks the page to fetch a new snapshot.
const RESYNC_NAME: &str = "queue-resync";

/// The webview event that carries one [`LibraryEvent`].
const LIBRARY_EVENT_NAME: &str = "library-event";

/// The webview event that asks the page to fetch a new library snapshot.
const LIBRARY_RESYNC_NAME: &str = "library-resync";

/// True if `event` should raise a notification: a file needs a click and the
/// user wants to hear about it. A `ResolverWaiting(Some)` event lost to
/// broadcast lag never reaches this check, so it raises no notification.
pub fn wants_notification(event: &QueueEvent, enabled: bool) -> bool {
    enabled && matches!(event, QueueEvent::ResolverWaiting(Some(_)))
}

/// An extraction that just ended, as the desktop notification will say it.
/// It holds the game's name and the outcome only: never the archive
/// password, the failure text (which can name paths) or a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractNotice {
    /// The game's name.
    pub game: String,
    /// True if the archives were unpacked, false if the run failed.
    pub succeeded: bool,
}

/// A notice for a game whose extraction went from running (`previous`) to
/// done or failed in `view`; `None` if notifications are off or the change
/// is something else (for example the archive switch on a finished game).
pub fn extraction_notice(
    previous: Option<&Extraction>,
    view: &GameView,
    enabled: bool,
) -> Option<ExtractNotice> {
    if !enabled || !matches!(previous, Some(Extraction::Extracting { .. })) {
        return None;
    }
    let succeeded: bool = match view.extraction {
        Extraction::Done { .. } => true,
        Extraction::Failed { .. } => false,
        _ => return None,
    };
    Some(ExtractNotice {
        game: view.name.clone(),
        succeeded,
    })
}

/// Follows each game's extraction state through the event stream and returns
/// a notice when a run ends. Removed games are forgotten.
fn track_extraction(
    seen: &mut HashMap<GameId, Extraction>,
    event: &QueueEvent,
    enabled: bool,
) -> Option<ExtractNotice> {
    match event {
        QueueEvent::GameAdded(view) | QueueEvent::GameChanged(view) => {
            let notice: Option<ExtractNotice> =
                extraction_notice(seen.get(&view.id), view, enabled);
            seen.insert(view.id, view.extraction.clone());
            notice
        }
        QueueEvent::GameRemoved(id) => {
            seen.remove(id);
            None
        }
        _ => None,
    }
}

/// What the bridge asks the library to do after a queue event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryAction {
    /// Look at the game's folder (repack, executables, cover).
    Probe {
        /// The game.
        game: GameId,
        /// The game's folder in the queue.
        folder: PathBuf,
        /// The game's name.
        name: String,
    },
    /// Check the game's files against the repack's MD5 list.
    Verify {
        /// The game.
        game: GameId,
        /// The game's folder in the queue.
        folder: PathBuf,
    },
    /// Drop the game's library entry.
    Forget(GameId),
    /// Point the game's library paths from the old folder to the new one.
    Rebase {
        /// The game.
        game: GameId,
        /// The folder before the move.
        from: PathBuf,
        /// The folder after the move.
        to: PathBuf,
    },
    /// Lift the library's hold on the game: its move is over.
    SetMoving {
        /// The game.
        game: GameId,
        /// The new value of the flag.
        moving: bool,
    },
}

/// The rebases a finished move needs: paths under the stored old folder and,
/// when the folder was a symlink, paths the user picked through its real path.
fn rebase_actions(
    game: GameId,
    from: &Path,
    from_real: Option<&Path>,
    to: &Path,
) -> Vec<LibraryAction> {
    let rebase = |from: &Path| LibraryAction::Rebase {
        game,
        from: from.to_path_buf(),
        to: to.to_path_buf(),
    };
    let mut actions: Vec<LibraryAction> = vec![rebase(from)];
    if let Some(real) = from_real.filter(|real| *real != from) {
        actions.push(rebase(real));
    }
    actions
}

/// Points the library's paths at the new folder of a move that a crash
/// interrupted after its save (see [`RecoveredMove`]). Safe to repeat.
pub async fn rebase_recovered_move(library: &LibraryHandle, recovered: &RecoveredMove) {
    let actions: Vec<LibraryAction> = rebase_actions(
        recovered.game,
        &recovered.from,
        recovered.from_real.as_deref(),
        &recovered.to,
    );
    send_actions(library, actions).await;
}

/// What the library should do after `event`. `previous` is the extraction
/// state the bridge saw for that game before the event.
///
/// - A game whose extraction is done is probed (probing is idempotent).
/// - If its extraction just went from running to done and `verify_after_extract`
///   is on, it is also checked, after the probe.
/// - A removed game is forgotten.
pub fn library_triggers(
    previous: Option<&Extraction>,
    event: &QueueEvent,
    verify_after_extract: bool,
) -> Vec<LibraryAction> {
    match event {
        QueueEvent::GameAdded(view) | QueueEvent::GameChanged(view)
            if matches!(view.extraction, Extraction::Done { .. }) =>
        {
            let mut actions: Vec<LibraryAction> = vec![LibraryAction::Probe {
                game: view.id,
                folder: view.folder.clone(),
                name: view.name.clone(),
            }];
            let was_running: bool = matches!(previous, Some(Extraction::Extracting { .. }));
            if was_running && verify_after_extract {
                actions.push(LibraryAction::Verify {
                    game: view.id,
                    folder: view.folder.clone(),
                });
            }
            actions
        }
        QueueEvent::GameRemoved(id) => vec![LibraryAction::Forget(*id)],
        QueueEvent::MoveFinished {
            game,
            from,
            from_real,
            to,
        } => {
            let mut actions: Vec<LibraryAction> =
                rebase_actions(*game, from, from_real.as_deref(), to);
            actions.push(LibraryAction::SetMoving {
                game: *game,
                moving: false,
            });
            actions
        }
        QueueEvent::MoveFailed {
            game,
            from,
            to,
            left_at_target,
            ..
        } => {
            let mut actions: Vec<LibraryAction> = Vec::new();
            if *left_at_target {
                actions.push(LibraryAction::Rebase {
                    game: *game,
                    from: from.clone(),
                    to: to.clone(),
                });
            }
            actions.push(LibraryAction::SetMoving {
                game: *game,
                moving: false,
            });
            actions
        }
        _ => Vec::new(),
    }
}

/// A file check that just ended, as the desktop notification will say it.
/// It holds the game's name and the outcome only: never a path or a file name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryNotice {
    /// The game's name.
    pub game: String,
    /// True if the game is ready to install, false if its files do not match.
    pub passed: bool,
}

/// A notice for a game whose install state went from `Verifying` (`previous`)
/// to ready or failed in `view`; `None` if notifications are off or the
/// change is something else (a cancelled check, a setup, a new executable).
pub fn library_notice(
    previous: Option<&Install>,
    view: &LibraryView,
    name: &str,
    enabled: bool,
) -> Option<LibraryNotice> {
    if !enabled || !matches!(previous, Some(Install::Verifying { .. })) {
        return None;
    }
    let passed: bool = match view.install {
        Install::Ready { .. } => true,
        Install::VerifyFailed { .. } => false,
        _ => return None,
    };
    Some(LibraryNotice {
        game: name.to_string(),
        passed,
    })
}

/// Follows each game's install state through the library's event stream and
/// returns a notice when a check ends. Forgotten games are dropped.
fn track_library(
    seen: &mut HashMap<GameId, Install>,
    names: &HashMap<GameId, String>,
    event: &LibraryEvent,
    enabled: bool,
) -> Option<LibraryNotice> {
    match event {
        LibraryEvent::Changed(view) => {
            let name: &str = names.get(&view.game).map_or("A game", String::as_str);
            let notice: Option<LibraryNotice> =
                library_notice(seen.get(&view.game), view, name, enabled);
            seen.insert(view.game, view.install.clone());
            notice
        }
        LibraryEvent::Removed(game) => {
            seen.remove(game);
            None
        }
        LibraryEvent::VerifyProgress { .. } => None,
    }
}

/// Tells the library what the queue event means for it. A failure (the
/// library has stopped) is logged and dropped.
async fn send_actions(library: &LibraryHandle, actions: Vec<LibraryAction>) {
    for action in actions {
        let result = match action {
            LibraryAction::Probe { game, folder, name } => library.probe(game, folder, name).await,
            LibraryAction::Verify { game, folder } => library.verify(game, folder).await,
            LibraryAction::Forget(game) => library.forget(game).await,
            LibraryAction::Rebase { game, from, to } => library.rebase_paths(game, from, to).await,
            LibraryAction::SetMoving { game, moving } => library.set_moving(game, moving).await,
        };
        if let Err(error) = result {
            tracing::warn!(%error, "could not tell the library about a queue change");
        }
    }
}

/// Emits `payload` to the webview as `name`; a failure is logged and dropped.
fn emit<S: serde::Serialize + Clone>(app: &AppHandle, name: &str, payload: &S) {
    if let Err(error) = app.emit(name, payload) {
        tracing::warn!(%error, event = name, "could not emit an event");
    }
}

/// What the bridge remembers between events.
#[derive(Default)]
struct Seen {
    extractions: HashMap<GameId, Extraction>,
    names: HashMap<GameId, String>,
    installs: HashMap<GameId, Install>,
}

impl Seen {
    /// Remembers the games the queue held at start-up.
    fn remember_games(&mut self, games: &[GameView]) {
        for view in games {
            self.extractions.insert(view.id, view.extraction.clone());
            self.names.insert(view.id, view.name.clone());
        }
    }

    /// Remembers a game's name from a queue event; forgets a removed game's.
    fn track_name(&mut self, event: &QueueEvent) {
        match event {
            QueueEvent::GameAdded(view) | QueueEvent::GameChanged(view) => {
                self.names.insert(view.id, view.name.clone());
            }
            QueueEvent::GameRemoved(id) => {
                self.names.remove(id);
            }
            _ => {}
        }
    }
}

/// Probes every finished game the queue held at start-up, and remembers them.
async fn probe_first_snapshot(queue: &QueueHandle, library: &LibraryHandle, seen: &mut Seen) {
    let snapshot = match queue.snapshot().await {
        Ok(snapshot) => snapshot,
        Err(error) => {
            tracing::warn!(%error, "could not read the queue to probe the library");
            return;
        }
    };
    seen.remember_games(&snapshot.games);
    for view in &snapshot.games {
        if matches!(view.extraction, Extraction::Done { .. }) {
            let probe = LibraryAction::Probe {
                game: view.id,
                folder: view.folder.clone(),
                name: view.name.clone(),
            };
            send_actions(library, vec![probe]).await;
        }
    }
}

/// Handles one queue event: emit it, notify, and update the library.
async fn on_queue_event(
    app: &AppHandle,
    library: &LibraryHandle,
    settings: &watch::Receiver<Settings>,
    seen: &mut Seen,
    event: QueueEvent,
) {
    emit(app, EVENT_NAME, &event);
    let (notifications, verify): (bool, bool) = {
        let current = settings.borrow();
        (current.notifications, current.verify_after_extract)
    };
    if wants_notification(&event, notifications) {
        notify::waiting_for_click(app);
    }
    let previous: Option<&Extraction> = match &event {
        QueueEvent::GameAdded(view) | QueueEvent::GameChanged(view) => {
            seen.extractions.get(&view.id)
        }
        _ => None,
    };
    let actions: Vec<LibraryAction> = library_triggers(previous, &event, verify);
    if let Some(notice) = track_extraction(&mut seen.extractions, &event, notifications) {
        notify::extraction_finished(app, &notice);
    }
    seen.track_name(&event);
    send_actions(library, actions).await;
}

/// Handles one library event: emit it and notify when a check ended.
fn on_library_event(
    app: &AppHandle,
    settings: &watch::Receiver<Settings>,
    seen: &mut Seen,
    event: LibraryEvent,
) {
    emit(app, LIBRARY_EVENT_NAME, &event);
    let enabled: bool = settings.borrow().notifications;
    if let Some(notice) = track_library(&mut seen.installs, &seen.names, &event, enabled) {
        notify::library_check_finished(app, &notice);
    }
}

/// Lets the shutdown wait until the bridge has handled every queue event
/// sent so far, so a rebase of the library's paths after a move is not cut
/// off by the library stopping.
#[derive(Clone)]
pub struct BridgeFlush {
    requests: mpsc::Sender<oneshot::Sender<()>>,
}

impl BridgeFlush {
    /// Returns once the bridge has handled the events already in its queue
    /// channel; at once when the bridge is gone.
    pub async fn flush(&self) {
        let (done, handled) = oneshot::channel();
        if self.requests.send(done).await.is_ok() {
            // An error means the bridge was aborted: nothing is left to wait for.
            let _ = handled.await;
        }
    }

    /// A flush with no bridge behind it, for tests.
    #[cfg(test)]
    pub fn detached() -> BridgeFlush {
        BridgeFlush {
            requests: mpsc::channel(1).0,
        }
    }
}

/// What the bridge does after one receive on the queue channel. False once
/// the channel is closed.
async fn on_queue_recv(
    app: &AppHandle,
    queue: &QueueHandle,
    library: &LibraryHandle,
    settings: &watch::Receiver<Settings>,
    seen: &mut Seen,
    received: Result<QueueEvent, RecvError>,
) -> bool {
    match received {
        Ok(event) => on_queue_event(app, library, settings, seen, event).await,
        Err(RecvError::Lagged(missed)) => {
            tracing::debug!(missed, "the event bridge fell behind; asking for a resync");
            emit(app, RESYNC_NAME, &());
            lift_stale_move_holds(queue, library).await;
        }
        Err(RecvError::Closed) => return false,
    }
    true
}

/// A lost `MoveFinished` or `MoveFailed` would leave the library's move hold
/// on for ever. After a lag, the queue says which games are not moving, and
/// the hold is lifted for those.
async fn lift_stale_move_holds(queue: &QueueHandle, library: &LibraryHandle) {
    let snapshot = match queue.snapshot().await {
        Ok(snapshot) => snapshot,
        Err(error) => {
            tracing::warn!(%error, "could not read the queue to lift move holds");
            return;
        }
    };
    let idle: Vec<LibraryAction> = snapshot
        .games
        .iter()
        .filter(|view| view.moving.is_none())
        .map(|view| LibraryAction::SetMoving {
            game: view.id,
            moving: false,
        })
        .collect();
    send_actions(library, idle).await;
}

/// Handles every queue event that is already waiting, then reports to the
/// one who asked for the flush.
async fn flush_queue_events(
    app: &AppHandle,
    queue: &QueueHandle,
    library: &LibraryHandle,
    settings: &watch::Receiver<Settings>,
    seen: &mut Seen,
    queue_events: &mut broadcast::Receiver<QueueEvent>,
) {
    loop {
        let received: Result<QueueEvent, RecvError> = match queue_events.try_recv() {
            Ok(event) => Ok(event),
            Err(TryRecvError::Lagged(missed)) => Err(RecvError::Lagged(missed)),
            Err(TryRecvError::Empty | TryRecvError::Closed) => return,
        };
        on_queue_recv(app, queue, library, settings, seen, received).await;
    }
}

/// Starts the bridge. It ends when the queue's event channel closes, or when
/// the shutdown task aborts it. Both channels are subscribed to before this
/// returns, so no event is missed once the page can call a command. The
/// [`BridgeFlush`] waits for the queue events sent so far to be handled.
pub fn spawn_bridge(
    app: AppHandle,
    queue: QueueHandle,
    library: LibraryHandle,
    settings: watch::Receiver<Settings>,
) -> (JoinHandle<()>, BridgeFlush) {
    let mut queue_events: broadcast::Receiver<QueueEvent> = queue.subscribe();
    let mut library_events: broadcast::Receiver<LibraryEvent> = library.subscribe();
    let (flush_requests, mut flushes) = mpsc::channel::<oneshot::Sender<()>>(1);
    let task = tauri::async_runtime::spawn(async move {
        let mut seen = Seen::default();
        probe_first_snapshot(&queue, &library, &mut seen).await;
        // The library stops after the queue at shutdown; once its channel is
        // closed only the queue branch is polled.
        let mut library_open: bool = true;
        loop {
            tokio::select! {
                received = queue_events.recv() => {
                    if !on_queue_recv(&app, &queue, &library, &settings, &mut seen, received).await {
                        break;
                    }
                },
                received = library_events.recv(), if library_open => match received {
                    Ok(event) => on_library_event(&app, &settings, &mut seen, event),
                    Err(RecvError::Lagged(missed)) => {
                        tracing::debug!(missed, "the library bridge fell behind; asking for a resync");
                        emit(&app, LIBRARY_RESYNC_NAME, &());
                    }
                    Err(RecvError::Closed) => library_open = false,
                },
                Some(done) = flushes.recv() => {
                    flush_queue_events(&app, &queue, &library, &settings, &mut seen, &mut queue_events).await;
                    // The asker may have given up; that is fine.
                    let _ = done.send(());
                },
            }
        }
    });
    (
        task,
        BridgeFlush {
            requests: flush_requests,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fitgal_core::extract::DeleteMode;
    use fitgal_core::queue::FileId;

    #[test]
    fn only_a_click_request_with_notifications_on_notifies() {
        let cases: Vec<(QueueEvent, bool, bool)> = vec![
            (QueueEvent::ResolverWaiting(Some(FileId::new())), true, true),
            (
                QueueEvent::ResolverWaiting(Some(FileId::new())),
                false,
                false,
            ),
            (QueueEvent::ResolverWaiting(None), true, false),
            (QueueEvent::ResolverWaiting(None), false, false),
            (QueueEvent::GameRemoved(GameId::new()), true, false),
            (QueueEvent::GameRemoved(GameId::new()), false, false),
        ];
        for (event, enabled, expected) in cases {
            assert_eq!(wants_notification(&event, enabled), expected, "{event:?}");
        }
    }

    fn view(name: &str, extraction: Extraction) -> GameView {
        GameView {
            id: GameId::new(),
            name: name.to_string(),
            folder: std::path::PathBuf::from("/secret/folder"),
            created_at: 0,
            status: fitgal_core::queue::state::GameStatus::Done,
            bytes_done: 0,
            bytes_total: None,
            files: Vec::new(),
            file_groups: Vec::new(),
            origin: None,
            release: None,
            scheduled: false,
            extraction,
            delete_archives: false,
            delete_mode: DeleteMode::default(),
            moving: None,
            left_out: Vec::new(),
            left_out_groups: Vec::new(),
        }
    }

    fn failed() -> Extraction {
        Extraction::Failed {
            reason: fitgal_core::extract::ExtractFailure::WrongPassword,
            message: "wrong password for /secret/folder/a.rar".to_string(),
        }
    }

    #[test]
    fn a_run_that_ends_gives_one_notice_with_only_the_game_name() {
        let extracting = Extraction::Extracting { percent: 50 };
        let done = Extraction::Done {
            archives_removed: false,
        };

        let ok = extraction_notice(Some(&extracting), &view("Elden Ring", done.clone()), true);
        let bad = extraction_notice(Some(&extracting), &view("Elden Ring", failed()), true);

        assert_eq!(
            ok,
            Some(ExtractNotice {
                game: "Elden Ring".to_string(),
                succeeded: true
            })
        );
        assert_eq!(
            bad,
            Some(ExtractNotice {
                game: "Elden Ring".to_string(),
                succeeded: false
            })
        );
        // A later change to a finished game (the archive switch) is not a new run.
        assert_eq!(
            extraction_notice(Some(&done), &view("Elden Ring", done.clone()), true),
            None
        );
    }

    #[test]
    fn no_notice_when_off_or_when_no_run_was_seen_ending() {
        let extracting = Extraction::Extracting { percent: 1 };
        let done = Extraction::Done {
            archives_removed: true,
        };

        assert_eq!(
            extraction_notice(Some(&extracting), &view("G", done.clone()), false),
            None
        );
        assert_eq!(extraction_notice(None, &view("G", done), true), None);
        assert_eq!(
            extraction_notice(Some(&extracting), &view("G", Extraction::NotStarted), true),
            None
        );
        assert_eq!(
            extraction_notice(
                Some(&extracting),
                &view("G", Extraction::Extracting { percent: 9 }),
                true
            ),
            None
        );
    }

    fn done() -> Extraction {
        Extraction::Done {
            archives_removed: false,
        }
    }

    fn probe_of(view: &GameView) -> LibraryAction {
        LibraryAction::Probe {
            game: view.id,
            folder: view.folder.clone(),
            name: view.name.clone(),
        }
    }

    fn verify_of(view: &GameView) -> LibraryAction {
        LibraryAction::Verify {
            game: view.id,
            folder: view.folder.clone(),
        }
    }

    #[test]
    fn a_run_that_ends_probes_then_verifies_when_the_setting_is_on() {
        let extracting = Extraction::Extracting { percent: 99 };
        let game = view("G", done());
        let event = QueueEvent::GameChanged(game.clone());

        assert_eq!(
            library_triggers(Some(&extracting), &event, true),
            vec![probe_of(&game), verify_of(&game)]
        );
        assert_eq!(
            library_triggers(Some(&extracting), &event, false),
            vec![probe_of(&game)]
        );
    }

    #[test]
    fn a_finished_game_that_was_not_running_is_probed_but_never_verified() {
        let game = view("G", done());

        for event in [
            QueueEvent::GameAdded(game.clone()),
            QueueEvent::GameChanged(game.clone()),
        ] {
            // Seen as done already (an archive switch), seen as interrupted,
            // or not seen at all (the first snapshot, a restart).
            for previous in [Some(done()), Some(Extraction::Interrupted), None] {
                assert_eq!(
                    library_triggers(previous.as_ref(), &event, true),
                    vec![probe_of(&game)]
                );
            }
        }
    }

    #[test]
    fn a_game_that_is_not_extracted_triggers_nothing() {
        let extracting = Extraction::Extracting { percent: 5 };

        for extraction in [
            Extraction::NotStarted,
            Extraction::Extracting { percent: 9 },
            Extraction::Interrupted,
            failed(),
        ] {
            let event = QueueEvent::GameChanged(view("G", extraction));

            assert_eq!(library_triggers(Some(&extracting), &event, true), vec![]);
        }
        let other = QueueEvent::ResolverWaiting(None);
        assert_eq!(library_triggers(None, &other, true), vec![]);
    }

    #[test]
    fn a_removed_game_is_forgotten() {
        let id = GameId::new();

        assert_eq!(
            library_triggers(Some(&done()), &QueueEvent::GameRemoved(id), false),
            vec![LibraryAction::Forget(id)]
        );
    }

    #[test]
    fn a_finished_move_rebases_the_library_then_clears_the_flag() {
        let id = GameId::new();
        let event = QueueEvent::MoveFinished {
            game: id,
            from: PathBuf::from("/a/g"),
            from_real: Some(PathBuf::from("/a/g")),
            to: PathBuf::from("/b/g"),
        };

        assert_eq!(
            library_triggers(None, &event, false),
            vec![
                LibraryAction::Rebase {
                    game: id,
                    from: PathBuf::from("/a/g"),
                    to: PathBuf::from("/b/g"),
                },
                LibraryAction::SetMoving {
                    game: id,
                    moving: false,
                },
            ]
        );
    }

    #[test]
    fn a_finished_move_of_a_symlinked_folder_rebases_the_real_path_too() {
        let id = GameId::new();
        let event = QueueEvent::MoveFinished {
            game: id,
            from: PathBuf::from("/a/g"),
            from_real: Some(PathBuf::from("/mnt/ext/g")),
            to: PathBuf::from("/b/g"),
        };
        let rebase = |from: &str| LibraryAction::Rebase {
            game: id,
            from: PathBuf::from(from),
            to: PathBuf::from("/b/g"),
        };

        assert_eq!(
            library_triggers(None, &event, false),
            vec![
                rebase("/a/g"),
                rebase("/mnt/ext/g"),
                LibraryAction::SetMoving {
                    game: id,
                    moving: false,
                },
            ]
        );
    }

    #[test]
    fn a_failed_move_clears_the_flag_and_rebases_only_if_left_at_the_target() {
        let id = GameId::new();
        let failed = |left_at_target: bool| QueueEvent::MoveFailed {
            game: id,
            from: PathBuf::from("/a/g"),
            to: PathBuf::from("/b/g"),
            left_at_target,
            reason: "no".to_string(),
        };
        let clear = LibraryAction::SetMoving {
            game: id,
            moving: false,
        };

        assert_eq!(
            library_triggers(None, &failed(false), false),
            vec![clear.clone()]
        );
        assert_eq!(
            library_triggers(None, &failed(true), false),
            vec![
                LibraryAction::Rebase {
                    game: id,
                    from: PathBuf::from("/a/g"),
                    to: PathBuf::from("/b/g"),
                },
                clear,
            ]
        );
    }

    #[tokio::test]
    async fn a_flush_waits_for_the_bridge_and_does_not_wait_without_one() {
        BridgeFlush::detached().flush().await;

        let (requests, mut incoming) = mpsc::channel(1);
        let flush = BridgeFlush { requests };
        let waiter = tokio::spawn(async move { flush.flush().await });
        let done = incoming.recv().await.expect("the flush asks the bridge");
        assert!(!waiter.is_finished(), "it waits for the answer");
        done.send(()).expect("the flush is still waiting");
        waiter.await.expect("the flush ends once answered");
    }

    fn library_view(install: Install) -> LibraryView {
        LibraryView {
            game: GameId::new(),
            install,
            install_folder: Some(PathBuf::from("/secret/install")),
            executable: None,
            executable_chosen: false,
            has_cover: false,
            play_seconds: 0,
            last_played: None,
            playing: false,
            repack: None,
            candidates: Vec::new(),
            last_error: None,
            launch: Default::default(),
        }
    }

    #[test]
    fn a_check_that_ends_gives_one_notice_with_only_the_game_name() {
        let verifying = Install::Verifying { percent: 99 };
        let failed = Install::VerifyFailed {
            bad: 2,
            message: "a.bin in /secret/folder".to_string(),
        };

        let passed = library_notice(
            Some(&verifying),
            &library_view(Install::Ready { checked: true }),
            "Elden Ring",
            true,
        );
        let bad = library_notice(Some(&verifying), &library_view(failed), "Elden Ring", true);

        assert_eq!(
            passed,
            Some(LibraryNotice {
                game: "Elden Ring".to_string(),
                passed: true
            })
        );
        assert_eq!(
            bad,
            Some(LibraryNotice {
                game: "Elden Ring".to_string(),
                passed: false
            })
        );
    }

    #[test]
    fn no_check_notice_when_off_cancelled_or_not_a_check() {
        let verifying = Install::Verifying { percent: 10 };
        let ready = library_view(Install::Ready { checked: true });

        assert_eq!(library_notice(Some(&verifying), &ready, "G", false), None);
        assert_eq!(library_notice(None, &ready, "G", true), None);
        assert_eq!(
            library_notice(Some(&Install::NotChecked), &ready, "G", true),
            None
        );
        assert_eq!(
            library_notice(
                Some(&verifying),
                &library_view(Install::NotChecked),
                "G",
                true
            ),
            None
        );
        assert_eq!(
            library_notice(
                Some(&Install::SettingUp { checked: true }),
                &library_view(Install::Installed),
                "G",
                true
            ),
            None
        );
    }

    #[test]
    fn a_check_is_followed_through_the_event_stream_and_a_forgotten_game_is_dropped() {
        let mut seen: HashMap<GameId, Install> = HashMap::new();
        let names: HashMap<GameId, String> = HashMap::new();
        let running = library_view(Install::Verifying { percent: 50 });
        let game = running.game;
        let mut finished = library_view(Install::Ready { checked: true });
        finished.game = game;

        let first = track_library(&mut seen, &names, &LibraryEvent::Changed(running), true);
        let second = track_library(
            &mut seen,
            &names,
            &LibraryEvent::Changed(finished.clone()),
            true,
        );
        let again = track_library(&mut seen, &names, &LibraryEvent::Changed(finished), true);
        track_library(&mut seen, &names, &LibraryEvent::Removed(game), true);

        assert_eq!(first, None);
        assert_eq!(second.map(|notice| notice.passed), Some(true));
        assert_eq!(again, None);
        assert!(seen.is_empty());
    }
}
