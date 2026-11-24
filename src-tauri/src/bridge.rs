//! The event bridge: copies queue events to the webview.
//!
//! One task listens to the queue's broadcast channel and emits each event as
//! `queue-event`. A listener that falls behind loses events; it then emits
//! `queue-resync`, and the page fetches a fresh snapshot. The same task also
//! raises the desktop notification when a file needs a click.

use fitgal_core::queue::QueueEvent;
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

/// Starts the bridge. It ends when the queue's event channel closes, or when
/// the shutdown task aborts it.
pub fn spawn_bridge(
    app: AppHandle,
    mut events: broadcast::Receiver<QueueEvent>,
    settings: watch::Receiver<Settings>,
) -> JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    if let Err(error) = app.emit(EVENT_NAME, &event) {
                        tracing::warn!(%error, "could not emit a queue event");
                    }
                    if wants_notification(&event, settings.borrow().notifications) {
                        notify::waiting_for_click(&app);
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
    use fitgal_core::queue::{FileId, GameId};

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
}
