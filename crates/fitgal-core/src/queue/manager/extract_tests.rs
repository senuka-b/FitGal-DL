//! Tests of the manager's extraction rules. The end-to-end ones start a real
//! queue on a prepared state file and a [`FakeExtractor`]; the race tests call
//! the manager's handlers directly so no scheduling luck decides the order.

use std::path::Path;
use std::time::Duration;

use futures::FutureExt;
use futures::future::BoxFuture;
use tempfile::TempDir;
use tokio::time::{sleep, timeout};

use super::*;
use crate::download::{FetchRequest, FetchResponse};
use crate::error::ResolveError;
use crate::extract::RunOutcome;
use crate::extract::fake::FakeExtractor;
use crate::extract::fs_ops::{OUTPUT_DIR, STAGING_DIR};
use crate::extract::{
    ExtractError, ExtractFailure, ExtractJob, ExtractTarget, Extractor, Password, SetListing,
    ToolRef, Tools,
};
use crate::links::{ParsedLink, parse_link};
use crate::queue::worker::spawn_resolver_worker;
use crate::resolve::{LinkResolver, Resolved};
use crate::window::SystemClock;

const WAIT: Duration = Duration::from_secs(5);

#[derive(Clone)]
struct NoFetcher;

impl HttpFetcher for NoFetcher {
    async fn fetch(&self, _request: FetchRequest<'_>) -> Result<FetchResponse, DownloadError> {
        Err(DownloadError::Network("unused".to_string()))
    }
}

struct NoResolver;

impl LinkResolver for NoResolver {
    async fn resolve(&mut self, _link: &ParsedLink) -> Result<Resolved, ResolveError> {
        Err(ResolveError::WorkerGone)
    }
}

/// A fake that asks for a password at the listing, like an encrypted archive.
struct NeedsPassword(FakeExtractor);

impl Extractor for NeedsPassword {
    fn tools(&self) -> Tools {
        self.0.tools()
    }

    fn list_set<'a>(
        &'a self,
        tool: &'a ToolRef,
        first_volume: &'a Path,
        password: Option<&'a Password>,
    ) -> BoxFuture<'a, Result<SetListing, ExtractError>> {
        if password.is_none() {
            return async {
                Err(ExtractError {
                    reason: ExtractFailure::NeedsPassword,
                    message: "This archive needs a password.".to_string(),
                })
            }
            .boxed();
        }
        self.0.list_set(tool, first_volume, password)
    }

    fn extract(
        &self,
        job: ExtractJob,
        progress: mpsc::UnboundedSender<u8>,
        cancel: CancellationToken,
    ) -> BoxFuture<'_, Result<(), ExtractError>> {
        self.0.extract(job, progress, cancel)
    }

    fn free_space(&self, path: &Path) -> std::io::Result<u64> {
        self.0.free_space(path)
    }
}

fn fake_with_7z() -> FakeExtractor {
    FakeExtractor::with_tools(Tools {
        seven_zip: Some(PathBuf::from("7z")),
        unrar: None,
    })
}

const ARCHIVES: [(&str, FileStatus); 2] = [
    ("g.part1.rar", FileStatus::Done),
    ("g.part2.rar", FileStatus::Done),
];

/// A game whose files exist on disk with one byte each.
fn make_game(root: &Path, tag: &str, files: &[(&str, FileStatus)], extraction: Extraction) -> Game {
    let folder = root.join(tag);
    std::fs::create_dir_all(&folder).unwrap();
    let files = files
        .iter()
        .map(|(name, status)| {
            std::fs::write(folder.join(name), b"x").unwrap();
            let id_text: String = format!("{tag}{name}")
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect();
            File {
                id: FileId::new(),
                link: parse_link(&format!("https://fuckingfast.co/id{id_text}#{name}")).unwrap(),
                status: *status,
                bytes_done: 1,
                bytes_total: Some(1),
                attempts: 0,
                last_error: None,
                link_replaced: false,
            }
        })
        .collect();
    Game {
        id: GameId::new(),
        name: tag.to_string(),
        folder,
        created_at: 0,
        origin: Some(Origin::Pasted),
        scheduled: false,
        extraction,
        delete_archives: false,
        delete_mode: DeleteMode::default(),
        files,
        left_out: Vec::new(),
    }
}

/// Starts a real queue on a state file holding `games`.
async fn start(
    state_dir: &Path,
    games: &[Game],
    extractor: Arc<dyn Extractor>,
    auto_extract: bool,
    extract_target: ExtractTarget,
) -> QueueHandle {
    write_atomic(&state_dir.join(STATE_FILE), &encode_state(games).unwrap()).unwrap();
    let (event_sender, worker_events) = mpsc::unbounded_channel();
    let (resolver, _worker) = spawn_resolver_worker(NoResolver, event_sender);
    spawn_queue(QueueConfig {
        state_dir: state_dir.to_path_buf(),
        max_concurrent: 3,
        fetcher: NoFetcher,
        retry: RetryPolicy::default(),
        resolver,
        worker_events,
        save_counter: None,
        schedule: Schedule::default(),
        clock: Arc::new(SystemClock),
        extractor,
        auto_extract,
        extract_target,
    })
    .await
    .unwrap()
}

async fn extraction_of(queue: &QueueHandle, game: GameId) -> Extraction {
    let snapshot = queue.snapshot().await.unwrap();
    snapshot
        .games
        .iter()
        .find(|g| g.id == game)
        .map(|g| g.extraction.clone())
        .expect("the game is in the queue")
}

/// Polls until the game's extraction satisfies `want`.
async fn wait_for(
    queue: &QueueHandle,
    game: GameId,
    what: &str,
    want: impl Fn(&Extraction) -> bool,
) -> Extraction {
    let deadline = Instant::now() + WAIT;
    loop {
        let current = extraction_of(queue, game).await;
        if want(&current) {
            return current;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}; the state is {current:?}"
        );
        sleep(Duration::from_millis(10)).await;
    }
}

async fn wait_calls(fake: &FakeExtractor, count: usize) {
    let deadline = Instant::now() + WAIT;
    while fake.calls().len() < count {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {count} extract calls, saw {}",
            fake.calls().len()
        );
        sleep(Duration::from_millis(10)).await;
    }
}

async fn stop(queue: &QueueHandle) {
    timeout(WAIT, queue.shutdown())
        .await
        .expect("shutdown must not hang")
        .unwrap();
}

fn is_extracting(state: &Extraction) -> bool {
    matches!(state, Extraction::Extracting { .. })
}

// ----- the manager driven directly -----

struct Harness {
    manager: Manager<NoFetcher>,
    finished: mpsc::UnboundedReceiver<extraction::ExtractFinished>,
    fake: FakeExtractor,
    game: GameId,
    _root: TempDir,
    _deleted: mpsc::UnboundedReceiver<PathBuf>,
    _downloads: mpsc::UnboundedReceiver<TaskFinished>,
    events: broadcast::Receiver<QueueEvent>,
}

fn harness(files: &[(&str, FileStatus)], auto_extract: bool) -> Harness {
    let root = tempfile::tempdir().unwrap();
    let game = make_game(root.path(), "game", files, Extraction::NotStarted);
    let game_id = game.id;
    let fake = fake_with_7z();
    let (event_sender, _worker_events) = mpsc::unbounded_channel();
    let (resolver, _worker) = spawn_resolver_worker(NoResolver, event_sender);
    let (deleted_sender, deleted) = mpsc::unbounded_channel();
    let (finished_sender, downloads) = mpsc::unbounded_channel();
    let (extract_sender, finished) = mpsc::unbounded_channel();
    let (events, event_receiver) = broadcast::channel(256);
    let manager = Manager {
        games: vec![game],
        max_concurrent: 3,
        state_dir: root.path().join("state"),
        fetcher: NoFetcher,
        retry: RetryPolicy::default(),
        resolver,
        running: HashMap::new(),
        resolver_waiting: None,
        pending_game_removal: HashSet::new(),
        events,
        finished_sender,
        deleting: HashMap::new(),
        deleted_sender,
        dirty: false,
        shutting_down: false,
        shutdown_replies: Vec::new(),
        interrupted: Vec::new(),
        save_counter: None,
        window: Schedule::default(),
        clock: Arc::new(SystemClock),
        extractor: Arc::new(fake.clone()),
        extracting: HashMap::new(),
        extract_finished_sender: extract_sender,
        next_extract_run: 0,
        auto_extract,
        extract_target: ExtractTarget::Subfolder,
        moving: None,
        old_copy_deletes: 0,
        move_finished_sender: mpsc::unbounded_channel().0,
        mover: Arc::new(crate::relocate::move_tree),
    };
    Harness {
        manager,
        finished,
        fake,
        game: game_id,
        _root: root,
        _deleted: deleted,
        _downloads: downloads,
        events: event_receiver,
    }
}

impl Harness {
    fn extraction(&self) -> Extraction {
        self.manager.games[0].extraction.clone()
    }

    /// Makes the file `name` a running download and ends it successfully.
    fn download_done(&mut self, name: &str) {
        let file = self.manager.games[0]
            .files
            .iter_mut()
            .find(|f| f.link.filename() == name)
            .unwrap();
        file.status = FileStatus::Downloading;
        let id = file.id;
        let (_progress_sender, progress) = watch::channel(Progress::default());
        self.manager.running.insert(
            id,
            Running {
                cancel: CancellationToken::new(),
                progress,
                last_seen: Progress::default(),
                stop: None,
            },
        );
        self.manager.handle_finished(TaskFinished {
            file: id,
            result: Ok(DownloadOutcome::Done {
                path: PathBuf::from("/unused"),
                total: 1,
            }),
        });
    }

    /// Waits for the next finished extraction task and handles it.
    async fn pump(&mut self) {
        let done = timeout(WAIT, self.finished.recv())
            .await
            .expect("an extraction should finish")
            .expect("the channel is open");
        self.manager.handle_extract_finished(done);
    }

    fn drain_events(&mut self) -> Vec<QueueEvent> {
        let mut out = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            out.push(event);
        }
        out
    }
}

#[tokio::test]
async fn last_file_done_starts_extraction_automatically() {
    let mut h = harness(
        &[
            ("g.part1.rar", FileStatus::Done),
            ("g.part2.rar", FileStatus::Downloading),
        ],
        true,
    );

    h.download_done("g.part2.rar");

    assert_eq!(h.extraction(), Extraction::Extracting { percent: 0 });
    assert!(h.manager.extracting.contains_key(&h.game));
    h.pump().await;
    assert_eq!(
        h.extraction(),
        Extraction::Done {
            archives_removed: false
        }
    );
    assert_eq!(h.fake.calls().len(), 1);
}

#[tokio::test]
async fn no_auto_start_when_a_file_is_still_paused() {
    let mut h = harness(
        &[
            ("g.part1.rar", FileStatus::Downloading),
            ("g.part2.rar", FileStatus::Paused),
        ],
        true,
    );

    h.download_done("g.part1.rar");

    assert_eq!(h.extraction(), Extraction::NotStarted);
    assert!(h.manager.extracting.is_empty());
}

#[tokio::test]
async fn no_auto_start_when_the_setting_is_off() {
    let mut h = harness(&[("g.part1.rar", FileStatus::Downloading)], false);

    h.download_done("g.part1.rar");

    assert_eq!(h.extraction(), Extraction::NotStarted);
    assert!(h.manager.extracting.is_empty());
}

#[tokio::test]
async fn no_auto_start_without_an_archive_file() {
    let mut h = harness(&[("setup.exe", FileStatus::Downloading)], true);

    h.download_done("setup.exe");

    assert_eq!(h.extraction(), Extraction::NotStarted);
    assert!(h.manager.extracting.is_empty());
}

#[tokio::test]
async fn a_failed_extraction_does_not_restart_by_itself() {
    let mut h = harness(&[("g.part1.rar", FileStatus::Downloading)], true);
    h.fake.fail_with(ExtractFailure::Corrupt);
    h.download_done("g.part1.rar");
    h.pump().await;
    assert!(matches!(h.extraction(), Extraction::Failed { .. }));

    h.manager.maybe_auto_extract(h.game);

    assert!(matches!(h.extraction(), Extraction::Failed { .. }));
    assert!(h.manager.extracting.is_empty());
}

#[tokio::test]
async fn a_download_finishing_during_shutdown_does_not_start_an_extraction() {
    let mut h = harness(&[("g.part1.rar", FileStatus::Downloading)], true);
    h.manager.shutting_down = true;

    h.download_done("g.part1.rar");

    assert_eq!(h.extraction(), Extraction::NotStarted);
    assert!(h.manager.extracting.is_empty());
}

#[tokio::test]
async fn progress_poll_copies_the_newest_percent_and_emits_only_changes() {
    let mut h = harness(&ARCHIVES, false);
    h.fake.hold_until_cancelled();
    h.manager.extract(h.game, None);
    h.drain_events();
    let (sender, progress) = mpsc::unbounded_channel();
    h.manager.extracting.get_mut(&h.game).unwrap().progress = progress;

    sender.send(10).unwrap();
    h.manager.poll_progress();
    assert_eq!(h.extraction(), Extraction::Extracting { percent: 10 });

    h.manager.poll_progress();
    sender.send(30).unwrap();
    sender.send(55).unwrap();
    h.manager.poll_progress();
    assert_eq!(h.extraction(), Extraction::Extracting { percent: 55 });

    let percents: Vec<u8> = h
        .drain_events()
        .into_iter()
        .filter_map(|event| match event {
            QueueEvent::ExtractProgress { percent, .. } => Some(percent),
            _ => None,
        })
        .collect();
    assert_eq!(percents, vec![10, 55]);

    h.manager.begin_shutdown(None);
    h.pump().await;
}

#[tokio::test]
async fn a_stale_finish_does_not_touch_a_newer_run() {
    let mut h = harness(&ARCHIVES, false);
    h.fake.hold_until_cancelled();
    h.manager.extract(h.game, None);
    let run = h.manager.extracting[&h.game].run;

    h.manager
        .handle_extract_finished(extraction::ExtractFinished {
            game: h.game,
            run: run + 99,
            outcome: RunOutcome::Done {
                archives_removed: true,
            },
        });

    assert_eq!(h.extraction(), Extraction::Extracting { percent: 0 });
    assert!(h.manager.extracting.contains_key(&h.game));
    h.manager.begin_shutdown(None);
    h.pump().await;
}

#[tokio::test]
async fn a_finish_for_a_game_that_is_gone_is_ignored() {
    let mut h = harness(&ARCHIVES, false);

    h.manager
        .handle_extract_finished(extraction::ExtractFinished {
            game: GameId::new(),
            run: 1,
            outcome: RunOutcome::Cancelled,
        });

    assert_eq!(h.extraction(), Extraction::NotStarted);
}

#[tokio::test]
async fn cancel_then_immediate_extract_waits_for_the_old_run_and_its_stale_finish_is_harmless() {
    let mut h = harness(&ARCHIVES, false);
    h.fake.hold_until_cancelled();
    h.manager.extract(h.game, None);
    let first = h.manager.extracting[&h.game].run;

    h.manager.cancel_extract(h.game);
    // The old run is still stopping: a second extract must not start a run
    // that would share the staging folder with the old run's cleanup.
    h.manager
        .extract(h.game, Some(Password::new("pw".to_string())));
    assert_eq!(h.manager.extracting[&h.game].run, first);

    h.pump().await;
    assert_eq!(h.extraction(), Extraction::NotStarted);
    assert!(h.manager.extracting.is_empty());

    h.manager.extract(h.game, None);
    let second = h.manager.extracting[&h.game].run;
    assert_ne!(first, second);
    h.manager
        .handle_extract_finished(extraction::ExtractFinished {
            game: h.game,
            run: first,
            outcome: RunOutcome::Cancelled,
        });
    assert_eq!(h.extraction(), Extraction::Extracting { percent: 0 });
    assert!(h.manager.extracting.contains_key(&h.game));

    h.manager.begin_shutdown(None);
    h.pump().await;
}

#[tokio::test]
async fn removal_waits_for_the_extraction_to_stop() {
    let mut h = harness(&ARCHIVES, false);
    h.fake.hold_until_cancelled();
    h.manager.extract(h.game, None);

    h.manager.remove(Target::Game(h.game), false);

    assert!(
        h.manager.games.iter().any(|g| g.id == h.game),
        "the game stays until its extraction task has stopped"
    );
    assert!(h.manager.extracting[&h.game].cancel.is_cancelled());
    h.pump().await;
    assert!(h.manager.games.is_empty());
    assert!(h.manager.extracting.is_empty());
}

#[tokio::test]
async fn a_late_done_after_a_game_removal_still_removes_the_game() {
    let mut h = harness(&ARCHIVES, false);
    h.manager.extract(h.game, None);
    h.manager.remove(Target::Game(h.game), false);

    h.pump().await;

    assert!(h.manager.games.is_empty());
}

#[tokio::test]
async fn the_password_lives_only_in_the_task() {
    let mut h = harness(&ARCHIVES, false);
    h.fake.hold_until_cancelled();

    h.manager
        .extract(h.game, Some(Password::new("S3CRET-pw".to_string())));

    let game_text = format!("{:?}", h.manager.games[0]);
    assert!(!game_text.contains("S3CRET"));
    let command = Command::Extract {
        game: h.game,
        password: Some(Password::new("S3CRET-pw".to_string())),
    };
    assert!(!format!("{command:?}").contains("S3CRET"));
    h.manager.begin_shutdown(None);
    h.pump().await;
    assert!(!format!("{:?}", h.manager.games[0]).contains("S3CRET"));
}

#[test]
fn a_failure_message_never_echoes_the_password() {
    let secret = Password::new("hunter2".to_string());
    assert_eq!(
        extraction::redact("wrong password hunter2 given", &secret),
        "wrong password *** given"
    );
    let empty = Password::new(String::new());
    assert_eq!(extraction::redact("text", &empty), "text");
}

// ----- the whole queue -----

#[tokio::test]
async fn manual_extract_works_after_auto_extract_is_off() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(games.path(), "a", &ARCHIVES, Extraction::NotStarted);
    let id = game.id;
    let fake = fake_with_7z();
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake.clone()),
        false,
        ExtractTarget::Subfolder,
    )
    .await;

    queue.extract(id, None).await.unwrap();

    let done = wait_for(&queue, id, "done", |e| matches!(e, Extraction::Done { .. })).await;
    assert_eq!(
        done,
        Extraction::Done {
            archives_removed: false
        }
    );
    assert_eq!(fake.calls().len(), 1);
    stop(&queue).await;
}

#[tokio::test]
async fn second_extract_while_running_is_ignored() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(games.path(), "a", &ARCHIVES, Extraction::NotStarted);
    let id = game.id;
    let fake = fake_with_7z();
    fake.hold_until_cancelled();
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake.clone()),
        false,
        ExtractTarget::Subfolder,
    )
    .await;

    queue.extract(id, None).await.unwrap();
    wait_calls(&fake, 1).await;
    queue.extract(id, None).await.unwrap();
    assert!(is_extracting(&extraction_of(&queue, id).await));
    sleep(Duration::from_millis(100)).await;

    assert_eq!(fake.calls().len(), 1);
    stop(&queue).await;
}

#[tokio::test]
async fn progress_is_published_and_ends_done() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(games.path(), "a", &ARCHIVES, Extraction::NotStarted);
    let id = game.id;
    let fake = fake_with_7z();
    fake.percents(vec![10, 55, 100]);
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake.clone()),
        false,
        ExtractTarget::Subfolder,
    )
    .await;
    let mut events = queue.subscribe();

    queue.extract(id, None).await.unwrap();

    let mut percents = Vec::new();
    let mut saw_extracting = false;
    let final_view = timeout(WAIT, async {
        loop {
            match events.recv().await.unwrap() {
                QueueEvent::ExtractProgress { percent, .. } => percents.push(percent),
                QueueEvent::GameChanged(view) => match view.extraction {
                    Extraction::Extracting { .. } => saw_extracting = true,
                    Extraction::Done { .. } => break view,
                    _ => {}
                },
                _ => {}
            }
        }
    })
    .await
    .expect("the game should end up done");

    assert!(saw_extracting);
    assert_eq!(percents.last(), Some(&100));
    assert!(percents.windows(2).all(|w| w[0] < w[1]), "{percents:?}");
    assert_eq!(
        final_view.extraction,
        Extraction::Done {
            archives_removed: false
        }
    );
    stop(&queue).await;
}

#[tokio::test]
async fn failure_is_stored_with_reason_and_message_and_retry_runs_again() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(games.path(), "a", &ARCHIVES, Extraction::NotStarted);
    let id = game.id;
    let fake = fake_with_7z();
    fake.fail_with(ExtractFailure::Corrupt);
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake.clone()),
        true,
        ExtractTarget::Subfolder,
    )
    .await;

    queue.extract(id, None).await.unwrap();
    let failed = wait_for(&queue, id, "failure", |e| {
        matches!(e, Extraction::Failed { .. })
    })
    .await;
    let Extraction::Failed { reason, message } = failed else {
        panic!("expected a failure");
    };
    assert_eq!(reason, ExtractFailure::Corrupt);
    assert!(!message.is_empty());

    // A failed game is not restarted by itself, only by the user.
    sleep(Duration::from_millis(100)).await;
    assert_eq!(fake.calls().len(), 1);
    queue.extract(id, None).await.unwrap();
    wait_calls(&fake, 2).await;
    wait_for(&queue, id, "second failure", |e| {
        matches!(e, Extraction::Failed { .. })
    })
    .await;

    stop(&queue).await;
    let saved = load_state(state.path()).unwrap();
    assert_eq!(
        saved[0].extraction,
        Extraction::Failed {
            reason: ExtractFailure::Corrupt,
            message
        }
    );
}

#[tokio::test]
async fn needs_password_then_extract_with_password_reaches_the_extractor_and_succeeds() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(games.path(), "a", &ARCHIVES, Extraction::NotStarted);
    let id = game.id;
    let fake = fake_with_7z();
    fake.set_unpacked_size(Some(10));
    let queue = start(
        state.path(),
        &[game],
        Arc::new(NeedsPassword(fake.clone())),
        false,
        ExtractTarget::Subfolder,
    )
    .await;

    queue.extract(id, None).await.unwrap();
    let failed = wait_for(&queue, id, "needs password", |e| {
        matches!(e, Extraction::Failed { .. })
    })
    .await;
    assert!(matches!(
        failed,
        Extraction::Failed {
            reason: ExtractFailure::NeedsPassword,
            ..
        }
    ));
    assert!(fake.calls().is_empty());

    queue
        .extract(id, Some("S3CRET-pw".to_string()))
        .await
        .unwrap();
    wait_for(&queue, id, "done", |e| matches!(e, Extraction::Done { .. })).await;
    let calls = fake.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].password,
        Some(Password::new("S3CRET-pw".to_string()))
    );

    let snapshot_text = format!("{:?}", queue.snapshot().await.unwrap());
    assert!(!snapshot_text.contains("S3CRET"));
    stop(&queue).await;
    let saved = std::fs::read_to_string(state.path().join(STATE_FILE)).unwrap();
    assert!(!saved.contains("S3CRET"));
}

#[tokio::test]
async fn cancel_returns_to_not_started_and_stops_the_task() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(games.path(), "a", &ARCHIVES, Extraction::NotStarted);
    let id = game.id;
    let fake = fake_with_7z();
    fake.hold_until_cancelled();
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake.clone()),
        false,
        ExtractTarget::Subfolder,
    )
    .await;
    queue.extract(id, None).await.unwrap();
    wait_calls(&fake, 1).await;

    queue.cancel_extract(id).await.unwrap();

    wait_for(&queue, id, "not started", |e| *e == Extraction::NotStarted).await;
    assert!(
        !games.path().join("a").join(STAGING_DIR).exists(),
        "a cancel removes the staging folder"
    );
    queue.extract(id, None).await.unwrap();
    wait_calls(&fake, 2).await;
    stop(&queue).await;
}

#[tokio::test]
async fn shutdown_during_extraction_saves_interrupted() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(games.path(), "a", &ARCHIVES, Extraction::NotStarted);
    let id = game.id;
    let fake = fake_with_7z();
    fake.hold_until_cancelled();
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake.clone()),
        false,
        ExtractTarget::Subfolder,
    )
    .await;
    queue.extract(id, None).await.unwrap();
    wait_calls(&fake, 1).await;

    stop(&queue).await;

    let saved = load_state(state.path()).unwrap();
    assert_eq!(saved[0].extraction, Extraction::Interrupted);
    assert!(
        !games.path().join("a").join(STAGING_DIR).exists(),
        "the stopped run cleaned its staging folder"
    );
}

#[tokio::test]
async fn interrupted_game_does_not_start_by_itself_after_restart() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(games.path(), "a", &ARCHIVES, Extraction::Interrupted);
    let id = game.id;
    let fake = fake_with_7z();
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake.clone()),
        true,
        ExtractTarget::Subfolder,
    )
    .await;

    sleep(Duration::from_millis(600)).await;

    assert_eq!(extraction_of(&queue, id).await, Extraction::Interrupted);
    assert!(fake.calls().is_empty());
    stop(&queue).await;
}

#[tokio::test]
async fn interrupted_subfolder_game_has_stale_staging_deleted_at_start() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(games.path(), "a", &ARCHIVES, Extraction::Interrupted);
    let staging = game.folder.join(STAGING_DIR);
    std::fs::create_dir_all(&staging).unwrap();
    std::fs::write(staging.join("half.bin"), b"half").unwrap();
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake_with_7z()),
        true,
        ExtractTarget::Subfolder,
    )
    .await;

    let deadline = Instant::now() + WAIT;
    while staging.exists() {
        assert!(Instant::now() < deadline, "the staging folder stayed");
        sleep(Duration::from_millis(10)).await;
    }
    stop(&queue).await;
}

#[tokio::test]
async fn interrupted_in_place_game_keeps_its_folder_alone_at_start() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(games.path(), "a", &ARCHIVES, Extraction::Interrupted);
    let staging = game.folder.join(STAGING_DIR);
    std::fs::create_dir_all(&staging).unwrap();
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake_with_7z()),
        true,
        ExtractTarget::InPlace,
    )
    .await;

    sleep(Duration::from_millis(300)).await;

    assert!(staging.exists());
    stop(&queue).await;
}

#[tokio::test]
async fn removing_a_game_cancels_its_extraction() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(games.path(), "a", &ARCHIVES, Extraction::NotStarted);
    let id = game.id;
    let fake = fake_with_7z();
    fake.hold_until_cancelled();
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake.clone()),
        false,
        ExtractTarget::Subfolder,
    )
    .await;
    queue.extract(id, None).await.unwrap();
    wait_calls(&fake, 1).await;

    queue.remove(Target::Game(id), false).await.unwrap();

    let deadline = Instant::now() + WAIT;
    while !queue.snapshot().await.unwrap().games.is_empty() {
        assert!(Instant::now() < deadline, "the game was never removed");
        sleep(Duration::from_millis(10)).await;
    }
    assert!(!games.path().join("a").join(STAGING_DIR).exists());
    stop(&queue).await;
}

#[tokio::test]
async fn removing_a_game_with_its_files_also_removes_its_extracted_folder() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(
        games.path(),
        "a",
        &ARCHIVES,
        Extraction::Done {
            archives_removed: false,
        },
    );
    let output = game.folder.join(OUTPUT_DIR);
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(output.join("game.exe"), b"x").unwrap();
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake_with_7z()),
        false,
        ExtractTarget::Subfolder,
    )
    .await;
    let id = queue.snapshot().await.unwrap().games[0].id;

    queue.remove(Target::Game(id), true).await.unwrap();

    let deadline = Instant::now() + WAIT;
    while output.exists() {
        assert!(Instant::now() < deadline, "the extracted folder stayed");
        sleep(Duration::from_millis(10)).await;
    }
    stop(&queue).await;
}

#[tokio::test]
async fn redownload_resets_extraction_to_not_started() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(
        games.path(),
        "a",
        &ARCHIVES,
        Extraction::Done {
            archives_removed: false,
        },
    );
    let id = game.id;
    let file = game.files[0].id;
    let fake = fake_with_7z();
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake.clone()),
        false,
        ExtractTarget::Subfolder,
    )
    .await;

    queue.redownload(Target::File(file)).await.unwrap();

    assert_eq!(extraction_of(&queue, id).await, Extraction::NotStarted);
    stop(&queue).await;
}

#[tokio::test]
async fn redownload_during_extraction_cancels_it_and_resets() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(games.path(), "a", &ARCHIVES, Extraction::NotStarted);
    let id = game.id;
    let file = game.files[0].id;
    let fake = fake_with_7z();
    fake.hold_until_cancelled();
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake.clone()),
        false,
        ExtractTarget::Subfolder,
    )
    .await;
    queue.extract(id, None).await.unwrap();
    wait_calls(&fake, 1).await;

    queue.redownload(Target::File(file)).await.unwrap();

    wait_for(&queue, id, "not started", |e| *e == Extraction::NotStarted).await;
    sleep(Duration::from_millis(100)).await;
    assert_eq!(extraction_of(&queue, id).await, Extraction::NotStarted);
    assert_eq!(fake.calls().len(), 1);
    stop(&queue).await;
}

#[tokio::test]
async fn cleanup_switch_deletes_archives_after_success_and_marks_archives_removed() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(games.path(), "a", &ARCHIVES, Extraction::NotStarted);
    let id = game.id;
    let folder = game.folder.clone();
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake_with_7z()),
        false,
        ExtractTarget::Subfolder,
    )
    .await;

    queue.set_game_delete_archives(id, true).await.unwrap();
    assert!(queue.snapshot().await.unwrap().games[0].delete_archives);
    queue.extract(id, None).await.unwrap();

    let done = wait_for(&queue, id, "done", |e| matches!(e, Extraction::Done { .. })).await;
    assert_eq!(
        done,
        Extraction::Done {
            archives_removed: true
        }
    );
    assert!(!folder.join("g.part1.rar").exists());
    assert!(!folder.join("g.part2.rar").exists());
    stop(&queue).await;
}

#[tokio::test]
async fn set_game_delete_mode_changes_the_mode_used_by_the_next_run() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(games.path(), "a", &ARCHIVES, Extraction::NotStarted);
    let id = game.id;
    let folder = game.folder.clone();
    let fake = fake_with_7z();
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake.clone()),
        false,
        ExtractTarget::Subfolder,
    )
    .await;

    queue.set_game_delete_archives(id, true).await.unwrap();
    queue
        .set_game_delete_mode(id, DeleteMode::AfterEachSet)
        .await
        .unwrap();
    assert_eq!(
        queue.snapshot().await.unwrap().games[0].delete_mode,
        DeleteMode::AfterEachSet
    );
    queue.extract(id, None).await.unwrap();

    let done = wait_for(&queue, id, "done", |e| matches!(e, Extraction::Done { .. })).await;
    assert_eq!(
        done,
        Extraction::Done {
            archives_removed: true
        }
    );
    assert_eq!(
        fake.calls()[0].output_dir,
        folder.join(OUTPUT_DIR),
        "each-set mode writes straight into extracted"
    );
    assert!(!folder.join("g.part1.rar").exists());
    stop(&queue).await;
}

#[tokio::test]
async fn extract_refused_after_archives_removed() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(
        games.path(),
        "a",
        &ARCHIVES,
        Extraction::Done {
            archives_removed: true,
        },
    );
    let id = game.id;
    let fake = fake_with_7z();
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake.clone()),
        false,
        ExtractTarget::Subfolder,
    )
    .await;

    queue.extract(id, None).await.unwrap();
    assert_eq!(
        extraction_of(&queue, id).await,
        Extraction::Done {
            archives_removed: true
        }
    );
    sleep(Duration::from_millis(100)).await;

    assert!(fake.calls().is_empty());
    stop(&queue).await;
}

#[tokio::test]
async fn two_games_can_extract_at_the_same_time() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let a = make_game(games.path(), "a", &ARCHIVES, Extraction::NotStarted);
    let b = make_game(games.path(), "b", &ARCHIVES, Extraction::NotStarted);
    let (a_id, b_id) = (a.id, b.id);
    let fake = fake_with_7z();
    fake.hold_until_cancelled();
    let queue = start(
        state.path(),
        &[a, b],
        Arc::new(fake.clone()),
        false,
        ExtractTarget::Subfolder,
    )
    .await;

    queue.extract(a_id, None).await.unwrap();
    queue.extract(b_id, None).await.unwrap();

    wait_calls(&fake, 2).await;
    assert!(is_extracting(&extraction_of(&queue, a_id).await));
    assert!(is_extracting(&extraction_of(&queue, b_id).await));
    stop(&queue).await;
}

#[tokio::test]
async fn set_extract_options_changes_target_for_the_next_run() {
    let games = TempDir::new().unwrap();
    let state = TempDir::new().unwrap();
    let game = make_game(games.path(), "a", &ARCHIVES, Extraction::NotStarted);
    let id = game.id;
    let folder = game.folder.clone();
    let fake = fake_with_7z();
    let queue = start(
        state.path(),
        &[game],
        Arc::new(fake.clone()),
        true,
        ExtractTarget::Subfolder,
    )
    .await;

    queue
        .set_extract_options(false, ExtractTarget::InPlace)
        .await
        .unwrap();
    queue.extract(id, None).await.unwrap();

    wait_for(&queue, id, "done", |e| matches!(e, Extraction::Done { .. })).await;
    assert_eq!(fake.calls()[0].output_dir, folder);
    stop(&queue).await;
}

// ----- fix round: pinned cancel intents, panic and secret scrubbing -----

#[tokio::test]
async fn redownload_of_a_file_cancels_the_running_extraction_with_a_redownload_intent() {
    let mut h = harness(&ARCHIVES, false);
    h.fake.hold_until_cancelled();
    h.manager.extract(h.game, None);
    let file = h.manager.games[0].files[0].id;

    h.manager.redownload(Target::File(file));

    let running = &h.manager.extracting[&h.game];
    assert!(running.cancel.is_cancelled());
    assert_eq!(running.stop, Some(extraction::ExtractStop::Redownload));
    assert_eq!(h.extraction(), Extraction::NotStarted);
    h.pump().await;
    assert_eq!(h.extraction(), Extraction::NotStarted);
    assert!(h.manager.extracting.is_empty());
}

#[tokio::test]
async fn removing_a_running_game_with_delete_files_removes_its_output_after_the_stop() {
    let mut h = harness(&ARCHIVES, false);
    h.fake.hold_until_cancelled();
    let output = h.manager.games[0].folder.join(OUTPUT_DIR);
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(output.join("game.exe"), b"x").unwrap();
    h.manager.extract(h.game, None);

    h.manager.remove(Target::Game(h.game), true);

    let running = &h.manager.extracting[&h.game];
    assert!(running.cancel.is_cancelled());
    assert_eq!(
        running.stop,
        Some(extraction::ExtractStop::Remove {
            delete_output: true
        })
    );
    assert!(
        output.exists(),
        "the output stays until the run has stopped"
    );
    h.pump().await;
    assert!(h.manager.games.is_empty());
    let deadline = Instant::now() + WAIT;
    while output.exists() {
        assert!(Instant::now() < deadline, "the output folder stayed");
        sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn add_local_game_creates_a_game_without_files() {
    let mut h = harness(&ARCHIVES, false);
    let folder = h._root.path().join("installed");

    let id = h
        .manager
        .add_local_game("Installed".to_string(), folder.clone())
        .unwrap();

    let game = h.manager.games.iter().find(|g| g.id == id).unwrap();
    assert!(game.files.is_empty());
    assert_eq!(game.origin, Some(Origin::Local));
    assert_eq!(game.folder, folder);
    assert_eq!(game.extraction, Extraction::NotStarted);
    assert_eq!(
        crate::queue::state::game_status(&game.files),
        crate::queue::state::GameStatus::Done
    );
}

#[tokio::test]
async fn a_local_game_folder_cannot_be_added_twice() {
    let mut h = harness(&ARCHIVES, false);
    let folder = h._root.path().join("installed");
    h.manager
        .add_local_game("Installed".to_string(), folder.clone())
        .unwrap();

    assert_eq!(
        h.manager.add_local_game("Again".to_string(), folder),
        Err(AddError::FolderInUse)
    );
    let download_folder = h.manager.games[0].folder.clone();
    assert_eq!(
        h.manager
            .add_local_game("Over a download".to_string(), download_folder),
        Err(AddError::FolderInUse)
    );
}

#[tokio::test]
async fn nested_and_parent_folders_of_another_game_are_refused() {
    let mut h = harness(&ARCHIVES, false);
    let download = h.manager.games[0].folder.clone();
    std::fs::create_dir_all(download.join("extracted")).unwrap();

    let inside = h
        .manager
        .add_local_game("Inside".to_string(), download.join("extracted"));
    let parent = h
        .manager
        .add_local_game("Parent".to_string(), h._root.path().to_path_buf());
    let dotted = h.manager.add_local_game(
        "Dotted".to_string(),
        download.join("extracted").join("..").join("extracted"),
    );

    assert_eq!(inside, Err(AddError::FolderInUse));
    assert_eq!(parent, Err(AddError::FolderInUse));
    assert_eq!(dotted, Err(AddError::FolderInUse));
    let sibling = h
        .manager
        .add_local_game("Sibling".to_string(), h._root.path().join("game2"));
    assert!(
        sibling.is_ok(),
        "a folder that only shares a prefix is free"
    );
}

#[tokio::test]
async fn add_game_refuses_the_local_origin() {
    let mut h = harness(&ARCHIVES, false);

    let result = h.manager.add_game(
        "Fake".to_string(),
        h._root.path().join("other"),
        vec![new_link("a.rar")],
        Origin::Local,
        Vec::new(),
    );

    assert_eq!(result, Err(AddError::LocalOrigin));
    assert_eq!(h.manager.games.len(), 1);
}

#[tokio::test]
async fn add_links_refuses_a_local_game() {
    let mut h = harness(&ARCHIVES, false);
    let id = h
        .manager
        .add_local_game("Installed".to_string(), h._root.path().join("installed"))
        .unwrap();

    let result = h.manager.add_links(id, vec![new_link("extra.rar")]);

    assert_eq!(result, Err(AddLinksError::LocalGame));
    assert!(
        h.manager
            .games
            .iter()
            .all(|game| game.id != id || game.files.is_empty())
    );
}

/// A folder shaped like an install that also holds the unpack output name.
fn local_install(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let folder = root.join("installed");
    let output = folder.join(OUTPUT_DIR);
    std::fs::create_dir_all(&output).unwrap();
    let inner = output.join("game.exe");
    std::fs::write(&inner, b"x").unwrap();
    let file = folder.join("save.dat");
    std::fs::write(&file, b"x").unwrap();
    (folder, output, file)
}

#[tokio::test]
async fn removing_a_local_game_never_touches_its_folder() {
    for bulk in [false, true] {
        let mut h = harness(&ARCHIVES, false);
        let (folder, output, file) = local_install(h._root.path());
        let id = h
            .manager
            .add_local_game("Installed".to_string(), folder.clone())
            .unwrap();

        if bulk {
            h.manager.bulk(
                BulkAction::Remove { delete_files: true },
                Selection::Games(vec![id]),
            );
        } else {
            h.manager.remove(Target::Game(id), true);
        }
        sleep(Duration::from_millis(150)).await;

        assert!(h.manager.games.iter().all(|g| g.id != id), "game is gone");
        assert!(output.join("game.exe").exists(), "bulk = {bulk}");
        assert!(file.exists(), "bulk = {bulk}");
        assert!(folder.exists(), "bulk = {bulk}");
    }
}

#[tokio::test]
async fn removing_one_file_of_an_extracting_game_does_not_start_a_new_run() {
    let mut h = harness(&ARCHIVES, true);
    h.fake.hold_until_cancelled();
    h.manager.extract(h.game, None);
    let file = h.manager.games[0].files[0].id;

    h.manager.remove(Target::File(file), false);

    assert_eq!(
        h.manager.extracting[&h.game].stop,
        Some(extraction::ExtractStop::Reset)
    );
    h.pump().await;
    assert_eq!(h.extraction(), Extraction::NotStarted);
    assert!(h.manager.extracting.is_empty());
    // The first run may have been stopped before it reached the extractor,
    // but a second run must never have started.
    assert!(h.fake.calls().len() <= 1);
}

#[tokio::test]
async fn a_panicking_extractor_still_ends_in_a_failed_state() {
    let mut h = harness(&ARCHIVES, false);
    h.fake.panic_on_extract();

    h.manager
        .extract(h.game, Some(Password::new("S3CRET-pw".to_string())));
    h.pump().await;

    let Extraction::Failed { reason, message } = h.extraction() else {
        panic!("expected a failure, got {:?}", h.extraction());
    };
    assert_eq!(reason, ExtractFailure::Other);
    assert!(!message.contains("S3CRET"));
    assert!(h.manager.extracting.is_empty());
}

#[tokio::test]
async fn a_failure_message_with_the_password_is_scrubbed_before_it_is_stored() {
    let mut h = harness(&ARCHIVES, false);
    h.fake.fail_with(ExtractFailure::Other);
    h.fake.failure_message("the tool said S3CRET-pw is wrong");

    h.manager
        .extract(h.game, Some(Password::new("S3CRET-pw".to_string())));
    h.pump().await;

    let Extraction::Failed { message, .. } = h.extraction() else {
        panic!("expected a failure, got {:?}", h.extraction());
    };
    assert_eq!(message, "the tool said *** is wrong");
}

// ----- bulk and last-file removal -----

impl Harness {
    /// Makes the file `name` a running download that has not been stopped yet.
    fn make_running(&mut self, name: &str) -> FileId {
        let file = self.manager.games[0]
            .files
            .iter_mut()
            .find(|f| f.link.filename() == name)
            .unwrap();
        file.status = FileStatus::Downloading;
        let id = file.id;
        let (_progress_sender, progress) = watch::channel(Progress::default());
        self.manager.running.insert(
            id,
            Running {
                cancel: CancellationToken::new(),
                progress,
                last_seen: Progress::default(),
                stop: None,
            },
        );
        id
    }

    /// Ends the download task of `id`, as a cancelled task reports.
    fn download_cancelled(&mut self, id: FileId) {
        self.manager.handle_finished(TaskFinished {
            file: id,
            result: Ok(DownloadOutcome::Cancelled { bytes_done: 0 }),
        });
    }

    fn file_ids(&self) -> Vec<FileId> {
        self.manager.games[0].files.iter().map(|f| f.id).collect()
    }

    /// How many `GameRemoved` events are waiting.
    fn game_removed_events(&mut self) -> usize {
        self.drain_events()
            .iter()
            .filter(|event| matches!(event, QueueEvent::GameRemoved(_)))
            .count()
    }
}

fn remove_all(delete_files: bool, files: Vec<FileId>) -> (BulkAction, Selection) {
    (BulkAction::Remove { delete_files }, Selection::Files(files))
}

#[tokio::test]
async fn removing_every_file_of_a_game_with_a_running_file_drops_it_after_the_task_stops() {
    let mut h = harness(&ARCHIVES, false);
    let running = h.make_running("g.part2.rar");
    let (action, selection) = remove_all(false, h.file_ids());

    h.manager.bulk(action, selection);

    // The idle file is gone at once; the running one is told to stop and the
    // game waits for its report.
    assert_eq!(h.manager.games.len(), 1);
    assert_eq!(h.manager.games[0].files.len(), 1);
    assert!(h.manager.pending_game_removal.contains(&h.game));
    let stop = h.manager.running[&running].stop;
    assert_eq!(
        stop,
        Some(StopIntent::Remove {
            delete_files: false
        })
    );
    assert!(h.manager.running[&running].cancel.is_cancelled());
    assert_eq!(h.game_removed_events(), 0);

    h.download_cancelled(running);

    assert!(h.manager.games.is_empty());
    assert!(h.manager.pending_game_removal.is_empty());
    assert_eq!(h.game_removed_events(), 1);
}

#[tokio::test]
async fn removing_every_file_while_extracting_drops_the_game_after_the_run_stops() {
    let mut h = harness(&ARCHIVES, false);
    h.fake.hold_until_cancelled();
    h.manager.extract(h.game, None);
    let (action, selection) = remove_all(false, h.file_ids());

    h.manager.bulk(action, selection);

    assert_eq!(h.manager.games.len(), 1, "the game waits for the run");
    assert!(h.manager.games[0].files.is_empty());
    assert_eq!(
        h.manager.extracting[&h.game].stop,
        Some(extraction::ExtractStop::Reset)
    );
    assert_eq!(h.game_removed_events(), 0);

    h.pump().await;

    assert!(h.manager.games.is_empty());
    assert!(h.manager.extracting.is_empty());
    assert_eq!(h.game_removed_events(), 1);
}

/// The review-focus case: every file goes while one still downloads and an
/// unpack runs. The game must go exactly once, after both have stopped,
/// whichever stops last.
async fn running_file_and_running_unpack(unpack_stops_first: bool) {
    let mut h = harness(&ARCHIVES, false);
    h.fake.hold_until_cancelled();
    h.manager.extract(h.game, None);
    let running = h.make_running("g.part2.rar");
    let (action, selection) = remove_all(false, h.file_ids());

    h.manager.bulk(action, selection);

    assert!(h.manager.pending_game_removal.contains(&h.game));
    assert!(h.manager.running[&running].cancel.is_cancelled());
    assert!(h.manager.extracting[&h.game].cancel.is_cancelled());

    if unpack_stops_first {
        h.pump().await;
        assert_eq!(h.manager.games.len(), 1, "the download has not stopped");
        assert_eq!(h.game_removed_events(), 0);
        h.download_cancelled(running);
    } else {
        h.download_cancelled(running);
        assert_eq!(h.manager.games.len(), 1, "the unpack has not stopped");
        assert_eq!(h.game_removed_events(), 0);
        h.pump().await;
    }

    assert!(h.manager.games.is_empty());
    assert!(h.manager.pending_game_removal.is_empty());
    assert_eq!(h.game_removed_events(), 1);
}

#[tokio::test]
async fn removing_every_file_with_a_download_and_an_unpack_running_waits_for_the_unpack_first() {
    running_file_and_running_unpack(true).await;
}

#[tokio::test]
async fn removing_every_file_with_a_download_and_an_unpack_running_waits_for_the_download_first() {
    running_file_and_running_unpack(false).await;
}

#[tokio::test]
async fn removing_some_files_keeps_a_finished_extraction_done() {
    for delete_files in [false, true] {
        let mut h = harness(&ARCHIVES, false);
        h.manager.games[0].extraction = Extraction::Done {
            archives_removed: false,
        };
        let output = h.manager.games[0].folder.join(OUTPUT_DIR);
        std::fs::create_dir_all(&output).unwrap();
        std::fs::write(output.join("game.exe"), b"x").unwrap();
        let first = h.file_ids()[0];
        let (action, selection) = remove_all(delete_files, vec![first]);

        h.manager.bulk(action, selection);

        assert_eq!(h.manager.games.len(), 1);
        assert_eq!(h.manager.games[0].files.len(), 1);
        assert_eq!(
            h.extraction(),
            Extraction::Done {
                archives_removed: false
            },
            "a finished unpack stays Done (delete_files = {delete_files})"
        );
        sleep(Duration::from_millis(100)).await;
        assert!(
            output.join("game.exe").exists(),
            "removing files never deletes the unpacked output (delete_files = {delete_files})"
        );
    }
}

#[tokio::test]
async fn removing_some_files_resets_extraction_to_not_started() {
    let mut h = harness(&ARCHIVES, true);
    h.fake.hold_until_cancelled();
    h.manager.extract(h.game, None);
    let first = h.file_ids()[0];

    let (action, selection) = remove_all(false, vec![first]);
    h.manager.bulk(action, selection);

    assert_eq!(
        h.manager.extracting[&h.game].stop,
        Some(extraction::ExtractStop::Reset)
    );
    assert_eq!(h.extraction(), Extraction::NotStarted);
    h.pump().await;
    assert_eq!(h.extraction(), Extraction::NotStarted);
}

#[tokio::test]
async fn removing_the_last_file_never_deletes_the_unpacked_output() {
    let mut h = harness(&[("g.part1.rar", FileStatus::Done)], false);
    h.manager.games[0].extraction = Extraction::Done {
        archives_removed: false,
    };
    let output = h.manager.games[0].folder.join(OUTPUT_DIR);
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(output.join("game.exe"), b"x").unwrap();
    let (action, selection) = remove_all(true, h.file_ids());

    h.manager.bulk(action, selection);

    assert!(h.manager.games.is_empty());
    sleep(Duration::from_millis(100)).await;
    assert!(output.join("game.exe").exists());
}

#[tokio::test]
async fn removing_the_rest_while_an_earlier_removal_is_still_stopping_drops_the_game_once() {
    let mut h = harness(&ARCHIVES, false);
    let running = h.make_running("g.part2.rar");
    let idle = h.file_ids()[0];

    let (action, selection) = remove_all(false, vec![running]);
    h.manager.bulk(action, selection);
    assert!(
        !h.manager.pending_game_removal.contains(&h.game),
        "one file is still here"
    );
    let (action, selection) = remove_all(false, vec![idle]);
    h.manager.bulk(action, selection);

    assert!(h.manager.pending_game_removal.contains(&h.game));
    assert_eq!(h.manager.games.len(), 1, "the stopping task is not done");
    assert_eq!(h.game_removed_events(), 0);

    h.download_cancelled(running);

    assert!(h.manager.games.is_empty());
    assert!(h.manager.pending_game_removal.is_empty());
    assert_eq!(h.game_removed_events(), 1);
}

#[tokio::test]
async fn removing_the_idle_file_first_and_the_running_one_second_drops_the_game_once() {
    let mut h = harness(&ARCHIVES, false);
    let running = h.make_running("g.part2.rar");
    let idle = h.file_ids()[0];

    let (action, selection) = remove_all(false, vec![idle]);
    h.manager.bulk(action, selection);
    let (action, selection) = remove_all(false, vec![running]);
    h.manager.bulk(action, selection);

    assert!(h.manager.pending_game_removal.contains(&h.game));
    assert_eq!(h.game_removed_events(), 0);

    h.download_cancelled(running);

    assert!(h.manager.games.is_empty());
    assert_eq!(h.game_removed_events(), 1);
}

// ----- adding links to a game -----

fn new_link(name: &str) -> ParsedLink {
    let id: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    parse_link(&format!("https://fuckingfast.co/idnew{id}#{name}")).unwrap()
}

/// How many `GameChanged` events are waiting, with the file count of each.
fn game_changed_file_counts(h: &mut Harness) -> Vec<usize> {
    h.drain_events()
        .into_iter()
        .filter_map(|event| match event {
            QueueEvent::GameChanged(view) => Some(view.files.len()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn add_links_resets_a_finished_extraction_to_not_started() {
    let mut h = harness(&ARCHIVES, false);
    h.manager.games[0].extraction = Extraction::Done {
        archives_removed: false,
    };
    h.drain_events();

    let result = h.manager.add_links(h.game, vec![new_link("extra.rar")]);

    assert_eq!(result.unwrap().added.len(), 1);
    assert_eq!(h.extraction(), Extraction::NotStarted);
    assert_eq!(h.manager.games[0].files.len(), 3);
    assert_eq!(
        game_changed_file_counts(&mut h),
        [3],
        "one GameChanged, with the new file in it"
    );
    assert!(h.manager.dirty);
}

#[tokio::test]
async fn add_links_stops_a_running_extraction() {
    let mut h = harness(&ARCHIVES, false);
    h.fake.hold_until_cancelled();
    h.manager.extract(h.game, None);
    assert!(h.manager.extracting.contains_key(&h.game));
    h.drain_events();

    let result = h.manager.add_links(h.game, vec![new_link("extra.rar")]);

    assert_eq!(result.unwrap().added.len(), 1);
    assert_eq!(
        h.manager.extracting[&h.game].stop,
        Some(extraction::ExtractStop::Reset)
    );
    assert!(h.manager.extracting[&h.game].cancel.is_cancelled());
    assert_eq!(h.extraction(), Extraction::NotStarted);
    assert_eq!(game_changed_file_counts(&mut h), [3]);

    h.pump().await;

    assert!(h.manager.extracting.is_empty());
    assert_eq!(h.extraction(), Extraction::NotStarted);
    assert_eq!(h.manager.games[0].files.len(), 3);
}

#[tokio::test]
async fn add_links_while_the_last_file_is_being_removed_is_refused_and_the_game_still_goes() {
    let mut h = harness(&ARCHIVES, false);
    let running = h.make_running("g.part2.rar");
    let (action, selection) = remove_all(false, h.file_ids());
    h.manager.bulk(action, selection);
    assert!(h.manager.pending_game_removal.contains(&h.game));

    let result = h.manager.add_links(h.game, vec![new_link("extra.rar")]);

    assert_eq!(result, Err(AddLinksError::GameNotFound));
    assert_eq!(h.manager.games[0].files.len(), 1, "no file was added");

    h.download_cancelled(running);

    assert!(h.manager.games.is_empty());
    assert_eq!(h.game_removed_events(), 1);
}

#[tokio::test]
async fn add_links_removes_added_links_from_left_out() {
    let mut h = harness(&ARCHIVES, false);
    let (x, y) = (new_link("x.rar"), new_link("y.rar"));
    h.manager.games[0].left_out = vec![x.clone(), y.clone()];

    h.manager.add_links(h.game, vec![x]).unwrap();

    assert_eq!(h.manager.games[0].left_out, vec![y.clone()]);

    let held: ParsedLink = h.manager.games[0].files[0].link.clone();
    h.manager.dirty = false;
    let result = h.manager.add_links(h.game, vec![held]).unwrap();

    assert!(result.added.is_empty());
    assert_eq!(h.manager.games[0].left_out, vec![y]);
    assert!(!h.manager.dirty, "nothing changed, nothing to save");
}

#[test]
fn left_out_groups_fold_parts_into_one_file() {
    let mut game = Game {
        id: GameId::new(),
        name: "G".to_string(),
        folder: PathBuf::from("/nonexistent/g"),
        created_at: 0,
        origin: Some(Origin::Pasted),
        scheduled: false,
        extraction: Extraction::NotStarted,
        delete_archives: false,
        delete_mode: DeleteMode::default(),
        files: Vec::new(),
        left_out: Vec::new(),
    };
    game.left_out = vec![new_link("x.part01.rar"), new_link("x.part02.rar")];

    let groups = left_out_groups(&game);

    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].links.len(), 2);
    assert_eq!(groups[0].links[0], game.left_out[0].url().to_string());
    assert_eq!(groups[0].links[1], game.left_out[1].url().to_string());
}
