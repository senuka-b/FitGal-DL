//! Tests of `EditFiles` (spec 4.3, 6a): add, remove and left-out as one step.
//! They drive `Manager::edit_files` directly. Every refusal test checks that
//! nothing changed: files, statuses, `left_out`, the `.part` files on disk and
//! the dirty flag. Each test works in its own temp folder.

use std::path::Path;
use std::time::Duration;

use tempfile::TempDir;
use tokio::time::timeout;

use super::*;
use crate::download::{FetchRequest, FetchResponse};
use crate::error::ResolveError;
use crate::extract::fake::FakeExtractor;
use crate::links::{ParsedLink, parse_link};
use crate::queue::api::{EditFilesError, EditedFiles};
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

/// The link of file `name` in the game `tag`, unique per tag and name.
fn link(tag: &str, name: &str) -> ParsedLink {
    let id: String = format!("{tag}{name}")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    parse_link(&format!("https://fuckingfast.co/id{id}#{name}")).unwrap()
}

/// A game in `root/games/<tag>` with these files, each with a 3-byte `.part` on disk.
fn make_game(root: &Path, tag: &str, files: &[(&str, FileStatus)]) -> Game {
    let folder = root.join("games").join(tag);
    std::fs::create_dir_all(&folder).unwrap();
    for (name, _) in files {
        std::fs::write(folder.join(format!("{name}.part")), b"abc").unwrap();
    }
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

fn file_id(game: &Game, name: &str) -> FileId {
    game.files
        .iter()
        .find(|file| file.link.filename() == name)
        .map(|file| file.id)
        .unwrap()
}

struct Harness {
    manager: Manager<NoFetcher>,
    _root: TempDir,
    events: broadcast::Receiver<QueueEvent>,
    deleted: mpsc::UnboundedReceiver<PathBuf>,
    // Kept so the channels the manager sends on stay open.
    _finished: mpsc::UnboundedReceiver<TaskFinished>,
    _extracted: mpsc::UnboundedReceiver<extraction::ExtractFinished>,
    _reports: mpsc::UnboundedReceiver<moving::MoveReport>,
    _worker_events: mpsc::UnboundedReceiver<WorkerEvent>,
}

/// A manager holding `games`, with nothing running and nothing to save.
fn harness(root: TempDir, games: Vec<Game>) -> Harness {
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
        mover: Arc::new(crate::relocate::move_tree),
    };
    Harness {
        manager,
        _root: root,
        events: event_receiver,
        deleted,
        _finished: finished,
        _extracted: extracted,
        _reports: reports,
        _worker_events: worker_events,
    }
}

/// Everything a refusal must leave alone.
#[derive(Debug, PartialEq)]
struct Snapshot {
    files: Vec<(FileId, String, FileStatus)>,
    left_out: Vec<ParsedLink>,
    extraction: Extraction,
    dirty: bool,
    disk: Vec<String>,
    marked: usize,
    events: usize,
}

impl Harness {
    fn game(&self, id: GameId) -> &Game {
        self.manager
            .games
            .iter()
            .find(|game| game.id == id)
            .expect("the game is in the queue")
    }

    fn view(&self, id: GameId) -> GameView {
        self.manager
            .snapshot()
            .games
            .into_iter()
            .find(|view| view.id == id)
            .expect("the game is in the queue")
    }

    fn snapshot(&mut self, id: GameId) -> Snapshot {
        let game = self.game(id);
        let mut disk: Vec<String> = std::fs::read_dir(&game.folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        disk.sort();
        let snapshot = Snapshot {
            files: game
                .files
                .iter()
                .map(|file| (file.id, file.link.file_id().to_string(), file.status))
                .collect(),
            left_out: game.left_out.clone(),
            extraction: game.extraction.clone(),
            dirty: self.manager.dirty,
            disk,
            marked: self.manager.pending_game_removal.len(),
            events: 0,
        };
        Snapshot {
            events: self.drain_events().len(),
            ..snapshot
        }
    }

    fn drain_events(&mut self) -> Vec<QueueEvent> {
        let mut out = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            out.push(event);
        }
        out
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

    /// Waits for every background delete to report.
    async fn finish_deletes(&mut self) {
        while !self.manager.deleting.is_empty() {
            let done = timeout(WAIT, self.deleted.recv())
                .await
                .expect("the delete should report")
                .expect("the channel is open");
            self.manager.delete_finished(&done);
        }
    }

    /// Runs the edit and asserts it was refused with `error` and changed nothing.
    fn assert_refused(
        &mut self,
        game: GameId,
        add: Vec<ParsedLink>,
        remove: Vec<FileId>,
        left_out: Vec<ParsedLink>,
        error: EditFilesError,
    ) {
        let before = self.snapshot(game);
        let result = self.manager.edit_files(game, add, remove, left_out);
        assert_eq!(result, Err(error));
        assert_eq!(self.snapshot(game), before, "a refusal changes nothing");
    }
}

fn three_files(root: &Path) -> Game {
    make_game(
        root,
        "g",
        &[
            ("a.rar", FileStatus::Paused),
            ("b.rar", FileStatus::Paused),
            ("c.rar", FileStatus::Paused),
        ],
    )
}

// ----- refusals -----

#[tokio::test]
async fn edit_files_refuses_an_unknown_game() {
    let root = TempDir::new().unwrap();
    let game = three_files(root.path());
    let id = game.id;
    let mut h = harness(root, vec![game]);
    let before = h.snapshot(id);
    let result = h.manager.edit_files(
        GameId::new(),
        vec![link("g", "d.rar")],
        Vec::new(),
        Vec::new(),
    );
    assert_eq!(result, Err(EditFilesError::GameNotFound));
    assert_eq!(h.snapshot(id), before);
}

#[tokio::test]
async fn edit_files_refuses_a_game_marked_for_removal() {
    let root = TempDir::new().unwrap();
    let game = three_files(root.path());
    let id = game.id;
    let mut h = harness(root, vec![game]);
    h.manager.pending_game_removal.insert(id);
    let before = h.snapshot(id);
    // Checks 1-3 run even for an otherwise empty edit.
    let result = h.manager.edit_files(id, Vec::new(), Vec::new(), Vec::new());
    assert_eq!(result, Err(EditFilesError::GameNotFound));
    assert_eq!(h.snapshot(id), before);
}

#[tokio::test]
async fn edit_files_refuses_a_local_game() {
    let root = TempDir::new().unwrap();
    let mut game = three_files(root.path());
    game.origin = Some(Origin::Local);
    let id = game.id;
    let mut h = harness(root, vec![game]);
    h.assert_refused(
        id,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        EditFilesError::LocalGame,
    );
}

#[tokio::test]
async fn edit_files_refuses_a_moving_game() {
    let root = TempDir::new().unwrap();
    let game = three_files(root.path());
    let id = game.id;
    let to = root.path().join("elsewhere");
    let mut h = harness(root, vec![game]);
    h.manager.move_game(id, to).await.unwrap();
    assert!(h.manager.is_moving(id));
    h.drain_events();
    h.assert_refused(
        id,
        vec![link("g", "d.rar")],
        Vec::new(),
        Vec::new(),
        EditFilesError::Moving,
    );
}

#[tokio::test]
async fn edit_files_refuses_a_file_of_another_game() {
    let root = TempDir::new().unwrap();
    let game = three_files(root.path());
    let other = make_game(root.path(), "h", &[("z.rar", FileStatus::Paused)]);
    let (id, foreign) = (game.id, file_id(&other, "z.rar"));
    let mut h = harness(root, vec![game, other]);
    let a = file_id(h.game(id), "a.rar");
    h.assert_refused(
        id,
        Vec::new(),
        vec![a, foreign],
        Vec::new(),
        EditFilesError::FileNotFound,
    );
    h.assert_refused(
        id,
        Vec::new(),
        vec![FileId::new()],
        Vec::new(),
        EditFilesError::FileNotFound,
    );
}

#[tokio::test]
async fn edit_files_refuses_when_no_file_would_remain() {
    let root = TempDir::new().unwrap();
    let game = three_files(root.path());
    let id = game.id;
    let mut h = harness(root, vec![game]);
    let all: Vec<FileId> = h.game(id).files.iter().map(|file| file.id).collect();
    h.assert_refused(
        id,
        Vec::new(),
        all.clone(),
        Vec::new(),
        EditFilesError::NoFilesLeft,
    );
    // A link the game already holds adds nothing, so it does not help either.
    h.assert_refused(
        id,
        vec![link("g", "a.rar")],
        all,
        vec![link("g", "x.rar")],
        EditFilesError::NoFilesLeft,
    );
    let folder = h.game(id).folder.clone();
    for name in ["a.rar", "b.rar", "c.rar"] {
        assert!(folder.join(format!("{name}.part")).exists());
    }
    assert!(h.manager.deleting.is_empty());
}

#[tokio::test]
async fn edit_files_refuses_a_link_held_by_another_game_before_deleting() {
    let root = TempDir::new().unwrap();
    let game = three_files(root.path());
    let other = make_game(root.path(), "h", &[("z.rar", FileStatus::Paused)]);
    let id = game.id;
    let mut h = harness(root, vec![game, other]);
    let a = file_id(h.game(id), "a.rar");
    h.assert_refused(
        id,
        vec![link("h", "z.rar")],
        vec![a],
        Vec::new(),
        EditFilesError::DuplicateLink,
    );
    assert!(h.game(id).folder.join("a.rar.part").exists());
    assert!(h.manager.deleting.is_empty());
}

#[tokio::test]
async fn edit_files_refuses_a_link_listed_twice() {
    let root = TempDir::new().unwrap();
    let game = three_files(root.path());
    let id = game.id;
    let mut h = harness(root, vec![game]);
    let a = file_id(h.game(id), "a.rar");
    h.assert_refused(
        id,
        vec![link("g", "d.rar"), link("g", "d.rar")],
        vec![a],
        Vec::new(),
        EditFilesError::DuplicateLink,
    );
}

#[tokio::test]
async fn edit_files_refuses_a_filename_that_matches_a_kept_file_ignoring_case() {
    let root = TempDir::new().unwrap();
    let game = three_files(root.path());
    let id = game.id;
    let mut h = harness(root, vec![game]);
    let a = file_id(h.game(id), "a.rar");
    h.assert_refused(
        id,
        vec![link("other", "B.RAR")],
        vec![a],
        Vec::new(),
        EditFilesError::DuplicateFilename,
    );
}

#[tokio::test]
async fn edit_files_allows_the_name_of_a_file_removed_in_the_same_edit() {
    let root = TempDir::new().unwrap();
    let game = three_files(root.path());
    let id = game.id;
    let mut h = harness(root, vec![game]);
    let b = file_id(h.game(id), "b.rar");
    let result = h
        .manager
        .edit_files(id, vec![link("other", "B.RAR")], vec![b], Vec::new())
        .unwrap();
    assert_eq!(result.removed, 1);
    assert_eq!(result.added.len(), 1);
    let names: Vec<&str> = h
        .game(id)
        .files
        .iter()
        .map(|file| file.link.filename())
        .collect();
    assert_eq!(names, ["a.rar", "c.rar", "B.RAR"]);
}

// ----- effects -----

#[tokio::test]
async fn edit_files_skips_a_link_the_game_already_holds() {
    let root = TempDir::new().unwrap();
    let game = three_files(root.path());
    let id = game.id;
    let mut h = harness(root, vec![game]);
    let result = h
        .manager
        .edit_files(id, vec![link("g", "a.rar")], Vec::new(), Vec::new())
        .unwrap();
    assert_eq!(
        result,
        EditedFiles {
            added: Vec::new(),
            removed: 0
        }
    );
    assert_eq!(h.game(id).files.len(), 3);
    assert!(!h.manager.dirty, "nothing changed");
}

#[tokio::test]
async fn edit_files_applies_add_remove_and_left_out_together() {
    let root = TempDir::new().unwrap();
    let mut game = three_files(root.path());
    game.left_out = vec![link("g", "old.rar")];
    let id = game.id;
    let mut h = harness(root, vec![game]);
    let b = file_id(h.game(id), "b.rar");
    let folder = h.game(id).folder.clone();

    let result = h
        .manager
        .edit_files(
            id,
            vec![link("g", "d.rar")],
            vec![b],
            vec![link("g", "x.rar"), link("g", "y.rar")],
        )
        .unwrap();

    let game = h.game(id);
    assert_eq!(game.files.len(), 3);
    let last = game.files.last().unwrap();
    assert_eq!(last.link.filename(), "d.rar");
    assert_eq!(last.status, FileStatus::Paused);
    assert_eq!(
        result,
        EditedFiles {
            added: vec![last.id],
            removed: 1
        }
    );
    assert_eq!(game.left_out, vec![link("g", "x.rar"), link("g", "y.rar")]);
    assert_eq!(h.view(id).left_out.len(), 2);
    assert!(h.manager.dirty);

    h.finish_deletes().await;
    assert!(
        !folder.join("b.rar.part").exists(),
        "the removed file is deleted"
    );
    assert!(folder.join("a.rar.part").exists());
    assert!(folder.join("c.rar.part").exists());

    let events = h.drain_events();
    assert!(
        matches!(events.last(), Some(QueueEvent::GameChanged(view)) if view.id == id && view.left_out.len() == 2),
        "the last event carries the final state: {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, QueueEvent::FileRemoved(gone) if *gone == b))
    );
}

#[tokio::test]
async fn edit_files_stops_and_deletes_a_running_file() {
    let root = TempDir::new().unwrap();
    let game = three_files(root.path());
    let id = game.id;
    let mut h = harness(root, vec![game]);
    let a = file_id(h.game(id), "a.rar");
    h.make_running(a, FileStatus::Downloading);
    let result = h
        .manager
        .edit_files(id, Vec::new(), vec![a], Vec::new())
        .unwrap();
    assert_eq!(result.removed, 1);
    let running = &h.manager.running[&a];
    assert_eq!(
        running.stop,
        Some(StopIntent::Remove { delete_files: true })
    );
    assert!(running.cancel.is_cancelled());
}

#[tokio::test]
async fn edit_files_removes_a_file_with_nothing_on_disk() {
    let root = TempDir::new().unwrap();
    let game = three_files(root.path());
    let id = game.id;
    let mut h = harness(root, vec![game]);
    let b = file_id(h.game(id), "b.rar");
    std::fs::remove_file(h.game(id).folder.join("b.rar.part")).unwrap();
    let result = h
        .manager
        .edit_files(id, Vec::new(), vec![b], Vec::new())
        .unwrap();
    h.finish_deletes().await;
    assert_eq!(result.removed, 1);
    assert_eq!(h.game(id).files.len(), 2);
    assert!(h.manager.find_file(b).is_none());
}

#[tokio::test]
async fn edit_files_resets_extraction() {
    let root = TempDir::new().unwrap();
    let mut game = three_files(root.path());
    game.extraction = Extraction::Done {
        archives_removed: false,
    };
    let id = game.id;
    let mut h = harness(root, vec![game]);
    h.manager
        .edit_files(id, vec![link("g", "d.rar")], Vec::new(), Vec::new())
        .unwrap();
    assert_eq!(h.game(id).extraction, Extraction::NotStarted);
}

#[tokio::test]
async fn edit_files_normalises_left_out() {
    let root = TempDir::new().unwrap();
    let game = three_files(root.path());
    let other = make_game(root.path(), "h", &[("z.rar", FileStatus::Paused)]);
    let id = game.id;
    let mut h = harness(root, vec![game, other]);
    let b = file_id(h.game(id), "b.rar");
    let left_out = vec![
        link("g", "k1.rar"),
        link("g", "d.rar"), // in `add`
        link("g", "a.rar"), // held and kept
        link("g", "k2.rar"),
        link("g", "k1.rar"), // repeat
        link("h", "z.rar"),  // held by another game
        link("g", "b.rar"),  // held, but removed in this edit: stays left out
        link("g", "k3.rar"),
    ];
    h.manager
        .edit_files(id, vec![link("g", "d.rar")], vec![b], left_out)
        .unwrap();
    assert_eq!(
        h.game(id).left_out,
        vec![
            link("g", "k1.rar"),
            link("g", "k2.rar"),
            link("g", "b.rar"),
            link("g", "k3.rar"),
        ]
    );
}

#[tokio::test]
async fn edit_files_with_nothing_to_change_is_a_no_op() {
    let root = TempDir::new().unwrap();
    let mut game = three_files(root.path());
    game.left_out = vec![link("g", "x.rar"), link("g", "y.rar")];
    let id = game.id;
    let mut h = harness(root, vec![game]);
    h.drain_events();
    let before = h.snapshot(id);
    // The same list, with a link the game holds and a repeat that normalise away.
    let result = h
        .manager
        .edit_files(
            id,
            Vec::new(),
            Vec::new(),
            vec![
                link("g", "x.rar"),
                link("g", "a.rar"),
                link("g", "y.rar"),
                link("g", "x.rar"),
            ],
        )
        .unwrap();
    assert_eq!(
        result,
        EditedFiles {
            added: Vec::new(),
            removed: 0
        }
    );
    assert_eq!(h.snapshot(id), before, "no save mark, no event");
    assert!(!h.manager.dirty);
}

#[tokio::test]
async fn edit_files_changes_only_left_out_when_that_is_all_that_differs() {
    let root = TempDir::new().unwrap();
    let game = three_files(root.path());
    let id = game.id;
    let mut h = harness(root, vec![game]);
    h.drain_events();
    let result = h
        .manager
        .edit_files(id, Vec::new(), Vec::new(), vec![link("g", "x.rar")])
        .unwrap();
    assert_eq!(result.removed, 0);
    assert_eq!(h.game(id).left_out, vec![link("g", "x.rar")]);
    assert!(h.manager.dirty);
    let events = h.drain_events();
    assert_eq!(events.len(), 1, "{events:?}");
    assert!(matches!(events[0], QueueEvent::GameChanged(_)));
}

#[tokio::test]
async fn edit_files_leaves_the_game_unmarked_for_removal() {
    let root = TempDir::new().unwrap();
    let game = three_files(root.path());
    let id = game.id;
    let mut h = harness(root, vec![game]);
    let all: Vec<FileId> = h.game(id).files.iter().map(|file| file.id).collect();
    // Every held file goes, one new file comes: the game must stay.
    let result = h
        .manager
        .edit_files(id, vec![link("g", "d.rar")], all, Vec::new())
        .unwrap();
    assert_eq!(result.removed, 3);
    assert!(h.manager.pending_game_removal.is_empty());
    let game = h.game(id);
    assert_eq!(game.files.len(), 1);
    assert_eq!(game.files[0].link.filename(), "d.rar");
    h.finish_deletes().await;
    assert!(h.manager.games.iter().any(|game| game.id == id));
}
