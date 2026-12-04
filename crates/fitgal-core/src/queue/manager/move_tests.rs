//! Tests of moving a game's folder (spec 6.1, 6.2, 6.9). Most of them drive
//! the manager's handlers directly, so no scheduling luck decides the order
//! of events; the shutdown test runs the real loop. Every test works in its
//! own temp folder. The moves are real (a `rename` inside the temp folder)
//! unless a test swaps in a fake mover that copies, holds or misbehaves.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use tempfile::TempDir;
use tokio::time::timeout;

use super::moving::{MoveReport, Mover, Recovery, Throttle, has_room, recover_interrupted_move};
use super::*;
use crate::download::{FetchRequest, FetchResponse};
use crate::error::ResolveError;
use crate::extract::Tools;
use crate::extract::fake::FakeExtractor;
use crate::links::{ParsedLink, parse_link};
use crate::queue::RecoveredMove;
use crate::queue::api::{MoveError, MoveView};
use crate::queue::worker::spawn_resolver_worker;
use crate::relocate::{self, MOVE_NOTE, MoveFailure, MoveMethod, MoveNote, NotePhase};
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

// ----- games -----

/// The link of file `name` in the game `tag`, unique per game and name.
fn link(tag: &str, name: &str) -> ParsedLink {
    let id: String = format!("{tag}{name}")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    parse_link(&format!("https://fuckingfast.co/id{id}#{name}")).unwrap()
}

/// A game in `folder` with files of these statuses. Writes nothing to disk.
fn game_at(folder: PathBuf, tag: &str, files: &[(&str, FileStatus)]) -> Game {
    let files = files
        .iter()
        .map(|(name, status)| File {
            id: FileId::new(),
            link: link(tag, name),
            status: *status,
            bytes_done: 3,
            bytes_total: Some(10),
            attempts: 0,
            last_error: None,
            link_replaced: false,
        })
        .collect();
    Game {
        id: GameId::new(),
        name: tag.to_string(),
        folder,
        created_at: 0,
        origin: Some(Origin::Pasted),
        scheduled: false,
        extraction: Extraction::NotStarted,
        delete_archives: false,
        delete_mode: DeleteMode::default(),
        files,
        left_out: Vec::new(),
    }
}

/// Like [`game_at`] in `root/games/<tag>`, with each file's 3-byte `.part` on disk.
fn make_game(root: &Path, tag: &str, files: &[(&str, FileStatus)]) -> Game {
    let folder = root.join("games").join(tag);
    std::fs::create_dir_all(&folder).unwrap();
    for (name, _) in files {
        std::fs::write(folder.join(format!("{name}.part")), b"abc").unwrap();
    }
    game_at(folder, tag, files)
}

fn file_id(game: &Game, name: &str) -> FileId {
    game.files
        .iter()
        .find(|file| file.link.filename() == name)
        .map(|file| file.id)
        .unwrap()
}

// ----- movers -----

/// The real move: a `rename` within the temp folder.
fn real_mover() -> Mover {
    Arc::new(relocate::move_tree)
}

/// Copies the folder like a move to another drive, keeping the old one.
fn copying_mover() -> Mover {
    Arc::new(
        |from: &Path,
         to: &Path,
         _cancel: &CancellationToken,
         on_progress: &mut dyn FnMut(relocate::Progress)| {
            copy_tree(from, to);
            on_progress(relocate::Progress {
                bytes_done: 1,
                bytes_total: 1,
            });
            Ok(MoveMethod::Copied)
        },
    )
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A long copy: reports a little progress, then holds until cancelled. After
/// the cancel it takes `cleanup` to clean up, then sets `cleaned`.
fn holding_mover(cleanup: Duration, cleaned: Arc<AtomicBool>) -> Mover {
    Arc::new(
        move |_from: &Path,
              _to: &Path,
              cancel: &CancellationToken,
              on_progress: &mut dyn FnMut(relocate::Progress)| {
            on_progress(relocate::Progress {
                bytes_done: 1,
                bytes_total: 4,
            });
            let deadline = std::time::Instant::now() + WAIT;
            while !cancel.is_cancelled() {
                if std::time::Instant::now() > deadline {
                    return Err(MoveFailure::Io {
                        path: PathBuf::new(),
                        kind: std::io::ErrorKind::TimedOut,
                    });
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(cleanup);
            cleaned.store(true, Ordering::SeqCst);
            Err(MoveFailure::Cancelled)
        },
    )
}

/// Renames like a move within one drive, then something appears at the old
/// place, so moving the folder back cannot work.
fn blocked_after_rename_mover() -> Mover {
    Arc::new(
        |from: &Path,
         to: &Path,
         cancel: &CancellationToken,
         on_progress: &mut dyn FnMut(relocate::Progress)| {
            let method = relocate::move_tree(from, to, cancel, on_progress)?;
            std::fs::create_dir_all(from).unwrap();
            std::fs::write(from.join("intruder.txt"), b"new").unwrap();
            Ok(method)
        },
    )
}

/// Copies like [`copying_mover`], then leaves a plain file where the old
/// folder was, so deleting the old copy fails.
fn undeletable_old_copy_mover() -> Mover {
    Arc::new(
        |from: &Path,
         to: &Path,
         _cancel: &CancellationToken,
         _on_progress: &mut dyn FnMut(relocate::Progress)| {
            copy_tree(from, to);
            std::fs::remove_dir_all(from).unwrap();
            std::fs::write(from, b"not a folder").unwrap();
            Ok(MoveMethod::Copied)
        },
    )
}

/// Copies like [`copying_mover`], reporting progress 100 times in a burst,
/// far more often than four times a second.
fn bursting_mover() -> Mover {
    Arc::new(
        |from: &Path,
         to: &Path,
         _cancel: &CancellationToken,
         on_progress: &mut dyn FnMut(relocate::Progress)| {
            copy_tree(from, to);
            for bytes_done in 1..=100 {
                on_progress(relocate::Progress {
                    bytes_done,
                    bytes_total: 100,
                });
            }
            Ok(MoveMethod::Copied)
        },
    )
}

/// Starts a copy, then panics: the worker ends without a result.
fn panicking_mover() -> Mover {
    Arc::new(
        |_from: &Path,
         to: &Path,
         _cancel: &CancellationToken,
         _on_progress: &mut dyn FnMut(relocate::Progress)|
         -> Result<MoveMethod, MoveFailure> {
            std::fs::create_dir_all(to).unwrap();
            std::fs::write(to.join("a.rar.part"), b"ab").unwrap();
            panic!("the test mover broke down");
        },
    )
}

/// Makes every save of `state.json` fail: a folder sits where the save
/// writes its temporary file. `move.json` can still be written.
fn break_saves(state_dir: &Path) {
    std::fs::create_dir_all(state_dir.join(format!("{STATE_FILE}.tmp")).join("blocker")).unwrap();
}

/// The move note in `state_dir`, read without deleting it.
fn read_note(state_dir: &Path) -> MoveNote {
    serde_json::from_slice(&std::fs::read(state_dir.join(MOVE_NOTE)).unwrap()).unwrap()
}

// ----- the harness -----

/// A manager on prepared games, and the receiving ends of its channels.
struct Harness {
    manager: Manager<NoFetcher>,
    root: TempDir,
    events: broadcast::Receiver<QueueEvent>,
    reports: mpsc::UnboundedReceiver<MoveReport>,
    finished: mpsc::UnboundedReceiver<TaskFinished>,
    deleted: mpsc::UnboundedReceiver<PathBuf>,
    extracted: mpsc::UnboundedReceiver<extraction::ExtractFinished>,
    worker_events: mpsc::UnboundedReceiver<WorkerEvent>,
}

/// A manager holding `games` that moves folders for real.
fn harness(root: TempDir, games: Vec<Game>) -> Harness {
    harness_with(root, games, real_mover())
}

/// Like [`harness`], with `mover` doing the moving.
fn harness_with(root: TempDir, games: Vec<Game>, mover: Mover) -> Harness {
    let (event_sender, worker_events) = mpsc::unbounded_channel();
    let (resolver, _worker) = spawn_resolver_worker(NoResolver, event_sender);
    let (finished_sender, finished) = mpsc::unbounded_channel();
    let (deleted_sender, deleted) = mpsc::unbounded_channel();
    let (extract_sender, extracted) = mpsc::unbounded_channel();
    let (move_sender, reports) = mpsc::unbounded_channel();
    let (events, event_receiver) = broadcast::channel(256);
    let manager = Manager {
        games,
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
        extractor: Arc::new(FakeExtractor::new()),
        extracting: HashMap::new(),
        extract_finished_sender: extract_sender,
        next_extract_run: 0,
        auto_extract: false,
        extract_target: ExtractTarget::Subfolder,
        moving: None,
        old_copy_deletes: 0,
        move_finished_sender: move_sender,
        mover,
    };
    Harness {
        manager,
        root,
        events: event_receiver,
        reports,
        finished,
        deleted,
        extracted,
        worker_events,
    }
}

/// A manager whose loop runs, and what a test needs to talk to it.
struct Live {
    queue: QueueHandle,
    events: broadcast::Receiver<QueueEvent>,
    root: TempDir,
}

impl Harness {
    fn state_dir(&self) -> PathBuf {
        self.manager.state_dir.clone()
    }

    fn game(&self, id: GameId) -> &Game {
        self.manager
            .games
            .iter()
            .find(|game| game.id == id)
            .expect("the game is in the queue")
    }

    fn status(&self, file: FileId) -> FileStatus {
        self.manager
            .find_file(file)
            .map(|(_, file)| file.status)
            .expect("the file is in the queue")
    }

    fn view(&self, id: GameId) -> GameView {
        self.manager
            .snapshot()
            .games
            .into_iter()
            .find(|view| view.id == id)
            .expect("the game is in the queue")
    }

    /// Makes `file` a running download in `status`, as the scheduler would.
    fn make_running(&mut self, file: FileId, status: FileStatus) {
        let (_, found) = self.manager.find_file_mut(file).unwrap();
        found.status = status;
        let (_sender, progress) = watch::channel(Progress::default());
        self.manager.running.insert(
            file,
            Running {
                cancel: CancellationToken::new(),
                progress,
                last_seen: Progress::default(),
                stop: None,
            },
        );
    }

    async fn next_report(&mut self) -> MoveReport {
        timeout(WAIT, self.reports.recv())
            .await
            .expect("the move should report")
            .expect("the channel is open")
    }

    /// Handles the worker's progress reports and returns its result,
    /// not handled yet.
    async fn worker_result(&mut self) -> MoveReport {
        loop {
            let report = self.next_report().await;
            if matches!(report, MoveReport::Done(_)) {
                return report;
            }
            self.manager.handle_move_report(report).await;
        }
    }

    /// Lets the move go on (the worker starts once it may) and handles its
    /// reports until the move is over.
    async fn finish_move(&mut self) {
        self.manager.advance_move().await;
        while self.manager.moving.is_some() || self.manager.old_copy_deletes > 0 {
            let report = self.next_report().await;
            self.manager.handle_move_report(report).await;
        }
    }

    fn drain_events(&mut self) -> Vec<QueueEvent> {
        let mut out = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            out.push(event);
        }
        out
    }

    /// Runs the manager loop; returns the handle to talk to it.
    fn spawn(self) -> Live {
        let (command_sender, commands) = mpsc::channel(16);
        let queue = QueueHandle::new(command_sender, self.manager.events.clone());
        tokio::spawn(self.manager.run(
            commands,
            self.finished,
            self.deleted,
            self.extracted,
            self.reports,
            self.worker_events,
        ));
        Live {
            queue,
            events: self.events,
            root: self.root,
        }
    }
}

/// The `MoveFinished` of `game` among `events`, as (from, to, from_real).
/// Panics if the move failed or did not end.
fn finished_move(events: &[QueueEvent], game: GameId) -> (PathBuf, PathBuf, Option<PathBuf>) {
    events
        .iter()
        .find_map(|event| match event {
            QueueEvent::MoveFinished {
                game: moved,
                from,
                from_real,
                to,
            } if *moved == game => Some((from.clone(), to.clone(), from_real.clone())),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no MoveFinished in {events:?}"))
}

/// The warning of the `MoveOldCopyLeft` of `game` among `events`, if any.
fn old_copy_warning(events: &[QueueEvent], game: GameId) -> Option<String> {
    events.iter().find_map(|event| match event {
        QueueEvent::MoveOldCopyLeft {
            game: moved,
            warning,
            ..
        } if *moved == game => Some(warning.clone()),
        _ => None,
    })
}

/// The reason of the `MoveFailed` of `game` among `events`. Panics if the
/// move finished or did not end.
fn failure_reason(events: &[QueueEvent], game: GameId) -> String {
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, QueueEvent::MoveFinished { .. })),
        "{events:?}"
    );
    events
        .iter()
        .find_map(|event| match event {
            QueueEvent::MoveFailed {
                game: failed,
                reason,
                ..
            } if *failed == game => Some(reason.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no MoveFailed in {events:?}"))
}

async fn wait_for_event(
    events: &mut broadcast::Receiver<QueueEvent>,
    what: &str,
    wanted: impl Fn(&QueueEvent) -> bool,
) -> QueueEvent {
    timeout(WAIT, async {
        loop {
            let event = events.recv().await.unwrap();
            if wanted(&event) {
                return event;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

// ----- refusals -----

#[tokio::test]
async fn refuses_unknown_game() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Paused)]);
    let mut h = harness(root, vec![game]);
    let parent = h.root.path().join("d");

    let result = h.manager.move_game(GameId::new(), parent).await;

    assert_eq!(result, Err(MoveError::NotFound));
    assert!(h.manager.moving.is_none());
}

#[tokio::test]
async fn refuses_local_game() {
    let root = TempDir::new().unwrap();
    let mut game = make_game(root.path(), "g", &[]);
    game.origin = Some(Origin::Local);
    let (id, from) = (game.id, game.folder.clone());
    let mut h = harness(root, vec![game]);
    let parent = h.root.path().join("d");

    let result = h.manager.move_game(id, parent).await;

    assert_eq!(result, Err(MoveError::LocalGame));
    assert!(h.manager.moving.is_none());
    assert_eq!(h.game(id).folder, from);
}

#[tokio::test]
async fn refuses_relative_parent() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Paused)]);
    let id = game.id;
    let mut h = harness(root, vec![game]);

    let result = h
        .manager
        .move_game(id, PathBuf::from("relative/place"))
        .await;

    assert_eq!(result, Err(MoveError::NotAbsolute));
    assert!(h.manager.moving.is_none());
}

#[tokio::test]
async fn refuses_target_not_empty() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Queued)]);
    let (id, from, a) = (game.id, game.folder.clone(), file_id(&game, "a.rar"));
    let mut h = harness(root, vec![game]);
    let parent = h.root.path().join("d");
    std::fs::create_dir_all(parent.join("g")).unwrap();
    std::fs::write(parent.join("g").join("mine.txt"), b"mine").unwrap();

    let result = h.manager.move_game(id, parent.clone()).await;

    assert_eq!(result, Err(MoveError::TargetNotEmpty));
    assert!(h.manager.moving.is_none());
    assert_eq!(h.status(a), FileStatus::Queued, "nothing was paused");
    assert_eq!(std::fs::read(from.join("a.rar.part")).unwrap(), b"abc");
    assert_eq!(std::fs::read(parent.join("g/mine.txt")).unwrap(), b"mine");
}

#[tokio::test]
async fn refuses_the_same_folder_and_a_folder_inside_itself() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Paused)]);
    let (id, from) = (game.id, game.folder.clone());
    let mut h = harness(root, vec![game]);
    let parent_of_game = from.parent().unwrap().to_path_buf();

    let same = h.manager.move_game(id, parent_of_game).await;
    let inside = h.manager.move_game(id, from.clone()).await;

    assert_eq!(same, Err(MoveError::SameFolder));
    assert_eq!(inside, Err(MoveError::InsideItself));
    assert!(h.manager.moving.is_none());
}

#[tokio::test]
async fn refuses_target_inside_another_game() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Paused)]);
    let other = make_game(root.path(), "o", &[("b.rar", FileStatus::Paused)]);
    // Two games with nothing on disk yet: one at the target, one inside it.
    let at_target = game_at(
        root.path().join("x/g"),
        "s",
        &[("c.rar", FileStatus::Paused)],
    );
    let inside_target = game_at(
        root.path().join("y/g/inner"),
        "r",
        &[("d.rar", FileStatus::Paused)],
    );
    let (id, other_folder) = (game.id, other.folder.clone());
    let mut h = harness(root, vec![game, other, at_target, inside_target]);
    let (x, y) = (h.root.path().join("x"), h.root.path().join("y"));

    let inside = h.manager.move_game(id, other_folder).await;
    let equal = h.manager.move_game(id, x).await;
    let around = h.manager.move_game(id, y).await;

    assert_eq!(inside, Err(MoveError::FolderInUse));
    assert_eq!(equal, Err(MoveError::FolderInUse));
    assert_eq!(around, Err(MoveError::FolderInUse));
    assert!(h.manager.moving.is_none());
}

#[tokio::test]
async fn allows_target_around_nothing_but_itself() {
    let root = TempDir::new().unwrap();
    // Nothing on disk yet; the target `p/g` holds only the game's own folder.
    let from = root.path().join("p/g/x/g");
    let mut game = game_at(from, "g", &[("a.rar", FileStatus::Paused)]);
    for file in &mut game.files {
        file.bytes_done = 0;
    }
    let other = make_game(root.path(), "o", &[("b.rar", FileStatus::Paused)]);
    let id = game.id;
    let mut h = harness(root, vec![game, other]);
    let parent = h.root.path().join("p");

    let result = h.manager.move_game(id, parent.clone()).await;
    h.finish_move().await;

    assert_eq!(result, Ok(()));
    assert_eq!(h.game(id).folder, parent.join("g"));
}

#[tokio::test]
async fn refuses_while_extracting() {
    let root = TempDir::new().unwrap();
    let game = make_game(
        root.path(),
        "g",
        &[
            ("g.part1.rar", FileStatus::Done),
            ("g.part2.rar", FileStatus::Done),
        ],
    );
    let id = game.id;
    let mut h = harness(root, vec![game]);
    let fake = FakeExtractor::with_tools(Tools {
        seven_zip: Some(PathBuf::from("7z")),
        unrar: None,
    });
    fake.hold_until_cancelled();
    h.manager.extractor = Arc::new(fake);
    h.manager.extract(id, None);
    assert!(h.manager.extracting.contains_key(&id));
    let parent = h.root.path().join("d");

    let result = h.manager.move_game(id, parent).await;

    assert_eq!(result, Err(MoveError::Busy));
    assert!(h.manager.moving.is_none());
}

#[tokio::test]
async fn refuses_while_removing_or_deleting_files() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Paused)]);
    let (id, from) = (game.id, game.folder.clone());
    let mut h = harness(root, vec![game]);
    let parent = h.root.path().join("d");

    h.manager.pending_game_removal.insert(id);
    let removing = h.manager.move_game(id, parent.clone()).await;
    h.manager.pending_game_removal.clear();
    h.manager.deleting.insert(from.join("a.rar"), 1);
    let deleting = h.manager.move_game(id, parent).await;

    assert_eq!(removing, Err(MoveError::Busy));
    assert_eq!(deleting, Err(MoveError::Busy));
    assert!(h.manager.moving.is_none());
}

#[tokio::test]
async fn refuses_second_move() {
    let root = TempDir::new().unwrap();
    let first = make_game(root.path(), "a", &[("a1.rar", FileStatus::Paused)]);
    let second = make_game(root.path(), "b", &[("b1.rar", FileStatus::Paused)]);
    let (a, b) = (first.id, second.id);
    let mut h = harness(root, vec![first, second]);
    let (d, e) = (h.root.path().join("d"), h.root.path().join("e"));

    let started = h.manager.move_game(a, d.clone()).await;
    let other_game = h.manager.move_game(b, d).await;
    let same_game = h.manager.move_game(a, e).await;

    assert_eq!(started, Ok(()));
    assert_eq!(other_game, Err(MoveError::AnotherMove));
    assert_eq!(same_game, Err(MoveError::AnotherMove));
}

// ----- moving -----

#[tokio::test]
async fn moves_an_idle_game_and_saves_before_deleting() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Paused)]);
    let (id, from) = (game.id, game.folder.clone());
    std::fs::create_dir_all(from.join("extracted")).unwrap();
    std::fs::write(from.join("extracted/x.bin"), b"data").unwrap();
    std::fs::write(from.join("notes.txt"), b"mine").unwrap();
    let mut h = harness_with(root, vec![game], copying_mover());
    let parent = h.root.path().join("other drive");
    let to = parent.join("g");

    h.manager.move_game(id, parent).await.unwrap();
    h.manager.advance_move().await;
    let done = h.worker_result().await;
    // Until the new folder is saved, the note says "copying": a start after
    // a crash would remove the copy and keep the old folder.
    assert_eq!(read_note(&h.state_dir()).phase, NotePhase::Copying);
    h.manager.handle_move_report(done).await;
    // The new folder is saved; the old copy is deleted only after this point.
    let saved = load_state(&h.state_dir()).unwrap();
    assert_eq!(saved[0].folder, to, "the new folder is saved first");
    assert!(
        from.join("a.rar.part").exists(),
        "nothing is deleted before the save"
    );
    h.finish_move().await;

    assert!(!from.exists(), "the old copy is deleted");
    assert_eq!(std::fs::read(to.join("a.rar.part")).unwrap(), b"abc");
    assert_eq!(std::fs::read(to.join("extracted/x.bin")).unwrap(), b"data");
    assert_eq!(std::fs::read(to.join("notes.txt")).unwrap(), b"mine");
    assert_eq!(h.game(id).folder, to);
    let events = h.drain_events();
    let (old, new, from_real) = finished_move(&events, id);
    assert_eq!((old, new), (from, to.clone()));
    assert!(from_real.is_some());
    let last_view = events
        .iter()
        .rev()
        .find_map(|event| match event {
            QueueEvent::GameChanged(view) if view.id == id => Some(view),
            _ => None,
        })
        .unwrap();
    assert_eq!(last_view.folder, to);
    assert_eq!(last_view.moving, None);
    assert!(!h.state_dir().join(MOVE_NOTE).exists());
}

#[tokio::test]
async fn the_move_ends_at_the_save_and_the_old_copy_goes_after() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Queued)]);
    let (id, from, a) = (game.id, game.folder.clone(), file_id(&game, "a.rar"));
    let mut h = harness_with(root, vec![game], copying_mover());
    let parent = h.root.path().join("d");

    h.manager.move_game(id, parent.clone()).await.unwrap();
    h.manager.advance_move().await;
    let done = h.worker_result().await;
    h.manager.handle_move_report(done).await;

    // The save worked: the move is over, the files run again, and the
    // listeners know, while the old copy is still being deleted.
    assert!(h.manager.moving.is_none());
    assert_eq!(h.view(id).moving, None);
    assert_eq!(h.status(a), FileStatus::Queued);
    finished_move(&h.drain_events(), id);
    assert!(h.manager.deleting.contains_key(&from));
    assert_eq!(
        h.manager.move_game(id, parent.join("again")).await,
        Err(MoveError::AnotherMove),
        "no other move shares move.json with the delete"
    );

    h.finish_move().await;
    assert!(!from.exists());
    assert!(h.manager.deleting.is_empty());
    assert!(!h.state_dir().join(MOVE_NOTE).exists());
    assert_eq!(old_copy_warning(&h.drain_events(), id), None);
}

#[tokio::test]
async fn a_move_within_one_drive_renames_saves_and_resumes() {
    let root = TempDir::new().unwrap();
    let game = make_game(
        root.path(),
        "g",
        &[("a.rar", FileStatus::Queued), ("b.rar", FileStatus::Paused)],
    );
    let (id, from) = (game.id, game.folder.clone());
    let (a, b) = (file_id(&game, "a.rar"), file_id(&game, "b.rar"));
    let mut h = harness(root, vec![game]);
    let parent = h.root.path().join("d");
    let to = parent.join("g");

    h.manager.move_game(id, parent).await.unwrap();

    assert_eq!(h.status(a), FileStatus::Paused, "queued files wait");
    assert_eq!(
        h.view(id).moving,
        Some(MoveView {
            to: to.clone(),
            bytes_done: 0,
            bytes_total: 0
        })
    );
    h.finish_move().await;

    assert!(!from.exists());
    assert_eq!(std::fs::read(to.join("a.rar.part")).unwrap(), b"abc");
    assert_eq!(load_state(&h.state_dir()).unwrap()[0].folder, to);
    assert_eq!(
        h.status(a),
        FileStatus::Queued,
        "a queued file starts again"
    );
    assert_eq!(
        h.status(b),
        FileStatus::Paused,
        "a paused file stays paused"
    );
    assert_eq!(h.view(id).moving, None);
    assert!(finished_move(&h.drain_events(), id).2.is_some());
    assert!(!h.state_dir().join(MOVE_NOTE).exists());
}

#[tokio::test]
async fn game_with_no_folder_on_disk_just_changes_folder() {
    let root = TempDir::new().unwrap();
    let from = root.path().join("games/g");
    let mut game = game_at(from.clone(), "g", &[("a.rar", FileStatus::Paused)]);
    // Nothing was downloaded yet, so there is nothing to lose.
    for file in &mut game.files {
        file.bytes_done = 0;
    }
    let id = game.id;
    let mut h = harness(root, vec![game]);
    let parent = h.root.path().join("elsewhere");

    h.manager.move_game(id, parent.clone()).await.unwrap();
    h.finish_move().await;

    assert_eq!(h.game(id).folder, parent.join("g"));
    assert!(!parent.exists(), "nothing is created on disk");
    assert!(!from.exists());
    assert_eq!(
        load_state(&h.state_dir()).unwrap()[0].folder,
        parent.join("g")
    );
    let (_, _, from_real) = finished_move(&h.drain_events(), id);
    assert_eq!(from_real, None);
}

#[tokio::test]
async fn a_missing_folder_with_downloaded_data_is_refused() {
    let root = TempDir::new().unwrap();
    // `game_at` gives every file 3 bytes: the folder was filled once, and
    // may only be on an unplugged drive.
    let from = root.path().join("games/g");
    let game = game_at(from, "g", &[("a.rar", FileStatus::Paused)]);
    let id = game.id;
    let mut h = harness(root, vec![game]);
    let parent = h.root.path().join("elsewhere");

    let refused = h.manager.move_game(id, parent).await;

    assert_eq!(refused, Err(MoveError::FolderMissing));
    assert_eq!(h.view(id).moving, None);
    assert!(h.manager.moving.is_none());

    let mut done = game_at(
        h.root.path().join("games/d"),
        "d",
        &[("a.rar", FileStatus::Done)],
    );
    for file in &mut done.files {
        file.bytes_done = 0;
    }
    let done_id = done.id;
    h.manager.games.push(done);
    let refused = h
        .manager
        .move_game(done_id, h.root.path().join("elsewhere"))
        .await;
    assert_eq!(refused, Err(MoveError::FolderMissing), "a Done file counts");
}

#[tokio::test]
async fn the_note_is_gone_as_soon_as_a_rename_has_moved_the_folder() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Paused)]);
    let id = game.id;
    let mut h = harness(root, vec![game]);
    let parent = h.root.path().join("d");

    h.manager.move_game(id, parent.clone()).await.unwrap();
    h.manager.advance_move().await;
    let done = h.worker_result().await;

    // All the data is in the new folder now. A "copying" note would make a
    // start after a crash delete that folder as a half-made copy.
    assert!(matches!(done, MoveReport::Done(Ok(MoveMethod::Renamed))));
    assert!(parent.join("g").join("a.rar.part").exists());
    assert!(!h.state_dir().join(MOVE_NOTE).exists());
    h.manager.handle_move_report(done).await;
    finished_move(&h.drain_events(), id);
}

#[tokio::test]
async fn a_burst_of_progress_reaches_the_manager_only_a_few_times() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Paused)]);
    let id = game.id;
    let mut h = harness_with(root, vec![game], bursting_mover());
    let parent = h.root.path().join("d");

    h.manager.move_game(id, parent).await.unwrap();
    h.finish_move().await;

    // Each progress report that reaches the manager becomes one event. The
    // burst takes far less than 250 ms, so only its first report passes.
    let events = h.drain_events();
    finished_move(&events, id);
    let reports: usize = events
        .iter()
        .filter(|event| matches!(event, QueueEvent::MoveProgress { .. }))
        .count();
    assert!(
        (1..=3).contains(&reports),
        "{reports} of 100 reports passed"
    );
}

// ----- the game stays alone while it moves -----

#[tokio::test]
async fn scheduler_skips_a_moving_game() {
    let root = TempDir::new().unwrap();
    let moving = make_game(
        root.path(),
        "m",
        &[
            ("m1.rar", FileStatus::Queued),
            ("m2.rar", FileStatus::Queued),
        ],
    );
    let other = make_game(root.path(), "o", &[("o1.rar", FileStatus::Queued)]);
    let (id, o1) = (moving.id, file_id(&other, "o1.rar"));
    let mut h = harness(root, vec![moving, other]);
    h.manager.max_concurrent = 1;
    let parent = h.root.path().join("d");
    h.manager.move_game(id, parent).await.unwrap();
    // Something (the window sweep, say) queues the moving game's files again.
    for file in &mut h.manager.games[0].files {
        file.status = FileStatus::Queued;
    }

    h.manager.schedule();

    let started: Vec<FileId> = h.manager.running.keys().copied().collect();
    assert_eq!(started, vec![o1], "the one slot goes to the other game");
}

#[tokio::test]
async fn commands_on_a_moving_game_are_refused() {
    let root = TempDir::new().unwrap();
    let moving = make_game(
        root.path(),
        "m",
        &[
            ("m.part1.rar", FileStatus::Paused),
            ("m.part2.rar", FileStatus::Failed(FailReason::Network)),
            ("m.part3.rar", FileStatus::Done),
        ],
    );
    let other = make_game(root.path(), "o", &[("o1.rar", FileStatus::Paused)]);
    let (id, other_id, from) = (moving.id, other.id, moving.folder.clone());
    let (m1, m3) = (
        file_id(&moving, "m.part1.rar"),
        file_id(&moving, "m.part3.rar"),
    );
    let o1 = file_id(&other, "o1.rar");
    let mut h = harness(root, vec![moving, other]);
    let parent = h.root.path().join("d");
    h.manager.move_game(id, parent).await.unwrap();
    let before: Vec<File> = h.game(id).files.clone();

    for command in [
        Command::Start(Target::Game(id)),
        Command::Retry(Target::Game(id)),
        Command::Redownload(Target::Game(id)),
        Command::Remove {
            target: Target::Game(id),
            delete_files: true,
        },
        Command::Remove {
            target: Target::File(m1),
            delete_files: true,
        },
        Command::Remove {
            target: Target::All,
            delete_files: true,
        },
        Command::SetGameScheduled {
            game: id,
            scheduled: true,
        },
        Command::Bulk {
            action: BulkAction::Retry,
            selection: Selection::Games(vec![id]),
        },
        Command::Bulk {
            action: BulkAction::Remove { delete_files: true },
            selection: Selection::Files(vec![m3]),
        },
    ] {
        h.manager.handle_command(command).await;
    }
    let (reply, answer) = oneshot::channel();
    h.manager
        .handle_command(Command::AddLinks {
            game: id,
            links: vec![link("m", "m.part4.rar")],
            reply,
        })
        .await;
    let added = answer.await.unwrap();
    let (reply, answer) = oneshot::channel();
    h.manager
        .handle_command(Command::ReplaceLink {
            file: m1,
            link: link("m", "m.part9.rar"),
            reply,
        })
        .await;
    let replaced = answer.await.unwrap();

    assert_eq!(added, Err(AddLinksError::Moving));
    assert_eq!(replaced, Err(LinkEditError::Moving));
    assert_eq!(h.game(id).files, before, "no file of the game changed");
    assert!(!h.game(id).scheduled);
    assert!(!h.manager.pending_game_removal.contains(&id));
    assert!(
        h.manager
            .deleting
            .keys()
            .all(|path| !path.starts_with(&from)),
        "nothing of the game is deleted"
    );
    assert!(h.manager.running.is_empty());
    assert!(
        h.manager.games.iter().all(|game| game.id != other_id),
        "removing everything still removes the other game"
    );
    assert!(from.join("m.part1.rar.part").exists());

    // Unpacking is refused too, even with every file done.
    for file in &mut h.manager.games[0].files {
        file.status = FileStatus::Done;
    }
    h.manager
        .handle_command(Command::Extract {
            game: id,
            password: None,
        })
        .await;
    assert!(h.manager.extracting.is_empty());
    assert!(h.manager.find_file(o1).is_none());
}

#[tokio::test]
async fn a_bulk_start_skips_the_moving_game_and_starts_the_others() {
    let root = TempDir::new().unwrap();
    let moving = make_game(root.path(), "m", &[("m1.rar", FileStatus::Paused)]);
    let other = make_game(root.path(), "o", &[("o1.rar", FileStatus::Paused)]);
    let (id, other_id) = (moving.id, other.id);
    let (m1, o1) = (file_id(&moving, "m1.rar"), file_id(&other, "o1.rar"));
    let mut h = harness(root, vec![moving, other]);
    let parent = h.root.path().join("d");
    h.manager.move_game(id, parent).await.unwrap();

    h.manager
        .handle_command(Command::Bulk {
            action: BulkAction::Start,
            selection: Selection::Games(vec![id, other_id]),
        })
        .await;

    assert_eq!(h.status(m1), FileStatus::Paused);
    assert_eq!(h.status(o1), FileStatus::Queued);
}

#[tokio::test]
async fn a_pause_during_the_move_keeps_files_paused() {
    let root = TempDir::new().unwrap();
    let game = make_game(
        root.path(),
        "g",
        &[("a.rar", FileStatus::Queued), ("b.rar", FileStatus::Queued)],
    );
    let id = game.id;
    let (a, b) = (file_id(&game, "a.rar"), file_id(&game, "b.rar"));
    let mut h = harness(root, vec![game]);
    let parent = h.root.path().join("d");
    h.manager.move_game(id, parent).await.unwrap();

    h.manager
        .handle_command(Command::Pause(Target::File(a)))
        .await;
    h.finish_move().await;

    assert_eq!(h.status(a), FileStatus::Paused, "the user's pause wins");
    assert_eq!(h.status(b), FileStatus::Queued);
}

#[tokio::test]
async fn a_file_the_user_is_pausing_stays_paused_after_the_move() {
    let root = TempDir::new().unwrap();
    let game = make_game(
        root.path(),
        "g",
        &[("a.rar", FileStatus::Paused), ("b.rar", FileStatus::Queued)],
    );
    let id = game.id;
    let (a, b) = (file_id(&game, "a.rar"), file_id(&game, "b.rar"));
    let mut h = harness(root, vec![game]);
    h.make_running(a, FileStatus::Downloading);
    // The user paused `a` just before the move; its task has not stopped yet.
    h.manager
        .handle_command(Command::Pause(Target::File(a)))
        .await;
    let parent = h.root.path().join("d");

    h.manager.move_game(id, parent).await.unwrap();
    h.manager.handle_finished(TaskFinished {
        file: a,
        result: Ok(DownloadOutcome::Cancelled { bytes_done: 3 }),
    });
    h.finish_move().await;

    finished_move(&h.drain_events(), id);
    assert_eq!(h.status(a), FileStatus::Paused, "the user's pause wins");
    assert_eq!(h.status(b), FileStatus::Queued);
}

#[tokio::test]
async fn a_new_game_cannot_use_the_folder_a_move_goes_to() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Paused)]);
    let id = game.id;
    let mut h = harness(root, vec![game]);
    let parent = h.root.path().join("d");
    h.manager.move_game(id, parent.clone()).await.unwrap();

    let same = h
        .manager
        .add_local_game("Same".to_string(), parent.join("g"));
    let inside = h.manager.add_game(
        "Inside".to_string(),
        parent.join("g").join("sub"),
        vec![link("n", "n.rar")],
        Origin::Pasted,
        Vec::new(),
    );

    assert_eq!(same, Err(AddError::FolderInUse));
    assert_eq!(inside, Err(AddError::FolderInUse));
}

#[tokio::test]
async fn a_new_game_cannot_use_the_old_folder_while_its_copy_is_deleted() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Paused)]);
    let (id, from) = (game.id, game.folder.clone());
    let mut h = harness_with(root, vec![game], copying_mover());
    let parent = h.root.path().join("d");
    h.manager.move_game(id, parent.clone()).await.unwrap();
    h.manager.advance_move().await;
    let done = h.worker_result().await;
    h.manager.handle_move_report(done).await;
    // The game is saved in its new folder and its old copy is being deleted.
    assert_eq!(h.game(id).folder, parent.join("g"));

    let result = h.manager.add_local_game("Other".to_string(), from);

    assert_eq!(result, Err(AddError::FolderInUse));
    h.finish_move().await;
}

// ----- failures, cancel and shutdown -----

#[tokio::test]
async fn save_failure_undoes_the_move() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Queued)]);
    let (id, from, a) = (game.id, game.folder.clone(), file_id(&game, "a.rar"));
    let mut h = harness_with(root, vec![game], copying_mover());
    let parent = h.root.path().join("d");
    break_saves(&h.state_dir());

    h.manager.move_game(id, parent.clone()).await.unwrap();
    h.finish_move().await;

    let reason = failure_reason(&h.drain_events(), id);
    assert!(reason.contains("could not be saved"), "{reason}");
    assert_eq!(h.game(id).folder, from);
    assert_eq!(std::fs::read(from.join("a.rar.part")).unwrap(), b"abc");
    assert!(!parent.join("g").exists(), "the copy is removed");
    assert_eq!(h.status(a), FileStatus::Queued);
    assert!(!h.state_dir().join(MOVE_NOTE).exists());
}

#[tokio::test]
async fn save_failure_after_a_rename_moves_the_folder_back() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Paused)]);
    let (id, from) = (game.id, game.folder.clone());
    let mut h = harness(root, vec![game]);
    let parent = h.root.path().join("d");
    // An empty folder at the target is used as it is, and is there again after.
    std::fs::create_dir_all(parent.join("g")).unwrap();
    break_saves(&h.state_dir());

    h.manager.move_game(id, parent.clone()).await.unwrap();
    h.finish_move().await;

    let events = h.drain_events();
    let reason = failure_reason(&events, id);
    assert!(
        events.iter().any(|event| matches!(
            event,
            QueueEvent::MoveFailed {
                left_at_target: false,
                ..
            }
        )),
        "{events:?}"
    );
    assert!(reason.contains("could not be saved"), "{reason}");
    assert_eq!(h.game(id).folder, from);
    assert_eq!(std::fs::read(from.join("a.rar.part")).unwrap(), b"abc");
    let left: Vec<_> = std::fs::read_dir(parent.join("g")).unwrap().collect();
    assert!(left.is_empty(), "the empty target folder is back, empty");
    assert!(!h.state_dir().join(MOVE_NOTE).exists());
}

#[tokio::test]
async fn a_failed_move_back_keeps_the_new_folder_and_deletes_nothing() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Paused)]);
    let (id, from) = (game.id, game.folder.clone());
    let mut h = harness_with(root, vec![game], blocked_after_rename_mover());
    let parent = h.root.path().join("d");
    let to = parent.join("g");
    break_saves(&h.state_dir());

    h.manager.move_game(id, parent).await.unwrap();
    h.finish_move().await;

    let events = h.drain_events();
    let reason = failure_reason(&events, id);
    assert!(reason.contains("could not be moved back"), "{reason}");
    assert!(
        events.iter().any(|event| matches!(event,
            QueueEvent::MoveFailed { from: f, to: t, left_at_target: true, .. }
                if *f == from && *t == to)),
        "{events:?}"
    );
    assert_eq!(h.game(id).folder, to, "the game follows its data");
    assert_eq!(std::fs::read(to.join("a.rar.part")).unwrap(), b"abc");
    assert_eq!(std::fs::read(from.join("intruder.txt")).unwrap(), b"new");
    assert!(
        !h.state_dir().join(MOVE_NOTE).exists(),
        "no note is left that could delete the new folder at the next start"
    );
}

#[tokio::test]
async fn an_old_copy_that_cannot_be_deleted_is_a_warning() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Queued)]);
    let (id, from, a) = (game.id, game.folder.clone(), file_id(&game, "a.rar"));
    let mut h = harness_with(root, vec![game], undeletable_old_copy_mover());
    let parent = h.root.path().join("d");
    let to = parent.join("g");

    h.manager.move_game(id, parent).await.unwrap();
    h.finish_move().await;

    let events = h.drain_events();
    let (_, moved_to, _) = finished_move(&events, id);
    assert_eq!(moved_to, to, "the game has moved anyway");
    let warning: String = old_copy_warning(&events, id).expect("the leftover is reported");
    assert!(warning.contains("could not be deleted"), "{warning}");
    assert_eq!(h.game(id).folder, to);
    assert_eq!(load_state(&h.state_dir()).unwrap()[0].folder, to);
    assert!(from.exists(), "the leftover stays for the user");
    assert!(!h.state_dir().join(MOVE_NOTE).exists());
    assert!(h.manager.deleting.is_empty());
    assert_eq!(h.status(a), FileStatus::Queued);
}

#[tokio::test]
async fn a_worker_that_panics_leaves_the_note_and_deletes_nothing() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Queued)]);
    let (id, from, a) = (game.id, game.folder.clone(), file_id(&game, "a.rar"));
    let mut h = harness_with(root, vec![game], panicking_mover());
    let parent = h.root.path().join("d");
    let to = parent.join("g");

    h.manager.move_game(id, parent).await.unwrap();
    h.finish_move().await;

    let reason = failure_reason(&h.drain_events(), id);
    assert!(reason.contains("unexpectedly"), "{reason}");
    assert_eq!(h.game(id).folder, from);
    assert_eq!(std::fs::read(from.join("a.rar.part")).unwrap(), b"abc");
    // What the worker left is unknown: nothing is deleted now, and the note
    // stays so that the next start can remove the half-made copy.
    assert_eq!(std::fs::read(to.join("a.rar.part")).unwrap(), b"ab");
    assert_eq!(read_note(&h.state_dir()).phase, NotePhase::Copying);
    assert_eq!(h.status(a), FileStatus::Queued);
}

#[tokio::test]
async fn cancel_restores_and_resumes() {
    let root = TempDir::new().unwrap();
    let game = make_game(
        root.path(),
        "g",
        &[("a.rar", FileStatus::Queued), ("b.rar", FileStatus::Paused)],
    );
    let (id, from) = (game.id, game.folder.clone());
    let (a, b) = (file_id(&game, "a.rar"), file_id(&game, "b.rar"));
    let cleaned = Arc::new(AtomicBool::new(false));
    let mut h = harness_with(
        root,
        vec![game],
        holding_mover(Duration::ZERO, Arc::clone(&cleaned)),
    );
    let parent = h.root.path().join("d");
    let to = parent.join("g");
    h.manager.move_game(id, parent).await.unwrap();
    h.manager.advance_move().await;
    let report = h.next_report().await;
    assert!(matches!(report, MoveReport::Progress(_)), "mid-copy");
    h.manager.handle_move_report(report).await;
    assert_eq!(
        h.view(id).moving,
        Some(MoveView {
            to,
            bytes_done: 1,
            bytes_total: 4
        })
    );
    assert!(h.drain_events().iter().any(|event| matches!(
        event,
        QueueEvent::MoveProgress { game, bytes_done: 1, bytes_total: 4 } if *game == id
    )));

    h.manager.handle_command(Command::CancelMove(id)).await;
    h.finish_move().await;

    let reason = failure_reason(&h.drain_events(), id);
    assert!(reason.contains("cancelled"), "{reason}");
    assert!(cleaned.load(Ordering::SeqCst));
    assert_eq!(h.game(id).folder, from);
    assert_eq!(std::fs::read(from.join("a.rar.part")).unwrap(), b"abc");
    assert_eq!(h.status(a), FileStatus::Queued);
    assert_eq!(h.status(b), FileStatus::Paused);
    assert_eq!(h.view(id).moving, None);
    assert!(!h.state_dir().join(MOVE_NOTE).exists());
}

#[tokio::test]
async fn cancel_before_the_worker_starts_resumes_the_files() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Paused)]);
    let (id, from, a) = (game.id, game.folder.clone(), file_id(&game, "a.rar"));
    let mut h = harness(root, vec![game]);
    h.make_running(a, FileStatus::Downloading);
    let parent = h.root.path().join("d");
    h.manager.move_game(id, parent.clone()).await.unwrap();
    assert_eq!(h.manager.running[&a].stop, Some(StopIntent::Move));

    h.manager.handle_command(Command::CancelMove(id)).await;
    h.manager.advance_move().await;
    assert!(
        h.manager.moving.is_some(),
        "the move waits for the download to stop"
    );
    h.manager.handle_finished(TaskFinished {
        file: a,
        result: Ok(DownloadOutcome::Cancelled { bytes_done: 3 }),
    });
    assert_eq!(h.status(a), FileStatus::Paused, "a move stops like a pause");
    h.manager.advance_move().await;

    assert!(h.manager.moving.is_none());
    let reason = failure_reason(&h.drain_events(), id);
    assert!(reason.contains("cancelled"), "{reason}");
    assert_eq!(h.status(a), FileStatus::Queued);
    assert!(!parent.join("g").exists(), "the worker never ran");
    assert!(from.join("a.rar.part").exists());
}

#[tokio::test]
async fn a_cancel_before_the_worker_runs_moves_nothing() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Queued)]);
    let (id, from, a) = (game.id, game.folder.clone(), file_id(&game, "a.rar"));
    let mut h = harness(root, vec![game]);
    let parent = h.root.path().join("d");
    h.manager.move_game(id, parent.clone()).await.unwrap();
    // This spawns the worker, which has not run yet: the test has not
    // yielded since.
    h.manager.advance_move().await;

    h.manager.handle_command(Command::CancelMove(id)).await;
    h.finish_move().await;

    let reason = failure_reason(&h.drain_events(), id);
    assert!(reason.contains("cancelled"), "{reason}");
    assert_eq!(h.game(id).folder, from);
    assert_eq!(std::fs::read(from.join("a.rar.part")).unwrap(), b"abc");
    assert!(!parent.join("g").exists(), "nothing moved");
    assert!(!h.state_dir().join(MOVE_NOTE).exists());
    assert_eq!(h.status(a), FileStatus::Queued);
}

#[tokio::test]
async fn done_files_are_not_resumed() {
    let root = TempDir::new().unwrap();
    let game = make_game(
        root.path(),
        "g",
        &[("a.rar", FileStatus::Paused), ("b.rar", FileStatus::Queued)],
    );
    let id = game.id;
    let (a, b) = (file_id(&game, "a.rar"), file_id(&game, "b.rar"));
    let mut h = harness(root, vec![game]);
    h.make_running(a, FileStatus::Verifying);
    let parent = h.root.path().join("d");
    h.manager.move_game(id, parent).await.unwrap();

    // The verifying file completes instead of pausing.
    h.manager.handle_finished(TaskFinished {
        file: a,
        result: Ok(DownloadOutcome::Done {
            path: PathBuf::from("/unused"),
            total: 10,
        }),
    });
    h.finish_move().await;

    finished_move(&h.drain_events(), id);
    assert_eq!(h.status(a), FileStatus::Done);
    assert_eq!(h.status(b), FileStatus::Queued);
}

#[tokio::test]
async fn a_game_whose_last_file_finished_during_the_move_unpacks_after_it() {
    let root = TempDir::new().unwrap();
    let game = make_game(
        root.path(),
        "g",
        &[
            ("g.part1.rar", FileStatus::Done),
            ("g.part2.rar", FileStatus::Paused),
        ],
    );
    let (id, last) = (game.id, file_id(&game, "g.part2.rar"));
    let mut h = harness(root, vec![game]);
    h.manager.auto_extract = true;
    h.make_running(last, FileStatus::Verifying);
    let parent = h.root.path().join("d");
    h.manager.move_game(id, parent).await.unwrap();

    // The last file completes instead of pausing.
    h.manager.handle_finished(TaskFinished {
        file: last,
        result: Ok(DownloadOutcome::Done {
            path: PathBuf::from("/unused"),
            total: 10,
        }),
    });
    assert!(
        h.manager.extracting.is_empty(),
        "nothing unpacks while the folder moves"
    );
    h.finish_move().await;

    finished_move(&h.drain_events(), id);
    assert!(h.manager.extracting.contains_key(&id));
    assert_eq!(h.game(id).extraction, Extraction::Extracting { percent: 0 });
}

#[tokio::test]
async fn a_finished_game_left_unpacked_stays_so_after_a_move() {
    // Its unpacking was cancelled, or auto-extract was off when it finished.
    let root = TempDir::new().unwrap();
    let game = make_game(
        root.path(),
        "g",
        &[
            ("g.part1.rar", FileStatus::Done),
            ("g.part2.rar", FileStatus::Done),
        ],
    );
    let id = game.id;
    let mut h = harness(root, vec![game]);
    h.manager.auto_extract = true;
    let parent = h.root.path().join("d");

    h.manager.move_game(id, parent).await.unwrap();
    h.finish_move().await;

    finished_move(&h.drain_events(), id);
    assert!(h.manager.extracting.is_empty());
    assert_eq!(h.game(id).extraction, Extraction::NotStarted);
}

#[tokio::test]
async fn shutdown_merges_moving_resume_into_interrupted() {
    let root = TempDir::new().unwrap();
    let game = make_game(
        root.path(),
        "g",
        &[("a.rar", FileStatus::Queued), ("b.rar", FileStatus::Paused)],
    );
    let (id, from, a) = (game.id, game.folder.clone(), file_id(&game, "a.rar"));
    let cleaned = Arc::new(AtomicBool::new(false));
    let h = harness_with(
        root,
        vec![game],
        holding_mover(Duration::from_millis(200), Arc::clone(&cleaned)),
    );
    let state_dir = h.state_dir();
    let mut live = h.spawn();
    let parent = live.root.path().join("d");
    live.queue.move_game(id, parent).await.unwrap();
    wait_for_event(&mut live.events, "the copy to start", |event| {
        matches!(event, QueueEvent::MoveProgress { .. })
    })
    .await;

    let interrupted = timeout(WAIT, live.queue.shutdown())
        .await
        .expect("shutdown must not hang")
        .unwrap();

    assert!(
        cleaned.load(Ordering::SeqCst),
        "the loop waited for the worker to clean up"
    );
    assert_eq!(interrupted, vec![a]);
    let saved = load_state(&state_dir).unwrap();
    assert_eq!(saved[0].folder, from);
    assert_eq!(saved[0].files[0].status, FileStatus::Paused);
    assert!(!state_dir.join(MOVE_NOTE).exists());
}

// ----- recovery from move.json at start -----

/// Writes a note for `game` moving `from` to `to` in `state_dir`.
fn put_note(
    state_dir: &Path,
    game: &Game,
    from: &Path,
    to: &Path,
    to_created: bool,
    phase: NotePhase,
) {
    let note = MoveNote {
        game: game.id,
        from: from.to_path_buf(),
        to: to.to_path_buf(),
        to_created,
        phase,
        created_at: 0,
    };
    relocate::write_note(state_dir, &note).unwrap();
}

#[test]
fn note_copying_with_old_folder_removes_the_copy() {
    let root = tempfile::tempdir().unwrap();
    let game = make_game(root.path(), "a", &[("a.rar", FileStatus::Paused)]);
    let to = root.path().join("elsewhere").join("a");
    std::fs::create_dir_all(&to).unwrap();
    std::fs::write(to.join("a.rar.part"), b"ab").unwrap();
    put_note(
        root.path(),
        &game,
        &game.folder,
        &to,
        true,
        NotePhase::Copying,
    );

    recover_interrupted_move(root.path(), std::slice::from_ref(&game));

    assert!(!to.exists());
    assert!(game.folder.join("a.rar.part").exists());
    assert!(!root.path().join(MOVE_NOTE).exists());
}

#[test]
fn note_copying_with_preexisting_empty_target_empties_it() {
    let root = tempfile::tempdir().unwrap();
    let game = make_game(root.path(), "a", &[("a.rar", FileStatus::Paused)]);
    let to = root.path().join("elsewhere").join("a");
    std::fs::create_dir_all(to.join("sub")).unwrap();
    std::fs::write(to.join("a.rar.part"), b"ab").unwrap();
    put_note(
        root.path(),
        &game,
        &game.folder,
        &to,
        false,
        NotePhase::Copying,
    );

    recover_interrupted_move(root.path(), std::slice::from_ref(&game));

    assert!(to.is_dir());
    assert_eq!(std::fs::read_dir(&to).unwrap().count(), 0);
    assert!(game.folder.join("a.rar.part").exists());
    assert!(!root.path().join(MOVE_NOTE).exists());
}

#[test]
fn note_copying_with_missing_old_folder_keeps_the_copy() {
    let root = tempfile::tempdir().unwrap();
    let game = game_at(
        root.path().join("games").join("a"),
        "a",
        &[("a.rar", FileStatus::Paused)],
    );
    let to = root.path().join("elsewhere").join("a");
    std::fs::create_dir_all(&to).unwrap();
    std::fs::write(to.join("a.rar.part"), b"abc").unwrap();
    put_note(
        root.path(),
        &game,
        &game.folder,
        &to,
        true,
        NotePhase::Copying,
    );

    recover_interrupted_move(root.path(), std::slice::from_ref(&game));

    assert!(
        to.join("a.rar.part").exists(),
        "the copy may be the only one"
    );
    assert!(!root.path().join(MOVE_NOTE).exists());
}

#[tokio::test]
async fn note_with_saved_folder_removes_the_old_copy_in_the_background() {
    let root = TempDir::new().unwrap();
    let old = make_game(root.path(), "a", &[("a.rar", FileStatus::Paused)]);
    let to = root.path().join("elsewhere").join("a");
    copy_tree(&old.folder, &to);
    let game = game_at(to.clone(), "a", &[("a.rar", FileStatus::Paused)]);
    put_note(root.path(), &game, &old.folder, &to, true, NotePhase::Saved);

    let found = recover_interrupted_move(root.path(), std::slice::from_ref(&game));

    assert_eq!(found.old_folder, Some(old.folder.canonicalize().unwrap()));
    assert_eq!(
        found.moved,
        Some(RecoveredMove {
            game: game.id,
            from: old.folder.clone(),
            from_real: Some(old.folder.canonicalize().unwrap()),
            to: to.clone(),
        })
    );
    assert!(old.folder.exists(), "the decision deletes nothing itself");
    assert!(!root.path().join(MOVE_NOTE).exists());
    let mut h = harness(root, vec![game]);
    h.manager
        .remove_old_folder_in_background(found.old_folder.unwrap(), relocate::remove_old);
    let done = timeout(WAIT, h.deleted.recv()).await.unwrap().unwrap();
    h.manager.delete_finished(&done);
    assert!(!old.folder.exists());
    assert!(to.join("a.rar.part").exists());
    assert!(h.manager.deleting.is_empty());
}

#[test]
fn note_copying_with_game_stored_at_the_target_removes_the_old_copy() {
    let root = tempfile::tempdir().unwrap();
    let old = make_game(root.path(), "a", &[("a.rar", FileStatus::Paused)]);
    let to = root.path().join("elsewhere").join("a");
    copy_tree(&old.folder, &to);
    let game = game_at(to.clone(), "a", &[("a.rar", FileStatus::Paused)]);
    put_note(
        root.path(),
        &game,
        &old.folder,
        &to,
        true,
        NotePhase::Copying,
    );

    let found = recover_interrupted_move(root.path(), std::slice::from_ref(&game));

    assert_eq!(found.old_folder, Some(old.folder.canonicalize().unwrap()));
    assert!(to.join("a.rar.part").exists());
    assert!(!root.path().join(MOVE_NOTE).exists());
}

#[test]
fn note_saved_with_game_stored_at_the_old_folder_touches_nothing() {
    let root = tempfile::tempdir().unwrap();
    let game = make_game(root.path(), "a", &[("a.rar", FileStatus::Paused)]);
    let to = root.path().join("elsewhere").join("a");
    copy_tree(&game.folder, &to);
    put_note(
        root.path(),
        &game,
        &game.folder,
        &to,
        true,
        NotePhase::Saved,
    );

    let found = recover_interrupted_move(root.path(), std::slice::from_ref(&game));

    assert_eq!(found, Recovery::default());
    assert!(game.folder.join("a.rar.part").exists());
    assert!(to.join("a.rar.part").exists());
    assert!(!root.path().join(MOVE_NOTE).exists());
}

#[test]
fn note_saved_with_old_folder_already_gone_deletes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let to = root.path().join("elsewhere").join("a");
    std::fs::create_dir_all(&to).unwrap();
    let game = game_at(to.clone(), "a", &[("a.rar", FileStatus::Paused)]);
    let from = root.path().join("games").join("a");
    put_note(root.path(), &game, &from, &to, true, NotePhase::Saved);

    let found = recover_interrupted_move(root.path(), std::slice::from_ref(&game));

    assert_eq!(found.old_folder, None);
    assert_eq!(
        found.moved,
        Some(RecoveredMove {
            game: game.id,
            from: from.clone(),
            from_real: None,
            to: to.clone(),
        }),
        "the library is told even when the old folder is already gone"
    );
    assert!(to.exists());
    assert!(!root.path().join(MOVE_NOTE).exists());
}

#[test]
fn note_saved_never_deletes_a_folder_around_the_stored_one() {
    let root = tempfile::tempdir().unwrap();
    let from = root.path().join("elsewhere");
    let to = from.join("a");
    std::fs::create_dir_all(&to).unwrap();
    let game = game_at(to.clone(), "a", &[("a.rar", FileStatus::Paused)]);
    put_note(root.path(), &game, &from, &to, true, NotePhase::Saved);

    let found = recover_interrupted_move(root.path(), std::slice::from_ref(&game));

    assert_eq!(found.old_folder, None);
    assert!(to.exists());
    assert!(!root.path().join(MOVE_NOTE).exists());
}

#[cfg(unix)]
#[test]
fn note_saved_with_old_folder_symlinked_to_the_stored_folder_keeps_it() {
    let root = tempfile::tempdir().unwrap();
    let to = root.path().join("elsewhere").join("a");
    std::fs::create_dir_all(&to).unwrap();
    std::fs::write(to.join("a.rar.part"), b"abc").unwrap();
    let from = root.path().join("games").join("a");
    std::fs::create_dir_all(from.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&to, &from).unwrap();
    let game = game_at(to.clone(), "a", &[("a.rar", FileStatus::Paused)]);
    put_note(root.path(), &game, &from, &to, true, NotePhase::Saved);

    let found = recover_interrupted_move(root.path(), std::slice::from_ref(&game));

    assert_eq!(found.old_folder, None);
    assert!(to.join("a.rar.part").exists());
}

#[cfg(unix)]
#[test]
fn note_copying_with_target_under_a_symlink_into_the_stored_folder_keeps_it() {
    let root = tempfile::tempdir().unwrap();
    let game = make_game(root.path(), "a", &[("a.rar", FileStatus::Paused)]);
    std::fs::create_dir_all(game.folder.join("inner")).unwrap();
    let elsewhere = root.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&game.folder, elsewhere.join("link")).unwrap();
    let to = elsewhere.join("link").join("inner");
    put_note(
        root.path(),
        &game,
        &game.folder,
        &to,
        true,
        NotePhase::Copying,
    );

    recover_interrupted_move(root.path(), std::slice::from_ref(&game));

    assert!(game.folder.join("inner").exists());
    assert!(game.folder.join("a.rar.part").exists());
}

#[test]
fn note_never_deletes_a_folder_around_another_game() {
    let root = tempfile::tempdir().unwrap();
    let other = make_game(root.path(), "b", &[("b.rar", FileStatus::Paused)]);
    let own = root.path().join("x").join("a");
    std::fs::create_dir_all(&own).unwrap();
    let game = game_at(own, "a", &[("a.rar", FileStatus::Paused)]);
    let to = root.path().join("games");
    put_note(
        root.path(),
        &game,
        &game.folder,
        &to,
        true,
        NotePhase::Copying,
    );

    recover_interrupted_move(root.path(), &[game.clone(), other.clone()]);

    assert!(other.folder.join("b.rar.part").exists());
    assert!(!root.path().join(MOVE_NOTE).exists());
}

#[tokio::test]
async fn the_old_folder_delete_runs_in_the_background_and_shutdown_waits_for_it() {
    let root = TempDir::new().unwrap();
    let game = make_game(root.path(), "g", &[("a.rar", FileStatus::Paused)]);
    let old = root.path().join("old").join("g");
    let mut h = harness(root, vec![game]);
    let (release, held) = std::sync::mpsc::channel::<()>();
    let removed = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&removed);
    h.manager
        .remove_old_folder_in_background(old.clone(), move |_| {
            held.recv().unwrap();
            flag.store(true, Ordering::SeqCst);
            Ok(())
        });

    assert!(h.manager.deleting.contains_key(&old));
    assert!(matches!(
        h.manager.check_folder_free(&old),
        Err(AddError::FolderInUse)
    ));
    let live = h.spawn();
    timeout(WAIT, live.queue.snapshot())
        .await
        .expect("the queue answers while the delete runs")
        .unwrap();
    assert!(!removed.load(Ordering::SeqCst));
    release.send(()).unwrap();
    timeout(WAIT, live.queue.shutdown())
        .await
        .expect("shutdown must not hang")
        .unwrap();
    assert!(removed.load(Ordering::SeqCst));
}

#[test]
fn note_for_unknown_game_touches_nothing() {
    let root = tempfile::tempdir().unwrap();
    let game = make_game(root.path(), "a", &[("a.rar", FileStatus::Paused)]);
    let other = make_game(root.path(), "b", &[("b.rar", FileStatus::Paused)]);
    let to = root.path().join("elsewhere").join("a");
    std::fs::create_dir_all(&to).unwrap();
    put_note(
        root.path(),
        &game,
        &game.folder,
        &to,
        true,
        NotePhase::Copying,
    );

    recover_interrupted_move(root.path(), std::slice::from_ref(&other));

    assert!(game.folder.join("a.rar.part").exists());
    assert!(to.exists());
    assert!(!root.path().join(MOVE_NOTE).exists());
}

#[test]
fn note_that_no_longer_matches_the_game_touches_nothing() {
    let root = tempfile::tempdir().unwrap();
    let game = make_game(root.path(), "a", &[("a.rar", FileStatus::Paused)]);
    let from = root.path().join("old").join("a");
    let to = root.path().join("new").join("a");
    std::fs::create_dir_all(&from).unwrap();
    std::fs::create_dir_all(&to).unwrap();
    put_note(root.path(), &game, &from, &to, true, NotePhase::Copying);

    recover_interrupted_move(root.path(), std::slice::from_ref(&game));

    assert!(from.exists() && to.exists() && game.folder.exists());
    assert!(!root.path().join(MOVE_NOTE).exists());
}

#[test]
fn note_never_deletes_a_folder_the_game_is_stored_in() {
    let root = tempfile::tempdir().unwrap();
    let game = make_game(root.path(), "a", &[("a.rar", FileStatus::Paused)]);
    // A damaged note whose target lies inside the stored folder.
    let to = game.folder.join("inner");
    std::fs::create_dir_all(&to).unwrap();
    put_note(
        root.path(),
        &game,
        &game.folder,
        &to,
        true,
        NotePhase::Copying,
    );

    recover_interrupted_move(root.path(), std::slice::from_ref(&game));

    assert!(to.exists());
    assert!(game.folder.join("a.rar.part").exists());
    assert!(!root.path().join(MOVE_NOTE).exists());
}

// ----- small rules -----

#[test]
fn a_move_beats_pause_defer_and_requeue_and_loses_to_redownload_and_remove() {
    assert_eq!(StopIntent::Pause.or(StopIntent::Move), StopIntent::Move);
    assert_eq!(StopIntent::Move.or(StopIntent::Pause), StopIntent::Move);
    assert_eq!(StopIntent::Move.or(StopIntent::Defer), StopIntent::Move);
    assert_eq!(StopIntent::Requeue.or(StopIntent::Move), StopIntent::Move);
    assert_eq!(
        StopIntent::Move.or(StopIntent::Redownload),
        StopIntent::Redownload
    );
    let remove = StopIntent::Remove {
        delete_files: false,
    };
    assert_eq!(StopIntent::Move.or(remove), remove);
}

#[test]
fn progress_reports_are_coalesced_to_four_a_second() {
    let start = std::time::Instant::now();
    let mut throttle = Throttle::new(Duration::from_millis(250));

    let passed: Vec<u64> = [0, 100, 249, 250, 300, 499, 500, 760]
        .into_iter()
        .filter(|&ms| throttle.ready(start + Duration::from_millis(ms)))
        .collect();

    assert_eq!(passed, vec![0, 250, 500, 760]);
}

#[test]
fn a_copy_to_another_drive_keeps_a_64_mib_margin() {
    const MIB: u64 = 1024 * 1024;
    assert!(has_room(1000 + 64 * MIB, 1000));
    assert!(!has_room(1000 + 64 * MIB - 1, 1000));
    assert!(
        !has_room(u64::MAX, u64::MAX),
        "a huge folder does not overflow"
    );
}
