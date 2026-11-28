//! Sharing one resolver between many downloads, without a lock.
//!
//! `download_file` borrows its resolver (`&mut R`) for a whole download, so
//! several downloads cannot hold the one browser at once. Instead, one task
//! (the *worker*) owns the resolver, and each download gets a
//! [`ResolverHandle`] that sends its requests to the worker through a channel.
//! The worker serves them **one at a time** (FR-9).
//!
//! ```text
//! download task ── ResolverHandle ──▶ mpsc ──▶ worker task ──▶ the one resolver
//!                  (implements LinkResolver)   (owns it)
//! ```
//!
//! A request carries a [`CancellationToken`]. The worker races each
//! resolution against it, so pausing or removing a file that is waiting for a
//! human click drops that resolution at once and frees the browser for the
//! next request (C2).
//!
//! The worker also watches the resolver's "a click is needed" signal and
//! reports it to the manager as [`WorkerEvent::Waiting`]. It serves "show the
//! browser window" requests ([`WindowControl`]) between resolutions, never
//! during one.

use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::FileId;
use crate::error::ResolveError;
use crate::links::ParsedLink;
use crate::resolve::{LinkResolver, Resolved};

/// How many requests may wait for the worker. Each download task has at most
/// one request in flight, so this only has to exceed the download limit.
const REQUEST_BUFFER: usize = 64;

/// How many show requests may wait. One is enough: a second request while one
/// is pending would change nothing.
const SHOW_BUFFER: usize = 1;

/// What the worker tells the manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerEvent {
    /// `Some(file)`: the resolver needs a human click to resolve this file.
    /// `None`: no click is needed any more.
    Waiting(Option<FileId>),
}

/// One request from a download task to the worker.
struct ResolveRequest {
    file: FileId,
    link: ParsedLink,
    cancel: CancellationToken,
    reply: oneshot::Sender<Result<Resolved, ResolveError>>,
}

/// Starts the worker task. It owns `resolver` until every [`ResolverClient`]
/// and [`ResolverHandle`] is dropped; then it ends and hands the resolver back
/// through the `JoinHandle`, so the caller can close the browser.
///
/// Changes of the resolver's "click needed" signal arrive on `events`.
pub fn spawn_resolver_worker<R: LinkResolver + Send + 'static>(
    mut resolver: R,
    events: mpsc::UnboundedSender<WorkerEvent>,
) -> (ResolverClient, JoinHandle<R>) {
    let (signal_sender, signal_receiver) = watch::channel(false);
    resolver.set_waiting_signal(signal_sender);

    let (requests, receiver) = mpsc::channel(REQUEST_BUFFER);
    let (show, show_receiver) = mpsc::channel(SHOW_BUFFER);
    let worker: JoinHandle<R> = tokio::spawn(run_worker(
        resolver,
        receiver,
        show_receiver,
        signal_receiver,
        WaitingReporter::new(events),
    ));
    (ResolverClient { requests, show }, worker)
}

/// A cheap, cloneable way to get a [`ResolverHandle`] for each download.
#[derive(Clone)]
pub struct ResolverClient {
    requests: mpsc::Sender<ResolveRequest>,
    show: mpsc::Sender<()>,
}

impl ResolverClient {
    /// A handle for downloading `file`. Cancelling `cancel` abandons the
    /// file's resolution, even while the resolver waits for a click.
    pub fn handle(&self, file: FileId, cancel: CancellationToken) -> ResolverHandle {
        ResolverHandle {
            requests: self.requests.clone(),
            file,
            cancel,
        }
    }

    /// A cloneable control that asks the worker to show the browser window.
    pub fn window_control(&self) -> WindowControl {
        WindowControl {
            show: self.show.clone(),
        }
    }
}

/// Asks the worker to bring the browser window on-screen. Unlike a
/// [`ResolverClient`], holding one does not keep the worker alive.
#[derive(Clone)]
pub struct WindowControl {
    show: mpsc::Sender<()>,
}

impl WindowControl {
    /// Asks for the window. A full channel means a request is already
    /// pending, which is as good as this one; a closed channel means the
    /// worker has stopped, so there is nothing to show.
    pub fn show(&self) {
        match self.show.try_send(()) {
            Ok(()) | Err(mpsc::error::TrySendError::Full(())) => {}
            Err(mpsc::error::TrySendError::Closed(())) => {
                tracing::debug!("the resolver worker has stopped; no window to show");
            }
        }
    }
}

/// What a download task uses as its resolver. It sends each request to the
/// worker and waits for the answer.
pub struct ResolverHandle {
    requests: mpsc::Sender<ResolveRequest>,
    file: FileId,
    cancel: CancellationToken,
}

impl LinkResolver for ResolverHandle {
    /// Fails with [`ResolveError::Cancelled`] if the request was cancelled
    /// (a cancelled download drops this future anyway, so nobody normally sees
    /// that), and with [`ResolveError::WorkerGone`] if the worker has stopped.
    async fn resolve(&mut self, link: &ParsedLink) -> Result<Resolved, ResolveError> {
        let (reply, answer) = oneshot::channel();
        let request = ResolveRequest {
            file: self.file,
            link: link.clone(),
            cancel: self.cancel.clone(),
            reply,
        };
        self.requests
            .send(request)
            .await
            .map_err(|_| ResolveError::WorkerGone)?;
        answer.await.map_err(|_| ResolveError::WorkerGone)?
    }
}

/// The worker loop: one request at a time, until the request channel closes.
///
/// Requests come first (`biased`). A show request is served only here, in the
/// loop, so never while a resolution is running. A closed show channel is
/// simply no longer listened to; it never ends the worker.
async fn run_worker<R: LinkResolver>(
    mut resolver: R,
    mut requests: mpsc::Receiver<ResolveRequest>,
    mut show: mpsc::Receiver<()>,
    mut signal: watch::Receiver<bool>,
    mut reporter: WaitingReporter,
) -> R {
    let mut show_open: bool = true;
    loop {
        tokio::select! {
            biased;
            request = requests.recv() => match request {
                Some(mut request) => {
                    let result: Result<Resolved, ResolveError> =
                        resolve_one(&mut resolver, &mut request, &mut signal, &mut reporter)
                            .await;
                    // The resolution future is dropped by now, so a resolver that
                    // clears its signal on drop has done so; report the final state.
                    reporter.sync(&mut signal, request.file);
                    // The receiver may be gone; then nobody needs the answer.
                    let _ = request.reply.send(result);
                }
                None => break,
            },
            shown = show.recv(), if show_open => match shown {
                Some(()) => resolver.show_window().await,
                None => show_open = false,
            },
        }
    }
    resolver
}

/// Resolves one request. A request whose token is already cancelled, or
/// whose requester has gone away, ends at once with [`ResolveError::Cancelled`]:
/// the biased `select!` checks those first, before the resolution is polled
/// (an `async fn` does nothing until its first poll).
async fn resolve_one<R: LinkResolver>(
    resolver: &mut R,
    request: &mut ResolveRequest,
    signal: &mut watch::Receiver<bool>,
    reporter: &mut WaitingReporter,
) -> Result<Resolved, ResolveError> {
    let mut signal_open: bool = true;
    let resolution = resolver.resolve(&request.link);
    tokio::pin!(resolution);
    loop {
        tokio::select! {
            biased;
            _ = request.cancel.cancelled() => return Err(ResolveError::Cancelled),
            _ = request.reply.closed() => return Err(ResolveError::Cancelled),
            result = &mut resolution => return result,
            changed = signal.changed(), if signal_open => match changed {
                Ok(()) => reporter.sync(signal, request.file),
                Err(_) => signal_open = false,
            },
        }
    }
}

/// Turns changes of the resolver's signal into [`WorkerEvent`]s, one per change.
struct WaitingReporter {
    events: mpsc::UnboundedSender<WorkerEvent>,
    reported: bool,
}

impl WaitingReporter {
    fn new(events: mpsc::UnboundedSender<WorkerEvent>) -> WaitingReporter {
        WaitingReporter {
            events,
            reported: false,
        }
    }

    /// Reads the signal and sends an event if it differs from the last one sent.
    fn sync(&mut self, signal: &mut watch::Receiver<bool>, file: FileId) {
        let waiting: bool = *signal.borrow_and_update();
        if waiting == self.reported {
            return;
        }
        self.reported = waiting;
        let event = WorkerEvent::Waiting(waiting.then_some(file));
        // The manager may have stopped; then nobody listens.
        let _ = self.events.send(event);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use tokio::time::{sleep, timeout};
    use url::Url;

    use super::*;
    use crate::links::parse_link;

    const WORK_TIME: Duration = Duration::from_millis(50);

    /// Sends `false` when dropped, like the real resolver's click guard.
    struct ClickGuard<'a>(Option<&'a watch::Sender<bool>>);

    impl<'a> ClickGuard<'a> {
        fn raise(signal: Option<&'a watch::Sender<bool>>) -> ClickGuard<'a> {
            if let Some(signal) = signal {
                signal.send_replace(true);
            }
            ClickGuard(signal)
        }
    }

    impl Drop for ClickGuard<'_> {
        fn drop(&mut self) {
            if let Some(signal) = self.0 {
                signal.send_replace(false);
            }
        }
    }

    /// Counts how many resolutions run at once.
    struct InFlight(Arc<AtomicUsize>);

    impl Drop for InFlight {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// A resolver whose behaviour depends on the link's file name:
    /// `wait.rar` asks for a click and never finishes, `click.rar` asks for a
    /// click and finishes after a while, anything else just takes a while.
    struct ScriptedResolver {
        in_flight: Arc<AtomicUsize>,
        max_in_flight: Arc<AtomicUsize>,
        started: mpsc::UnboundedSender<String>,
        signal: Option<watch::Sender<bool>>,
        shows: Arc<AtomicUsize>,
    }

    impl LinkResolver for ScriptedResolver {
        async fn resolve(&mut self, link: &ParsedLink) -> Result<Resolved, ResolveError> {
            let name: String = link.filename().to_string();
            let _ = self.started.send(name.clone());
            let now: usize = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(now, Ordering::SeqCst);
            let _flight = InFlight(self.in_flight.clone());

            match name.as_str() {
                "wait.rar" => {
                    let _click = ClickGuard::raise(self.signal.as_ref());
                    std::future::pending::<()>().await;
                }
                "click.rar" => {
                    let _click = ClickGuard::raise(self.signal.as_ref());
                    sleep(WORK_TIME).await;
                }
                _ => sleep(WORK_TIME).await,
            }
            Ok(Resolved {
                direct_url: Url::parse("https://dl.example.invalid/dl/x").unwrap(),
                cookies: Vec::new(),
                user_agent: "FitGalTest/1.0".to_string(),
                click_needed: false,
            })
        }

        fn set_waiting_signal(&mut self, signal: watch::Sender<bool>) {
            self.signal = Some(signal);
        }

        async fn show_window(&mut self) {
            self.shows.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Everything a test needs to talk to a running worker.
    struct Rig {
        client: ResolverClient,
        worker: JoinHandle<ScriptedResolver>,
        events: mpsc::UnboundedReceiver<WorkerEvent>,
        started: mpsc::UnboundedReceiver<String>,
        max_in_flight: Arc<AtomicUsize>,
        shows: Arc<AtomicUsize>,
    }

    fn rig() -> Rig {
        let (event_sender, events) = mpsc::unbounded_channel();
        let (started_sender, started) = mpsc::unbounded_channel();
        let shows = Arc::new(AtomicUsize::new(0));
        let max_in_flight = Arc::new(AtomicUsize::new(0));
        let resolver = ScriptedResolver {
            in_flight: Arc::new(AtomicUsize::new(0)),
            max_in_flight: max_in_flight.clone(),
            started: started_sender,
            signal: None,
            shows: shows.clone(),
        };
        let (client, worker) = spawn_resolver_worker(resolver, event_sender);
        Rig {
            client,
            worker,
            events,
            started,
            max_in_flight,
            shows,
        }
    }

    fn link(name: &str) -> ParsedLink {
        parse_link(&format!("https://fuckingfast.co/abc#{name}")).unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn resolutions_run_one_at_a_time() {
        let rig = rig();
        let new_handle = || rig.client.handle(FileId::new(), CancellationToken::new());
        let (mut first, mut second, mut third) = (new_handle(), new_handle(), new_handle());
        let link = link("file.rar");

        let (a, b, c) = tokio::join!(
            first.resolve(&link),
            second.resolve(&link),
            third.resolve(&link),
        );

        assert!(a.is_ok() && b.is_ok() && c.is_ok());
        assert_eq!(rig.max_in_flight.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn cancelling_a_waiting_request_frees_the_worker_for_the_next() {
        let mut rig = rig();
        let waiting_file = FileId::new();
        let cancel = CancellationToken::new();
        let mut waiting_handle = rig.client.handle(waiting_file, cancel.clone());
        let waiting_task =
            tokio::spawn(async move { waiting_handle.resolve(&link("wait.rar")).await });
        assert_eq!(
            rig.events.recv().await,
            Some(WorkerEvent::Waiting(Some(waiting_file)))
        );

        let mut next_handle = rig.client.handle(FileId::new(), CancellationToken::new());
        let next = tokio::spawn(async move { next_handle.resolve(&link("next.rar")).await });
        cancel.cancel();

        let result = timeout(Duration::from_secs(5), next).await;
        assert!(matches!(result, Ok(Ok(Ok(_)))), "{result:?}");
        assert_eq!(rig.events.recv().await, Some(WorkerEvent::Waiting(None)));
        // The abandoned request's caller sees an error, not a hang.
        assert!(waiting_task.await.unwrap().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn already_cancelled_requests_are_answered_cancelled_without_resolving() {
        let mut rig = rig();
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let mut skipped = rig.client.handle(FileId::new(), cancelled);
        let mut wanted = rig.client.handle(FileId::new(), CancellationToken::new());

        let skipped_result = skipped.resolve(&link("skipped.rar")).await;
        let result = wanted.resolve(&link("wanted.rar")).await;

        assert!(matches!(skipped_result, Err(ResolveError::Cancelled)));
        assert!(result.is_ok());
        assert_eq!(rig.started.recv().await.as_deref(), Some("wanted.rar"));
        assert!(
            rig.started.try_recv().is_err(),
            "the cancelled file never started"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn waiting_signal_is_reported_with_the_file_id_then_cleared() {
        let mut rig = rig();
        let file = FileId::new();
        let mut handle = rig.client.handle(file, CancellationToken::new());

        let result = handle.resolve(&link("click.rar")).await;

        assert!(result.is_ok());
        assert_eq!(
            rig.events.recv().await,
            Some(WorkerEvent::Waiting(Some(file)))
        );
        assert_eq!(rig.events.recv().await, Some(WorkerEvent::Waiting(None)));
    }

    #[tokio::test(start_paused = true)]
    async fn handle_returns_worker_gone_after_the_worker_stops() {
        let rig = rig();
        let mut handle = rig.client.handle(FileId::new(), CancellationToken::new());
        rig.worker.abort();
        let _ = rig.worker.await;

        let result = handle.resolve(&link("file.rar")).await;

        assert!(matches!(result, Err(ResolveError::WorkerGone)));
    }

    #[tokio::test(start_paused = true)]
    async fn worker_returns_the_resolver_when_every_sender_is_dropped() {
        let rig = rig();
        let Rig { client, worker, .. } = rig;

        drop(client);

        assert!(timeout(Duration::from_secs(5), worker).await.is_ok());
    }

    /// Waits (in paused test time) until the resolver has seen `wanted` show requests.
    async fn wait_for_shows(shows: &AtomicUsize, wanted: usize) {
        let waiting = async {
            while shows.load(Ordering::SeqCst) < wanted {
                sleep(Duration::from_millis(10)).await;
            }
        };
        assert!(timeout(Duration::from_secs(5), waiting).await.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn a_show_request_reaches_the_resolver_between_resolves() {
        let rig = rig();

        rig.client.window_control().show();

        wait_for_shows(&rig.shows, 1).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_show_request_waits_until_the_running_resolve_is_over() {
        let rig = rig();
        let cancel = CancellationToken::new();
        let mut handle = rig.client.handle(FileId::new(), cancel.clone());
        let waiting = tokio::spawn(async move { handle.resolve(&link("wait.rar")).await });
        sleep(WORK_TIME).await;

        rig.client.window_control().show();
        sleep(WORK_TIME).await;
        assert_eq!(rig.shows.load(Ordering::SeqCst), 0);

        cancel.cancel();
        wait_for_shows(&rig.shows, 1).await;
        assert!(waiting.await.unwrap().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn the_worker_ends_when_clients_drop_even_if_a_window_control_lives() {
        let rig = rig();
        let Rig { client, worker, .. } = rig;
        let control = client.window_control();

        drop(client);

        assert!(timeout(Duration::from_secs(5), worker).await.is_ok());
        control.show();
    }
}
