//! Fakes and helpers for the queue tests: a host that serves scripted
//! bodies, a resolver that can ask for a click, and polling helpers.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use fitgal_core::download::{FetchRequest, FetchResponse, HttpFetcher, RetryPolicy};
use fitgal_core::links::{ParsedLink, parse_link};
use fitgal_core::queue::worker::spawn_resolver_worker;
use fitgal_core::queue::{
    FileId, FileStatus, FileView, GameId, Origin, QueueConfig, QueueEvent, QueueHandle,
    QueueSnapshot, spawn_queue,
};
use fitgal_core::resolve::{LinkResolver, Resolved};
use fitgal_core::store::DEFAULT_CONCURRENT;
use fitgal_core::window::{Clock, Schedule, SystemClock, WallTime};
use fitgal_core::{DownloadError, ResolveError};
use futures::StreamExt;
use futures::stream;
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time::{sleep, timeout};
use url::Url;

/// How one request to the fake host is answered.
#[derive(Clone)]
pub enum Behavior {
    /// The whole rest of the file at once.
    Serve { total: u64 },
    /// `chunk` bytes every `interval`, until the file is complete.
    Trickle {
        total: u64,
        chunk: u64,
        interval: Duration,
    },
    /// `first` bytes, then silence forever.
    Stall { total: u64, first: u64 },
    /// This status and no body.
    Status(u16),
}

/// What the fake host knows about one file name.
struct Script {
    behaviors: Vec<Behavior>,
    requests: AtomicUsize,
    last_start: AtomicU64,
}

/// An `HttpFetcher` that never touches the network. The file name is the
/// last segment of the URL. Request `n` of a file gets behavior `n` of its
/// script (the last one repeats); an unscripted file is served as 10 bytes.
#[derive(Clone)]
pub struct FakeFetcher {
    scripts: Arc<HashMap<String, Script>>,
    total_requests: Arc<AtomicUsize>,
}

impl FakeFetcher {
    pub fn new() -> FakeFetcher {
        FakeFetcher {
            scripts: Arc::new(HashMap::new()),
            total_requests: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Adds the script for `name`. Call it before the fetcher is shared.
    pub fn script(mut self, name: &str, behaviors: Vec<Behavior>) -> FakeFetcher {
        let scripts = Arc::get_mut(&mut self.scripts).expect("script() runs before sharing");
        scripts.insert(
            name.to_string(),
            Script {
                behaviors,
                requests: AtomicUsize::new(0),
                last_start: AtomicU64::new(0),
            },
        );
        self
    }

    /// How many requests the host has answered, for all files.
    pub fn requests(&self) -> usize {
        self.total_requests.load(Ordering::SeqCst)
    }

    /// How many requests a scripted file received.
    pub fn requests_for(&self, name: &str) -> usize {
        self.scripts
            .get(name)
            .map_or(0, |script| script.requests.load(Ordering::SeqCst))
    }

    /// The `Range` start of a scripted file's latest request (0 for none).
    pub fn last_start(&self, name: &str) -> u64 {
        self.scripts
            .get(name)
            .map_or(0, |script| script.last_start.load(Ordering::SeqCst))
    }

    fn behavior_for(&self, name: &str, start: u64) -> Behavior {
        self.total_requests.fetch_add(1, Ordering::SeqCst);
        match self.scripts.get(name) {
            Some(script) => {
                let index: usize = script.requests.fetch_add(1, Ordering::SeqCst);
                script.last_start.store(start, Ordering::SeqCst);
                script.behaviors[index.min(script.behaviors.len() - 1)].clone()
            }
            None => Behavior::Serve { total: 10 },
        }
    }
}

impl HttpFetcher for FakeFetcher {
    async fn fetch(&self, request: FetchRequest<'_>) -> Result<FetchResponse, DownloadError> {
        let name: String = request
            .url
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .unwrap_or("")
            .to_string();
        let start: u64 = request.start.unwrap_or(0);
        Ok(response_for(self.behavior_for(&name, start), start))
    }
}

fn bytes_of(count: u64) -> Result<Bytes, DownloadError> {
    Ok(Bytes::from(vec![b'x'; count as usize]))
}

/// The status line, headers and body for a behavior and a request start.
fn response_for(behavior: Behavior, start: u64) -> FetchResponse {
    let total: u64 = match &behavior {
        Behavior::Serve { total }
        | Behavior::Trickle { total, .. }
        | Behavior::Stall { total, .. } => *total,
        Behavior::Status(status) => {
            return FetchResponse {
                status: *status,
                content_length: None,
                content_range: None,
                content_type: None,
                body: Box::pin(stream::empty()),
            };
        }
    };
    if start > 0 && start >= total {
        return FetchResponse {
            status: 416,
            content_length: None,
            content_range: Some(format!("bytes */{total}")),
            content_type: None,
            body: Box::pin(stream::empty()),
        };
    }
    let remaining: u64 = total - start;
    let (status, content_length, content_range) = if start == 0 {
        (200, Some(total), None)
    } else {
        (
            206,
            None,
            Some(format!("bytes {start}-{}/{total}", total - 1)),
        )
    };
    FetchResponse {
        status,
        content_length,
        content_range,
        content_type: None,
        body: body_for(behavior, remaining),
    }
}

fn body_for(behavior: Behavior, remaining: u64) -> fitgal_core::download::BodyStream {
    match behavior {
        Behavior::Serve { .. } | Behavior::Status(_) => {
            Box::pin(stream::iter([bytes_of(remaining)]))
        }
        Behavior::Trickle {
            chunk, interval, ..
        } => Box::pin(stream::unfold(remaining, move |left| async move {
            if left == 0 {
                return None;
            }
            sleep(interval).await;
            let count: u64 = chunk.min(left);
            Some((bytes_of(count), left - count))
        })),
        Behavior::Stall { first, .. } => {
            Box::pin(stream::iter([bytes_of(first.min(remaining))]).chain(stream::pending()))
        }
    }
}

/// Says "a click is needed" while it lives, like the real resolver does.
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

/// A resolver whose behaviour depends on the file name: a name starting with
/// `wait` asks for a click and never finishes; a name starting with `flaky`
/// resolves the first time and then asks for a click every time; anything
/// else resolves at once. Every resolution is reported on `started`.
pub struct FakeResolver {
    started: mpsc::UnboundedSender<String>,
    signal: Option<watch::Sender<bool>>,
    calls: HashMap<String, u32>,
}

impl LinkResolver for FakeResolver {
    async fn resolve(&mut self, link: &ParsedLink) -> Result<Resolved, ResolveError> {
        let name: String = link.filename().to_string();
        let _ = self.started.send(name.clone());
        let call: u32 = {
            let count = self.calls.entry(name.clone()).or_insert(0);
            *count += 1;
            *count
        };
        if name.starts_with("wait") || (name.starts_with("flaky") && call > 1) {
            let _click = ClickGuard::raise(self.signal.as_ref());
            std::future::pending::<()>().await;
        }
        Ok(Resolved {
            direct_url: Url::parse(&format!("https://dl.example.invalid/dl/{name}")).unwrap(),
            cookies: Vec::new(),
            user_agent: "FitGalTest/1.0".to_string(),
            click_needed: false,
        })
    }

    fn set_waiting_signal(&mut self, signal: watch::Sender<bool>) {
        self.signal = Some(signal);
    }
}

/// A running queue and the names of the files the resolver has been asked about.
pub struct Rig {
    pub queue: QueueHandle,
    pub resolved: mpsc::UnboundedReceiver<String>,
}

impl Rig {
    /// The names resolved since the last call.
    pub fn resolved_so_far(&mut self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        while let Ok(name) = self.resolved.try_recv() {
            names.push(name);
        }
        names
    }
}

/// Two quick attempts, with waits of a millisecond or two.
pub fn quick_retry() -> RetryPolicy {
    RetryPolicy {
        max_attempts: 2,
        base: Duration::from_millis(1),
        cap: Duration::from_millis(2),
    }
}

/// Starts a queue that keeps its files in `state_dir`.
pub async fn start_queue(state_dir: &Path, fetcher: FakeFetcher) -> Rig {
    start_queue_full(state_dir, fetcher, quick_retry(), None, DEFAULT_CONCURRENT).await
}

/// Like [`start_queue`], starting with this download limit.
pub async fn start_queue_with_limit(
    state_dir: &Path,
    fetcher: FakeFetcher,
    max_concurrent: usize,
) -> Rig {
    start_queue_full(state_dir, fetcher, quick_retry(), None, max_concurrent).await
}

/// Like [`start_queue`], counting every successful save of `state.json`.
pub async fn start_queue_counting(
    state_dir: &Path,
    fetcher: FakeFetcher,
    save_counter: Option<Arc<AtomicUsize>>,
) -> Rig {
    start_queue_full(
        state_dir,
        fetcher,
        quick_retry(),
        save_counter,
        DEFAULT_CONCURRENT,
    )
    .await
}

/// Starts a queue with every knob a test may want, on the real clock and
/// with the download window switched off.
pub async fn start_queue_full(
    state_dir: &Path,
    fetcher: FakeFetcher,
    retry: RetryPolicy,
    save_counter: Option<Arc<AtomicUsize>>,
    max_concurrent: usize,
) -> Rig {
    start_queue_configured(
        state_dir,
        fetcher,
        retry,
        save_counter,
        max_concurrent,
        Schedule::default(),
        Arc::new(SystemClock),
    )
    .await
}

/// A clock a test moves by hand. Clones share the same time.
#[derive(Clone)]
pub struct FakeClock(Arc<Mutex<WallTime>>);

impl FakeClock {
    pub fn new(weekday: u8, hour: u16, minute: u16) -> FakeClock {
        FakeClock(Arc::new(Mutex::new(WallTime {
            weekday,
            minute: hour * 60 + minute,
        })))
    }

    /// Moves the clock.
    pub fn set(&self, weekday: u8, hour: u16, minute: u16) {
        *self.0.lock().unwrap() = WallTime {
            weekday,
            minute: hour * 60 + minute,
        };
    }
}

impl Clock for FakeClock {
    fn now(&self) -> WallTime {
        *self.0.lock().unwrap()
    }
}

/// A schedule that is switched on, every day, from `start_hour` to `end_hour`.
pub fn daily_window(start_hour: u16, end_hour: u16) -> Schedule {
    Schedule {
        enabled: true,
        start_minute: start_hour * 60,
        end_minute: end_hour * 60,
        days: [true; 7],
    }
}

/// Starts a queue with the given download window and clock.
pub async fn start_queue_windowed(
    state_dir: &Path,
    fetcher: FakeFetcher,
    schedule: Schedule,
    clock: &FakeClock,
) -> Rig {
    start_queue_configured(
        state_dir,
        fetcher,
        quick_retry(),
        None,
        DEFAULT_CONCURRENT,
        schedule,
        Arc::new(clock.clone()),
    )
    .await
}

/// Starts a queue with every knob, the window and the clock included.
pub async fn start_queue_configured(
    state_dir: &Path,
    fetcher: FakeFetcher,
    retry: RetryPolicy,
    save_counter: Option<Arc<AtomicUsize>>,
    max_concurrent: usize,
    schedule: Schedule,
    clock: Arc<dyn Clock>,
) -> Rig {
    let (event_sender, worker_events) = mpsc::unbounded_channel();
    let (started_sender, resolved) = mpsc::unbounded_channel();
    let resolver = FakeResolver {
        started: started_sender,
        signal: None,
        calls: HashMap::new(),
    };
    let (client, _worker) = spawn_resolver_worker(resolver, event_sender);
    let queue = spawn_queue(QueueConfig {
        state_dir: state_dir.to_path_buf(),
        max_concurrent,
        fetcher,
        retry,
        resolver: client,
        worker_events,
        save_counter,
        schedule,
        clock,
        extractor: Arc::new(fitgal_core::extract::ToolExtractor::new()),
        auto_extract: false,
        extract_target: fitgal_core::extract::ExtractTarget::Subfolder,
    })
    .await
    .unwrap();
    Rig { queue, resolved }
}

/// The link for a file called `name` (`a.rar` becomes `.../ida rar#a.rar`).
pub fn link(name: &str) -> ParsedLink {
    let id: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    parse_link(&format!("https://fuckingfast.co/id{id}#{name}")).unwrap()
}

/// Adds a game holding one file per name, in this order.
pub async fn add_game(queue: &QueueHandle, folder: &Path, names: &[&str]) -> GameId {
    let links: Vec<ParsedLink> = names.iter().map(|name| link(name)).collect();
    queue
        .add_game(
            "Some Game".to_string(),
            folder.to_path_buf(),
            links,
            Origin::Pasted,
            Vec::new(),
        )
        .await
        .unwrap()
}

/// Adds a game like [`add_game`] and switches its scheduling on.
pub async fn add_scheduled_game(queue: &QueueHandle, folder: &Path, names: &[&str]) -> GameId {
    let id: GameId = add_game(queue, folder, names).await;
    queue.set_game_scheduled(id, true).await.unwrap();
    id
}

/// The folder a test game downloads into.
pub fn game_dir(root: &Path, name: &str) -> PathBuf {
    root.join("games").join(name)
}

/// The file called `name`. Panics if there is none.
pub fn file_named<'a>(snapshot: &'a QueueSnapshot, name: &str) -> &'a FileView {
    snapshot
        .games
        .iter()
        .flat_map(|game| game.files.iter())
        .find(|file| file.filename == name)
        .unwrap_or_else(|| panic!("no file called {name} in {snapshot:?}"))
}

pub fn status_of(snapshot: &QueueSnapshot, name: &str) -> FileStatus {
    file_named(snapshot, name).status
}

pub fn id_of(snapshot: &QueueSnapshot, name: &str) -> FileId {
    file_named(snapshot, name).id
}

/// How many files hold a download slot.
pub fn active_count(snapshot: &QueueSnapshot) -> usize {
    snapshot
        .games
        .iter()
        .flat_map(|game| game.files.iter())
        .filter(|file| file.status.is_active())
        .count()
}

/// Asks for snapshots every 10 ms until `condition` holds; panics after 10 s.
pub async fn wait_until(
    queue: &QueueHandle,
    what: &str,
    mut condition: impl FnMut(&QueueSnapshot) -> bool,
) -> QueueSnapshot {
    let polling = async {
        loop {
            let snapshot: QueueSnapshot = queue.snapshot().await.unwrap();
            if condition(&snapshot) {
                return snapshot;
            }
            sleep(Duration::from_millis(10)).await;
        }
    };
    match timeout(Duration::from_secs(10), polling).await {
        Ok(snapshot) => snapshot,
        Err(_) => {
            let last = queue.snapshot().await;
            panic!("timed out waiting for {what}; last snapshot: {last:?}");
        }
    }
}

/// Waits for an event that `matches`; panics after 10 s.
pub async fn wait_for_event(
    events: &mut broadcast::Receiver<QueueEvent>,
    what: &str,
    matches: impl Fn(&QueueEvent) -> bool,
) -> QueueEvent {
    let listening = async {
        loop {
            let event: QueueEvent = events.recv().await.unwrap();
            if matches(&event) {
                return event;
            }
        }
    };
    timeout(Duration::from_secs(10), listening)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

/// A short pause, to let the queue do something it should *not* do.
pub async fn settle() {
    sleep(Duration::from_millis(300)).await;
}

/// Milliseconds, for readable scripts.
pub fn ms(count: u64) -> Duration {
    Duration::from_millis(count)
}

/// Waits until the `.part` file at `path` holds at least `at_least` bytes.
///
/// The engine publishes progress at most every 250 ms, so a test that wants
/// "some bytes arrived" looks at the disk instead of the snapshot.
pub async fn wait_for_part(path: &Path, at_least: u64) {
    let polling = async {
        loop {
            let length: u64 = std::fs::metadata(path).map_or(0, |metadata| metadata.len());
            if length >= at_least {
                return;
            }
            sleep(Duration::from_millis(10)).await;
        }
    };
    if timeout(Duration::from_secs(10), polling).await.is_err() {
        panic!(
            "timed out waiting for {} to reach {at_least} bytes",
            path.display()
        );
    }
}

/// Waits until nothing exists at `path`. Deletes run in the background, so a
/// test that checks a deleted file waits for it instead of looking once.
pub async fn wait_until_gone(path: &Path) {
    let polling = async {
        while path.exists() {
            sleep(Duration::from_millis(10)).await;
        }
    };
    if timeout(Duration::from_secs(10), polling).await.is_err() {
        panic!("timed out waiting for {} to be deleted", path.display());
    }
}

/// Lets other tasks run for a moment, in real time: yields to the scheduler
/// and sleeps the thread a little so blocking disk work can finish. Needed
/// on a paused clock, where `sleep` would jump forward instead of waiting.
pub async fn pump() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Pumps until `counter` reaches `at_least`; panics after about 5 s of real time.
pub async fn wait_for_count(counter: &AtomicUsize, at_least: usize) {
    for _ in 0..250 {
        if counter.load(Ordering::SeqCst) >= at_least {
            return;
        }
        pump().await;
    }
    panic!("the counter never reached {at_least}");
}
