//! The event bridge: copies queue events to the webview.
//!
//! One task listens to the queue's broadcast channel and emits each event as
//! `queue-event`. A listener that falls behind loses events; it then emits
//! `queue-resync`, and the page fetches a fresh snapshot. The same task also
//! raises the desktop notification when a file needs a click.

use std::collections::HashMap;

use fitgal_core::extract::Extraction;
use fitgal_core::queue::{GameId, GameView, QueueEvent};
use fitgal_core::store::Settings;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{broadcast, watch};

use crate::notify;

/// The webview event that carries one [`QueueEvent`].
const EVENT_NAME: &str = "queue-event";

/// The webview event that asks the page to fetch a new snapshot.
const RESYNC_NAME: &str = "queue-resync";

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

/// Starts the bridge. It ends when the queue's event channel closes, or when
/// the shutdown task aborts it.
pub fn spawn_bridge(
    app: AppHandle,
    mut events: broadcast::Receiver<QueueEvent>,
    settings: watch::Receiver<Settings>,
) -> JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        let mut extractions: HashMap<GameId, Extraction> = HashMap::new();
        loop {
            match events.recv().await {
                Ok(event) => {
                    if let Err(error) = app.emit(EVENT_NAME, &event) {
                        tracing::warn!(%error, "could not emit a queue event");
                    }
                    if wants_notification(&event, settings.borrow().notifications) {
                        notify::waiting_for_click(&app);
                    }
                    if let Some(notice) =
                        track_extraction(&mut extractions, &event, settings.borrow().notifications)
                    {
                        notify::extraction_finished(&app, &notice);
                    }
                }
                Err(RecvError::Lagged(missed)) => {
                    tracing::debug!(missed, "the event bridge fell behind; asking for a resync");
                    if let Err(error) = app.emit(RESYNC_NAME, ()) {
                        tracing::warn!(%error, "could not emit a resync request");
                    }
                }
                Err(RecvError::Closed) => break,
            }
        }
    })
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
            origin: None,
            release: None,
            scheduled: false,
            extraction,
            delete_archives: false,
            delete_mode: DeleteMode::default(),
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
}
