//! The queue manager: one task that owns every game and file.
//!
//! Nothing else touches the data. Other code sends [`Command`]s and listens to
//! [`QueueEvent`]s (see `api.rs`), so there is no lock anywhere.
//!
//! The manager loop waits for eight things and handles one at a time:
//!
//! 1. a command from a [`QueueHandle`];
//! 2. a download task that ended (`TaskFinished`);
//! 3. a "click needed" report from the resolver worker;
//! 4. a 250 ms tick: copy each running file's progress into the state and publish it;
//! 5. a 1 s tick: save the state if it changed (the debounce of FR-22);
//! 6. a finished background delete (the files of a removed or redownloaded file);
//! 7. an extraction task that ended (`ExtractFinished`, see `extraction.rs`);
//! 8. a report from a folder move (`MoveReport`, see `moving.rs`).
//!
//! After each of them it lets a move whose downloads have stopped go on
//! ([`Manager::advance_move`]), runs the window sweep
//! ([`Manager::apply_schedule`]), then the scheduler, which starts queued
//! files while there are free slots.
//!
//! A running file has a [`Running`] entry. Stopping it only cancels its token
//! and records *why* ([`StopIntent`]); the file gets its new status when the
//! task has really ended, so a slot is never freed early.

mod editing;
mod extraction;
mod moving;

#[cfg(test)]
mod edit_tests;
#[cfg(test)]
mod extract_tests;
#[cfg(test)]
mod move_tests;

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::time::{Instant, MissedTickBehavior, interval_at};
use tokio_util::sync::CancellationToken;

use crate::extract::{DeleteMode, ExtractTarget, Extraction, Extractor};
use extraction::{ExtractFinished, RunningExtraction};
use moving::{MoveReport, Mover, Moving, Recovery};

use super::api::{
    AddError, AddLinksError, AddedLinks, BulkAction, Command, EditFilesError, EditedFiles,
    FileGroupView, FileProgress, FileView, GameView, LeftOutGroupView, LeftOutView, LinkEditError,
    MoveError, QueueConfig, QueueError, QueueEvent, QueueHandle, QueueSnapshot, Selection, Target,
};
use super::schedule::{WindowAction, pick_next, pick_to_stop, pick_window_changes};
use super::state::{FileEvent, apply, game_status};
use super::worker::{ResolverClient, ResolverHandle, WorkerEvent};
use super::{FailReason, File, FileId, FileStatus, Game, GameId, Origin};
use crate::download::{
    Destination, DownloadOutcome, HttpFetcher, Progress, RetryPolicy, download_file,
};
use crate::error::{DownloadError, StoreError};
use crate::links::batch_release;
use crate::repack::group_files;
use crate::store::{
    MAX_CONCURRENT, MIN_CONCURRENT, STATE_FILE, encode_state, is_unreadable_link, load_state,
    write_atomic,
};
use crate::window::{Clock, Schedule};

/// The canonical form of `path`, or `path` itself when it cannot be resolved.
fn canonical_or_same(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// True when `folder` equals, contains or sits inside one of `used`. Paths
/// are compared in canonical form (the raw path when it cannot be resolved),
/// so a symlink or `..` does not hide an overlap.
fn overlaps_any<'a>(folder: &Path, mut used: impl Iterator<Item = &'a Path>) -> bool {
    let wanted: PathBuf = canonical_or_same(folder);
    used.any(|other| {
        let other: PathBuf = canonical_or_same(other);
        other.starts_with(&wanted) || wanted.starts_with(&other)
    })
}

/// Why [`Manager::new_links`] refused a batch of links.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkClash {
    /// A link belongs to another game, or is listed twice.
    DuplicateLink,
    /// Two files of the game would get the same file name.
    DuplicateFilename,
}

/// How many commands may wait for the manager.
const COMMAND_BUFFER: usize = 256;

/// How many events a slow listener may fall behind before it loses some.
const EVENT_CAPACITY: usize = 1024;

/// How often running files' progress is read and published (FR-20).
const PROGRESS_TICK: Duration = Duration::from_millis(250);

/// The least time between two saves (FR-22).
const SAVE_TICK: Duration = Duration::from_secs(1);

/// Loads the saved state, starts the manager task and returns the handle to
/// talk to it. The starting download limit comes from the configuration
/// (clamped); the queue never reads or writes `settings.json`.
///
/// Nothing starts downloading: files that were active or queued when the app
/// last ran come back `Paused` (FR-23).
pub async fn spawn_queue<F>(config: QueueConfig<F>) -> Result<QueueHandle, StoreError>
where
    F: HttpFetcher + Clone + Send + Sync + 'static,
{
    let QueueConfig {
        state_dir,
        max_concurrent,
        fetcher,
        retry,
        resolver,
        worker_events,
        save_counter,
        schedule,
        clock,
        extractor,
        auto_extract,
        extract_target,
    } = config;
    let games: Vec<Game> = load_games(state_dir.clone()).await?;
    let recovery: Recovery = recover_move(state_dir.clone(), games.clone()).await;

    let (command_sender, commands) = mpsc::channel(COMMAND_BUFFER);
    let (events, _first_listener) = broadcast::channel(EVENT_CAPACITY);
    let (finished_sender, finished) = mpsc::unbounded_channel();
    let (deleted_sender, deleted) = mpsc::unbounded_channel();
    let (extract_finished_sender, extract_finished) = mpsc::unbounded_channel();
    let (move_finished_sender, move_finished) = mpsc::unbounded_channel();

    let mut manager = Manager {
        games,
        max_concurrent: max_concurrent.clamp(MIN_CONCURRENT, MAX_CONCURRENT),
        state_dir,
        fetcher,
        retry,
        resolver,
        running: HashMap::new(),
        resolver_waiting: None,
        pending_game_removal: HashSet::new(),
        events: events.clone(),
        finished_sender,
        deleting: HashMap::new(),
        deleted_sender,
        dirty: false,
        shutting_down: false,
        shutdown_replies: Vec::new(),
        interrupted: Vec::new(),
        save_counter,
        window: schedule.clamped(),
        clock,
        extractor,
        extracting: HashMap::new(),
        extract_finished_sender,
        next_extract_run: 0,
        auto_extract,
        extract_target,
        moving: None,
        old_copy_deletes: 0,
        move_finished_sender,
        mover: Arc::new(crate::relocate::move_tree),
    };
    if let Some(old_folder) = recovery.old_folder {
        manager.remove_old_folder_in_background(old_folder, crate::relocate::remove_old);
    }
    manager.discard_stale_staging();
    tokio::spawn(manager.run(
        commands,
        finished,
        deleted,
        extract_finished,
        move_finished,
        worker_events,
    ));
    Ok(QueueHandle::new(command_sender, events).with_recovered(recovery.moved))
}

/// Reads `state.json` on a blocking thread (it is a plain `std::fs` call).
async fn load_games(state_dir: PathBuf) -> Result<Vec<Game>, StoreError> {
    match tokio::task::spawn_blocking(move || load_state(&state_dir)).await {
        Ok(result) => result,
        Err(join_error) => Err(StoreError::Io(std::io::Error::other(join_error))),
    }
}

/// Cleans up after an interrupted folder move (see [`moving::recover_interrupted_move`])
/// on a blocking thread. It only logs failures: a start never fails because of it.
async fn recover_move(state_dir: PathBuf, games: Vec<Game>) -> Recovery {
    let result =
        tokio::task::spawn_blocking(move || moving::recover_interrupted_move(&state_dir, &games))
            .await;
    match result {
        Ok(recovery) => recovery,
        Err(join_error) => {
            tracing::error!(error = %join_error, "recovering an interrupted move panicked");
            Recovery::default()
        }
    }
}

/// Why a running file is being stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopIntent {
    /// The user paused it (or the app is shutting down).
    Pause,
    /// The download window closed (or the app is shutting down and the game
    /// is scheduled): the file ends as `WaitingForSchedule`.
    Defer,
    /// The download limit was lowered: back to `Queued`.
    Requeue,
    /// The user removed it.
    Remove { delete_files: bool },
    /// The user wants it downloaded again from byte 0.
    Redownload,
    /// The game's folder is about to move: the file ends `Paused`, like a
    /// pause, and the move starts it again afterwards.
    Move,
}

impl StopIntent {
    /// How strong the intent is: a destructive one beats a gentle one.
    fn strength(self) -> u8 {
        match self {
            StopIntent::Remove { .. } => 5,
            StopIntent::Redownload => 4,
            StopIntent::Move => 3,
            StopIntent::Pause => 2,
            StopIntent::Defer => 1,
            StopIntent::Requeue => 0,
        }
    }

    /// The intent to keep when a second stop arrives before the task has ended:
    /// `Remove` beats `Redownload` beats `Move` beats `Pause` beats `Defer`
    /// beats `Requeue`. Two removes delete the files if either one asked for it.
    fn or(self, other: StopIntent) -> StopIntent {
        match (self, other) {
            (
                StopIntent::Remove {
                    delete_files: first,
                },
                StopIntent::Remove {
                    delete_files: second,
                },
            ) => StopIntent::Remove {
                delete_files: first || second,
            },
            _ if other.strength() > self.strength() => other,
            _ => self,
        }
    }
}

/// A file that has a download task.
struct Running {
    cancel: CancellationToken,
    progress: watch::Receiver<Progress>,
    /// The progress last copied into the state, to publish only changes.
    last_seen: Progress,
    stop: Option<StopIntent>,
}

/// What a download task reports when it ends.
struct TaskFinished {
    file: FileId,
    result: Result<DownloadOutcome, DownloadError>,
}

struct Manager<F> {
    games: Vec<Game>,
    max_concurrent: usize,
    state_dir: PathBuf,
    fetcher: F,
    retry: RetryPolicy,
    resolver: ResolverClient,
    running: HashMap<FileId, Running>,
    /// The file that needs a human click right now.
    resolver_waiting: Option<FileId>,
    /// Games to remove as soon as their last running file has stopped.
    pending_game_removal: HashSet<GameId>,
    events: broadcast::Sender<QueueEvent>,
    finished_sender: mpsc::UnboundedSender<TaskFinished>,
    /// Final-file paths (and extraction output folders) being deleted in the
    /// background, with how many deletes are in flight for each. The
    /// scheduler skips file paths that are listed here.
    deleting: HashMap<PathBuf, usize>,
    deleted_sender: mpsc::UnboundedSender<PathBuf>,
    /// True if the state changed since the last successful save.
    dirty: bool,
    shutting_down: bool,
    shutdown_replies: Vec<oneshot::Sender<Result<Vec<FileId>, QueueError>>>,
    /// Files of unscheduled games that were running or queued when the
    /// shutdown began; every `Shutdown` is answered with this list.
    interrupted: Vec<FileId>,
    /// The daily download window (kept in memory; the settings file owns it).
    window: Schedule,
    /// Where the window rules read the local time from.
    clock: Arc<dyn Clock>,
    save_counter: Option<Arc<AtomicUsize>>,
    /// Unpacks archives.
    extractor: Arc<dyn Extractor>,
    /// Games that have an extraction task, until the task has reported back.
    extracting: HashMap<GameId, RunningExtraction>,
    extract_finished_sender: mpsc::UnboundedSender<ExtractFinished>,
    /// The number of the last extraction run started; tells runs apart.
    next_extract_run: u64,
    /// Start unpacking by itself when a game's last file is done.
    auto_extract: bool,
    /// Where unpacked files go.
    extract_target: ExtractTarget,
    /// The move of a game's folder, while one runs (one at a time).
    moving: Option<Moving>,
    /// Old copies being deleted after a finished move. No new move starts
    /// meanwhile: the delete and a move share the one `move.json`.
    old_copy_deletes: usize,
    move_finished_sender: mpsc::UnboundedSender<MoveReport>,
    /// Moves a folder on disk: [`crate::relocate::move_tree`]; tests use fakes.
    mover: Mover,
}

impl<F> Manager<F>
where
    F: HttpFetcher + Clone + Send + Sync + 'static,
{
    /// The manager loop. Returns after a shutdown, once the state is saved.
    async fn run(
        mut self,
        mut commands: mpsc::Receiver<Command>,
        mut finished: mpsc::UnboundedReceiver<TaskFinished>,
        mut deleted: mpsc::UnboundedReceiver<PathBuf>,
        mut extract_finished: mpsc::UnboundedReceiver<ExtractFinished>,
        mut move_finished: mpsc::UnboundedReceiver<MoveReport>,
        mut worker_events: mpsc::UnboundedReceiver<WorkerEvent>,
    ) {
        let mut progress_tick = interval_at(Instant::now() + PROGRESS_TICK, PROGRESS_TICK);
        progress_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut save_tick = interval_at(Instant::now() + SAVE_TICK, SAVE_TICK);
        save_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut commands_open: bool = true;
        let mut worker_open: bool = true;

        loop {
            tokio::select! {
                command = commands.recv(), if commands_open => match command {
                    Some(command) => self.handle_command(command).await,
                    None => {
                        // Every handle was dropped: nobody can ask for anything
                        // any more, so stop like a shutdown would.
                        commands_open = false;
                        self.begin_shutdown(None);
                    }
                },
                Some(done) = finished.recv() => self.handle_finished(done),
                Some(path) = deleted.recv() => self.delete_finished(&path),
                Some(done) = extract_finished.recv() => self.handle_extract_finished(done),
                Some(report) = move_finished.recv() => self.handle_move_report(report).await,
                event = worker_events.recv(), if worker_open => match event {
                    Some(event) => self.handle_worker_event(event),
                    None => {
                        // The resolver worker died. Nobody can end a click
                        // request now, so clear it and stop listening.
                        worker_open = false;
                        self.worker_gone();
                    }
                },
                _ = progress_tick.tick() => self.poll_progress(),
                _ = save_tick.tick() => self.save_if_dirty().await,
            }
            self.advance_move().await;
            self.apply_schedule();
            self.schedule();
            if self.shutting_down
                && self.running.is_empty()
                && self.extracting.is_empty()
                && self.deleting.is_empty()
                && self.moving.is_none()
            {
                self.finish_shutdown().await;
                return;
            }
        }
    }

    // ----- commands -----

    async fn handle_command(&mut self, command: Command) {
        if self.shutting_down && !matches!(command, Command::Snapshot(_) | Command::Shutdown(_)) {
            // Dropping the command drops a reply channel with it, so an
            // `add_game` caller sees `Stopped`.
            tracing::debug!("command ignored: the queue is shutting down");
            return;
        }
        match command {
            Command::AddGame {
                name,
                folder,
                links,
                origin,
                left_out,
                reply,
            } => {
                let result: Result<GameId, AddError> =
                    self.add_game(name, folder, links, origin, left_out);
                // The caller may have stopped waiting; nothing to do then.
                let _ = reply.send(result);
            }
            Command::AddLocalGame {
                name,
                folder,
                reply,
            } => {
                let result: Result<GameId, AddError> = self.add_local_game(name, folder);
                let _ = reply.send(result);
            }
            Command::Start(target) => self.start(target),
            Command::Pause(target) => self.pause(target),
            Command::Retry(target) => self.retry(target),
            Command::Redownload(target) => self.redownload(target),
            Command::Remove {
                target,
                delete_files,
            } => self.remove(target, delete_files),
            Command::Bulk { action, selection } => self.bulk(action, selection),
            Command::ReplaceLink { file, link, reply } => {
                let result: Result<(), LinkEditError> = self.replace_link(file, link);
                let _ = reply.send(result);
            }
            Command::AddLinks { game, links, reply } => {
                let result: Result<AddedLinks, AddLinksError> = self.add_links(game, links);
                let _ = reply.send(result);
            }
            Command::EditFiles {
                game,
                add,
                remove,
                left_out,
                reply,
            } => {
                let result: Result<EditedFiles, EditFilesError> =
                    self.edit_files(game, add, remove, left_out);
                let _ = reply.send(result);
            }
            Command::Extract { game, password } => self.extract(game, password),
            Command::CancelExtract(game) => self.cancel_extract(game),
            Command::SetExtractOptions {
                auto_extract,
                target,
            } => {
                self.auto_extract = auto_extract;
                self.extract_target = target;
            }
            Command::SetGameDeleteArchives {
                game,
                delete_archives,
            } => self.set_game_delete_archives(game, delete_archives),
            Command::SetGameDeleteMode { game, mode } => self.set_game_delete_mode(game, mode),
            Command::SetMaxConcurrent(limit) => self.set_max_concurrent(limit),
            Command::SetSchedule(schedule) => self.window = schedule.clamped(),
            Command::SetGameScheduled { game, scheduled } => {
                self.set_game_scheduled(game, scheduled);
            }
            Command::MoveGame {
                game,
                parent,
                reply,
            } => {
                let result: Result<(), MoveError> = self.move_game(game, parent).await;
                let _ = reply.send(result);
            }
            Command::CancelMove(game) => self.cancel_move(game),
            Command::Snapshot(reply) => {
                let _ = reply.send(self.snapshot());
            }
            Command::Shutdown(reply) => self.begin_shutdown(Some(reply)),
        }
    }

    fn add_game(
        &mut self,
        name: String,
        folder: PathBuf,
        links: Vec<crate::links::ParsedLink>,
        origin: Origin,
        left_out: Vec<crate::links::ParsedLink>,
    ) -> Result<GameId, AddError> {
        // "Local" means zero files and comes in through `add_local_game`.
        if matches!(origin, Origin::Local) {
            return Err(AddError::LocalOrigin);
        }
        if links.is_empty() {
            return Err(AddError::NoLinks);
        }
        self.check_folder_free(&folder)?;
        let known: HashSet<&str> = self
            .games
            .iter()
            .flat_map(|game| game.files.iter())
            .map(|file| file.link.file_id())
            .collect();
        let mut seen: HashSet<&str> = HashSet::new();
        for link in &links {
            let file_id: &str = link.file_id();
            if known.contains(file_id) || !seen.insert(file_id) {
                return Err(AddError::DuplicateLink);
            }
        }
        // Two links with one filename (compared without case, as Windows and
        // macOS do) would share a `.part` and a final path.
        let mut names: HashSet<String> = HashSet::new();
        for link in &links {
            if !names.insert(link.filename().to_lowercase()) {
                return Err(AddError::DuplicateFilename);
            }
        }

        let left_out: Vec<crate::links::ParsedLink> = left_out
            .into_iter()
            .filter(|link| !links.iter().any(|kept| kept.file_id() == link.file_id()))
            .collect();
        let files: Vec<File> = links
            .into_iter()
            .map(|link| File {
                id: FileId::new(),
                link,
                status: FileStatus::Paused,
                bytes_done: 0,
                bytes_total: None,
                attempts: 0,
                last_error: None,
                link_replaced: false,
            })
            .collect();
        let game = Game {
            id: GameId::new(),
            name,
            folder,
            created_at: unix_seconds(),
            origin: Some(origin),
            scheduled: false,
            extraction: Extraction::NotStarted,
            delete_archives: false,
            delete_mode: DeleteMode::default(),
            files,
            left_out,
        };
        let id: GameId = game.id;
        self.emit(QueueEvent::GameAdded(game_view(&game, None)));
        self.games.push(game);
        self.dirty = true;
        Ok(id)
    }

    /// Adds a game that is already installed: no files, nothing to download
    /// or unpack, and `folder` is its install folder. Refused like
    /// [`Manager::add_game`] when another game uses the folder.
    fn add_local_game(&mut self, name: String, folder: PathBuf) -> Result<GameId, AddError> {
        self.check_folder_free(&folder)?;
        let game = Game {
            id: GameId::new(),
            name,
            folder,
            created_at: unix_seconds(),
            origin: Some(Origin::Local),
            scheduled: false,
            extraction: Extraction::NotStarted,
            delete_archives: false,
            delete_mode: DeleteMode::default(),
            files: Vec::new(),
            left_out: Vec::new(),
        };
        let id: GameId = game.id;
        self.emit(QueueEvent::GameAdded(game_view(&game, None)));
        self.games.push(game);
        self.dirty = true;
        Ok(id)
    }

    /// Refuses a folder that equals, contains or sits inside another game's
    /// folder, or a folder a running move uses (see [`overlaps_any`] and
    /// [`Manager::move_folders`]).
    fn check_folder_free(&self, folder: &Path) -> Result<(), AddError> {
        let used = self
            .games
            .iter()
            .map(|game| game.folder.as_path())
            .chain(self.move_folders())
            .chain(self.deleting.keys().map(PathBuf::as_path));
        if overlaps_any(folder, used) {
            return Err(AddError::FolderInUse);
        }
        Ok(())
    }

    /// One bulk command: resolves the selection to ids and runs the same
    /// per-file code as the single commands. Unknown ids are skipped.
    ///
    /// `Start` on games has [`Target::Game`] semantics (failed files are
    /// retried too); on files it has [`Target::File`] semantics. `Remove` on
    /// games behaves like [`Target::Game`].
    fn bulk(&mut self, action: BulkAction, selection: Selection) {
        match (action, selection) {
            (BulkAction::Start, Selection::Files(files)) => {
                let ids: Vec<FileId> = self.existing_files(&files);
                self.start_files(ids, false);
            }
            (BulkAction::Start, Selection::Games(games)) => {
                let ids: Vec<FileId> = self.files_of_games(&games);
                self.start_files(ids, true);
            }
            (BulkAction::Pause, selection) => {
                let ids: Vec<FileId> = self.selection_ids(&selection);
                self.pause_files(&ids);
            }
            (BulkAction::Retry, selection) => {
                let ids: Vec<FileId> = self.selection_ids(&selection);
                self.retry_files(ids);
            }
            (BulkAction::Remove { delete_files }, Selection::Files(files)) => {
                let ids: Vec<FileId> = self.existing_files(&files);
                self.remove_files(ids, delete_files);
            }
            (BulkAction::Remove { delete_files }, Selection::Games(games)) => {
                let games: Vec<GameId> = self.existing_games(&games);
                self.remove_games(games, delete_files);
            }
        }
    }

    /// The ids a selection stands for, in queue order, without duplicates.
    fn selection_ids(&self, selection: &Selection) -> Vec<FileId> {
        match selection {
            Selection::Files(files) => self.existing_files(files),
            Selection::Games(games) => self.files_of_games(games),
        }
    }

    /// Those of `files` that exist, in queue order, each once.
    fn existing_files(&self, files: &[FileId]) -> Vec<FileId> {
        let wanted: HashSet<FileId> = files.iter().copied().collect();
        self.games
            .iter()
            .flat_map(|game| game.files.iter())
            .map(|file| file.id)
            .filter(|id| wanted.contains(id))
            .collect()
    }

    /// Those of `games` that exist, in queue order, each once.
    fn existing_games(&self, games: &[GameId]) -> Vec<GameId> {
        let wanted: HashSet<GameId> = games.iter().copied().collect();
        self.games
            .iter()
            .map(|game| game.id)
            .filter(|id| wanted.contains(id))
            .collect()
    }

    /// The files of those of `games` that exist, in queue order.
    fn files_of_games(&self, games: &[GameId]) -> Vec<FileId> {
        let wanted: HashSet<GameId> = games.iter().copied().collect();
        self.games
            .iter()
            .filter(|game| wanted.contains(&game.id))
            .flat_map(|game| game.files.iter())
            .map(|file| file.id)
            .collect()
    }

    /// `Paused` to `Queued`. For a game or everything, `Failed` files are retried too.
    fn start(&mut self, target: Target) {
        let retry_failed: bool = !matches!(target, Target::File(_));
        let ids: Vec<FileId> = self.file_ids(target);
        self.start_files(ids, retry_failed);
    }

    /// `Paused` to `Queued` for each file; with `retry_failed`, `Failed` files
    /// are retried too. Files of a game whose folder is moving are left alone.
    ///
    /// A running file that is only being paused is started again: its pause
    /// becomes a requeue, so the user's last word wins.
    fn start_files(&mut self, ids: Vec<FileId>, retry_failed: bool) {
        for id in self.without_moving_files(ids, "start") {
            if self.refuse_unreadable(id, "start") {
                continue;
            }
            if self.revive_pausing(id) {
                continue;
            }
            let started: bool = self.change_status(id, &FileEvent::Start);
            if !started && retry_failed {
                self.retry_file(id);
            }
        }
    }

    /// For a running file: a pending `Pause` becomes `Requeue`. Returns
    /// whether the file is running.
    fn revive_pausing(&mut self, id: FileId) -> bool {
        let Some(running) = self.running.get_mut(&id) else {
            return false;
        };
        if running.stop == Some(StopIntent::Pause) {
            running.stop = Some(StopIntent::Requeue);
        }
        true
    }

    fn pause(&mut self, target: Target) {
        let ids: Vec<FileId> = self.file_ids(target);
        self.pause_files(&ids);
    }

    /// Idle files become `Paused` at once; a running file is told to stop and
    /// settles when its task reports. A file paused while its game's folder
    /// moves stays paused after the move.
    fn pause_files(&mut self, ids: &[FileId]) {
        for &id in ids {
            let was_running: bool = self.stop_running(id, StopIntent::Pause);
            if !was_running {
                self.change_status(id, &FileEvent::Paused);
            }
        }
        self.keep_paused_after_move(ids);
    }

    fn retry(&mut self, target: Target) {
        let ids: Vec<FileId> = self.file_ids(target);
        self.retry_files(ids);
    }

    /// Retries each file; files of a game whose folder is moving are left alone.
    fn retry_files(&mut self, ids: Vec<FileId>) {
        for id in self.without_moving_files(ids, "retry") {
            self.retry_file(id);
        }
    }

    /// `Failed` to `Queued`, with the attempts and the error cleared.
    fn retry_file(&mut self, id: FileId) {
        if self.refuse_unreadable(id, "retry") {
            return;
        }
        let Some((_, file)) = self.find_file_mut(id) else {
            return;
        };
        let Some(next) = apply(&file.status, &FileEvent::Retry) else {
            return;
        };
        file.status = next;
        file.attempts = 0;
        file.last_error = None;
        self.file_updated(id);
    }

    fn redownload(&mut self, target: Target) {
        let ids: Vec<FileId> = self.file_ids(target);
        for id in self.without_moving_files(ids, "redownload") {
            if self.refuse_unreadable(id, "redownload") {
                continue;
            }
            self.reset_extraction_of_file(id);
            if !self.stop_running(id, StopIntent::Redownload) {
                self.redownload_idle(id);
            }
        }
    }

    /// Resets a file with no task to `Queued` from byte 0 and deletes its
    /// `.part` and finished files in the background. The scheduler skips the
    /// file until the delete is done, so the restart cannot race it.
    fn redownload_idle(&mut self, id: FileId) {
        if let Some(destination) = self.destination_of(id) {
            self.delete_in_background(destination, false);
        }
        let Some((_, file)) = self.find_file_mut(id) else {
            return;
        };
        file.status = apply(&file.status, &FileEvent::Reset).unwrap_or(FileStatus::Queued);
        file.bytes_done = 0;
        file.bytes_total = None;
        file.attempts = 0;
        file.last_error = None;
        file.link_replaced = false;
        self.file_updated(id);
    }

    /// Gives a file a new link (spec 6.2). Refusals leave everything as it was.
    ///
    /// The status stays, except that `Failed` becomes `Paused`. The bytes are
    /// kept only for the same file name and a known total (the engine then
    /// compares sizes on the next download, see `link_replaced`); otherwise
    /// they are cleared and the old `.part` is deleted in the background, so
    /// the scheduler cannot race the delete. A link that could not be read
    /// has nothing on disk under its placeholder name, so no delete is queued
    /// for it.
    fn replace_link(
        &mut self,
        id: FileId,
        link: crate::links::ParsedLink,
    ) -> Result<(), LinkEditError> {
        let (game, file) = self.find_file(id).ok_or(LinkEditError::NotFound)?;
        if self.pending_game_removal.contains(&game.id) {
            return Err(LinkEditError::NotFound);
        }
        if self.is_moving(game.id) {
            return Err(LinkEditError::Moving);
        }
        if file.status.is_active() || self.running.contains_key(&id) {
            return Err(LinkEditError::Busy);
        }
        if file.status == FileStatus::Done {
            return Err(LinkEditError::NotReplaceable);
        }
        let taken: bool = self
            .games
            .iter()
            .flat_map(|game| game.files.iter())
            .any(|other| other.id != id && other.link.file_id() == link.file_id());
        if taken {
            return Err(LinkEditError::DuplicateLink);
        }
        let new_name: String = link.filename().to_lowercase();
        let clash: bool = game
            .files
            .iter()
            .any(|other| other.id != id && other.link.filename().to_lowercase() == new_name);
        if clash {
            return Err(LinkEditError::DuplicateFilename);
        }

        let game_id: GameId = game.id;
        let unreadable: bool = is_unreadable_link(&file.link);
        let same_name: bool = !unreadable && file.link.filename() == link.filename();
        // The file's own link again: only the error and a failed status change.
        let same_link: bool = same_name && file.link.file_id() == link.file_id();
        let keep_bytes: bool = same_name && file.bytes_total.is_some();
        // Taken before the link changes: this is the old `.part`'s place.
        let old_destination: Option<Destination> = if same_link || keep_bytes || unreadable {
            None
        } else {
            self.destination_of(id)
        };

        let Some((_, file)) = self.find_file_mut(id) else {
            return Err(LinkEditError::NotFound);
        };
        if !same_link {
            file.link = link;
            if keep_bytes {
                file.link_replaced = true;
            } else {
                file.bytes_done = 0;
                file.bytes_total = None;
                file.link_replaced = false;
            }
        }
        if matches!(file.status, FileStatus::Failed(_)) {
            file.status = FileStatus::Paused;
        }
        file.attempts = 0;
        file.last_error = None;
        if let Some(destination) = old_destination {
            self.delete_in_background(destination, true);
        }
        self.file_updated(id);
        if let Some(game) = self.games.iter().find(|game| game.id == game_id) {
            self.emit(QueueEvent::GameChanged(game_view(
                game,
                self.moving.as_ref(),
            )));
        }
        Ok(())
    }

    /// The links of `links` that `game` does not hold yet, and how many it
    /// held already (those are skipped). Shared by `add_links` and
    /// `edit_files`, so both apply the same rules. Changes nothing.
    ///
    /// A link held by another game, or listed twice, is a
    /// [`LinkClash::DuplicateLink`]. A new link whose file name (compared
    /// without regard to case) matches a file the game keeps, or another new
    /// link, is a [`LinkClash::DuplicateFilename`]. The files in `removed`
    /// do not keep their names.
    fn new_links(
        &self,
        game: &Game,
        links: Vec<crate::links::ParsedLink>,
        removed: &HashSet<FileId>,
    ) -> Result<(Vec<crate::links::ParsedLink>, usize), LinkClash> {
        let own: HashSet<&str> = game.files.iter().map(|file| file.link.file_id()).collect();
        let elsewhere: HashSet<&str> = self
            .games
            .iter()
            .filter(|other| other.id != game.id)
            .flat_map(|other| other.files.iter())
            .map(|file| file.link.file_id())
            .collect();
        let mut seen: HashSet<&str> = HashSet::new();
        for link in &links {
            let file_id: &str = link.file_id();
            if elsewhere.contains(file_id) || !seen.insert(file_id) {
                return Err(LinkClash::DuplicateLink);
            }
        }
        let total: usize = links.len();
        let fresh: Vec<crate::links::ParsedLink> = links
            .into_iter()
            .filter(|link| !own.contains(link.file_id()))
            .collect();
        let skipped: usize = total - fresh.len();
        let mut names: HashSet<String> = game
            .files
            .iter()
            .filter(|file| !removed.contains(&file.id))
            .map(|file| file.link.filename().to_lowercase())
            .collect();
        for link in &fresh {
            if !names.insert(link.filename().to_lowercase()) {
                return Err(LinkClash::DuplicateFilename);
            }
        }
        Ok((fresh, skipped))
    }

    /// Adds links to a game (spec 6.3). Refusals leave everything as it was.
    ///
    /// Links already in the game are skipped. A link in another game, or
    /// listed twice, refuses the whole call. The new files start `Paused`
    /// after the existing ones, and the game's extraction is reset as for a
    /// file removal. Exactly one `GameChanged` goes out.
    fn add_links(
        &mut self,
        game_id: GameId,
        links: Vec<crate::links::ParsedLink>,
    ) -> Result<AddedLinks, AddLinksError> {
        let game = self
            .games
            .iter()
            .find(|game| game.id == game_id)
            .ok_or(AddLinksError::GameNotFound)?;
        // A game added from disk never gets downloads: its folder is the
        // user's own install and is never written.
        if matches!(game.origin, Some(Origin::Local)) {
            return Err(AddLinksError::LocalGame);
        }
        // A marked game never regains files.
        if self.pending_game_removal.contains(&game_id) {
            return Err(AddLinksError::GameNotFound);
        }
        // Nothing may write to the folder while it moves.
        if self.is_moving(game_id) {
            return Err(AddLinksError::Moving);
        }
        if links.is_empty() {
            return Err(AddLinksError::NoLinks);
        }
        let (fresh, skipped) = self
            .new_links(game, links, &HashSet::new())
            .map_err(|clash| match clash {
                LinkClash::DuplicateLink => AddLinksError::DuplicateLink,
                LinkClash::DuplicateFilename => AddLinksError::DuplicateFilename,
            })?;
        if fresh.is_empty() {
            return Ok(AddedLinks {
                added: Vec::new(),
                skipped,
            });
        }

        let Some(game) = self.games.iter_mut().find(|game| game.id == game_id) else {
            return Err(AddLinksError::GameNotFound);
        };
        // Resetting an extraction that is already `NotStarted` emits nothing.
        let reset_emits: bool = game.extraction != Extraction::NotStarted;
        let fresh_ids: HashSet<String> = fresh
            .iter()
            .map(|link| link.file_id().to_string())
            .collect();
        let added: Vec<FileId> = fresh
            .into_iter()
            .map(|link| {
                let id: FileId = FileId::new();
                game.files.push(File {
                    id,
                    link,
                    status: FileStatus::Paused,
                    bytes_done: 0,
                    bytes_total: None,
                    attempts: 0,
                    last_error: None,
                    link_replaced: false,
                });
                id
            })
            .collect();
        // A link that is now a file is no longer left out.
        game.left_out
            .retain(|link| !fresh_ids.contains(link.file_id()));
        self.dirty = true;
        // After the append, so the event the reset sends already carries the new files.
        self.extraction_after_links_added(game_id);
        if !reset_emits && let Some(game) = self.games.iter().find(|game| game.id == game_id) {
            self.emit(QueueEvent::GameChanged(game_view(
                game,
                self.moving.as_ref(),
            )));
        }
        Ok(AddedLinks { added, skipped })
    }

    fn remove(&mut self, target: Target, delete_files: bool) {
        match target {
            Target::File(id) => self.remove_files(vec![id], delete_files),
            Target::Game(game_id) => self.remove_games(vec![game_id], delete_files),
            Target::All => {
                let all: Vec<GameId> = self.games.iter().map(|game| game.id).collect();
                self.remove_games(all, delete_files);
            }
        }
    }

    /// Removes whole games, with their unpacked output if `delete_files`.
    /// `games` must not repeat an id. A game whose folder is moving stays.
    fn remove_games(&mut self, games: Vec<GameId>, delete_files: bool) {
        let games: Vec<GameId> = self.without_moving_game(games, "remove");
        self.extractions_before_game_removal(&games, delete_files);
        self.pending_game_removal.extend(games.iter().copied());
        for &game_id in &games {
            for id in self.file_ids(Target::Game(game_id)) {
                if !self.stop_running(id, StopIntent::Remove { delete_files }) {
                    self.remove_idle(id, delete_files);
                }
            }
        }
        self.finish_game_removals();
    }

    /// Removes files from their games. `ids` must exist and not repeat.
    ///
    /// A game that loses every file goes too: it is marked in the same step,
    /// before any task is told to stop, so no later message can give it new
    /// files, and [`Manager::finish_game_removals`] drops it once its tasks
    /// and its extraction have stopped. A file whose task is already stopping
    /// for a removal counts as removed. The unpacked output is never deleted.
    /// Files of a game whose folder is moving stay.
    fn remove_files(&mut self, ids: Vec<FileId>, delete_files: bool) {
        let ids: Vec<FileId> = self.without_moving_files(ids, "remove");
        let wanted: HashSet<FileId> = ids.iter().copied().collect();
        let mut touched: Vec<GameId> = Vec::new();
        for game in &self.games {
            if !game.files.iter().any(|file| wanted.contains(&file.id)) {
                continue;
            }
            touched.push(game.id);
            let covers_every_file: bool = game.files.iter().all(|file| {
                wanted.contains(&file.id)
                    || matches!(
                        self.running.get(&file.id).and_then(|running| running.stop),
                        Some(StopIntent::Remove { .. })
                    )
            });
            if covers_every_file {
                self.pending_game_removal.insert(game.id);
            }
        }
        self.extractions_before_file_removal(&touched);
        for &id in &ids {
            if !self.stop_running(id, StopIntent::Remove { delete_files }) {
                self.remove_idle(id, delete_files);
            }
        }
        self.finish_game_removals();
    }

    /// Takes a file with no task out of its game. If asked, its files are
    /// deleted in the background.
    fn remove_idle(&mut self, id: FileId, delete_files: bool) {
        if delete_files && let Some(destination) = self.destination_of(id) {
            self.delete_in_background(destination, false);
        }
        let mut changed: Option<GameId> = None;
        for game in &mut self.games {
            let before: usize = game.files.len();
            game.files.retain(|file| file.id != id);
            if game.files.len() != before {
                changed = Some(game.id);
            }
        }
        let Some(game_id) = changed else {
            return;
        };
        self.dirty = true;
        self.emit(QueueEvent::FileRemoved(id));
        // The release label comes from the files, so it may have changed. A game
        // that is about to be removed needs no update.
        if !self.pending_game_removal.contains(&game_id)
            && let Some(game) = self.games.iter().find(|game| game.id == game_id)
        {
            self.emit(QueueEvent::GameChanged(game_view(
                game,
                self.moving.as_ref(),
            )));
        }
    }

    /// Removes games marked for removal whose files are all gone.
    fn finish_game_removals(&mut self) {
        let removable: Vec<GameId> = self
            .games
            .iter()
            .filter(|game| {
                self.pending_game_removal.contains(&game.id)
                    && game.files.is_empty()
                    && !self.extracting.contains_key(&game.id)
            })
            .map(|game| game.id)
            .collect();
        for id in removable {
            self.games.retain(|game| game.id != id);
            self.pending_game_removal.remove(&id);
            self.dirty = true;
            self.emit(QueueEvent::GameRemoved(id));
        }
        // Forget ids of games that never existed.
        let known: HashSet<GameId> = self.games.iter().map(|game| game.id).collect();
        self.pending_game_removal.retain(|id| known.contains(id));
    }

    /// Sets the limit (clamped, kept in memory only) and stops the running
    /// files over the new limit. Raising the limit needs nothing here: the
    /// scheduler fills the free slots.
    fn set_max_concurrent(&mut self, requested: usize) {
        self.max_concurrent = requested.clamp(MIN_CONCURRENT, MAX_CONCURRENT);

        let stopping: HashSet<FileId> = self
            .running
            .iter()
            .filter(|(_, running)| running.stop.is_some())
            .map(|(id, _)| *id)
            .collect();
        for id in pick_to_stop(&self.games, &stopping, self.max_concurrent) {
            self.stop_running(id, StopIntent::Requeue);
        }
    }

    /// Turns a game's scheduling on or off and tells the listeners. The file
    /// moves that follow are the window sweep's job. Ignored while the game's
    /// folder moves.
    fn set_game_scheduled(&mut self, game_id: GameId, scheduled: bool) {
        if self.is_moving(game_id) {
            tracing::info!("schedule switch ignored: the game's folder is being moved");
            return;
        }
        let Some(game) = self.games.iter_mut().find(|game| game.id == game_id) else {
            return;
        };
        if game.scheduled == scheduled {
            return;
        }
        game.scheduled = scheduled;
        let view: GameView = game_view(game, self.moving.as_ref());
        self.dirty = true;
        self.emit(QueueEvent::GameChanged(view));
    }

    /// The one place the download window's rules are applied (see
    /// [`pick_window_changes`]). It reads the clock every time, so it
    /// corrects itself after the computer sleeps. Does nothing while shutting
    /// down: shutdown decides what happens to each file.
    fn apply_schedule(&mut self) {
        if self.shutting_down {
            return;
        }
        let window_open: bool = self.window.is_open(self.clock.now());
        let stopping: HashSet<FileId> = self
            .running
            .iter()
            .filter(|(_, running)| running.stop.is_some())
            .map(|(id, _)| *id)
            .collect();
        for (id, action) in pick_window_changes(&self.games, &self.window, window_open, &stopping) {
            match action {
                WindowAction::Queue => {
                    self.change_status(id, &FileEvent::WindowOpened);
                }
                WindowAction::Pause => {
                    self.change_status(id, &FileEvent::Paused);
                }
                WindowAction::Wait => {
                    self.change_status(id, &FileEvent::WindowClosed);
                }
                WindowAction::Defer => {
                    self.stop_running(id, StopIntent::Defer);
                }
            }
        }
    }

    fn snapshot(&self) -> QueueSnapshot {
        QueueSnapshot {
            games: self
                .games
                .iter()
                .map(|game| game_view(game, self.moving.as_ref()))
                .collect(),
            max_concurrent: self.max_concurrent,
            resolver_waiting: self.resolver_waiting,
        }
    }

    // ----- shutdown -----

    /// Stops everything. The loop ends once every task has stopped.
    ///
    /// Files of unscheduled games are paused. In a scheduled game a running
    /// file is deferred (it ends as `WaitingForSchedule`) and a queued or
    /// waiting file becomes (or stays) `WaitingForSchedule`, so the file is saved as waiting and
    /// starts by itself in the next window (the opt-in exception to FR-23).
    ///
    /// Before anything is paused, the running and queued files of unscheduled
    /// games are remembered in `interrupted`, for the update resume note,
    /// together with the files a running move would have started again. The
    /// move is cancelled; the loop waits for it to clean up.
    fn begin_shutdown(&mut self, reply: Option<oneshot::Sender<Result<Vec<FileId>, QueueError>>>) {
        self.shutdown_replies.extend(reply);
        if self.shutting_down {
            return;
        }
        self.shutting_down = true;
        self.interrupted = self.unscheduled_running_or_queued();
        self.stop_move_for_shutdown();
        self.cancel_all_extractions();
        for id in self.file_ids(Target::All) {
            let scheduled: bool = self.find_file(id).is_some_and(|(game, _)| game.scheduled);
            if scheduled {
                if !self.stop_running(id, StopIntent::Defer) {
                    // A queued file waits for the next window too; paused,
                    // failed and done files ignore the event.
                    self.change_status(id, &FileEvent::WindowClosed);
                }
                continue;
            }
            if !self.stop_running(id, StopIntent::Pause) {
                self.change_status(id, &FileEvent::Paused);
            }
        }
    }

    /// Saves for the last time and answers every `Shutdown`, with an error if
    /// the save failed.
    async fn finish_shutdown(&mut self) {
        let result: Result<Vec<FileId>, QueueError> = if self.save().await {
            Ok(self.interrupted.clone())
        } else {
            Err(QueueError::SaveFailed)
        };
        for reply in self.shutdown_replies.drain(..) {
            let _ = reply.send(result.clone());
        }
    }

    /// The files of unscheduled games that are running or `Queued` right now.
    fn unscheduled_running_or_queued(&self) -> Vec<FileId> {
        self.games
            .iter()
            .filter(|game| !game.scheduled)
            .flat_map(|game| game.files.iter())
            .filter(|file| file.status.is_active() || file.status == FileStatus::Queued)
            .map(|file| file.id)
            .collect()
    }

    // ----- stopping and finishing downloads -----

    /// Cancels a running file's task and records why. Returns false if the
    /// file has no task.
    ///
    /// If an intent is already recorded, the stronger one is kept
    /// (see [`StopIntent::or`]).
    fn stop_running(&mut self, id: FileId, intent: StopIntent) -> bool {
        let Some(running) = self.running.get_mut(&id) else {
            return false;
        };
        running.stop = Some(match running.stop {
            None => intent,
            Some(existing) => existing.or(intent),
        });
        running.cancel.cancel();
        true
    }

    fn handle_finished(&mut self, done: TaskFinished) {
        let id: FileId = done.file;
        let Some(running) = self.running.remove(&id) else {
            tracing::warn!("a download task reported twice");
            return;
        };
        let stop: Option<StopIntent> = running.stop;
        let last: Progress = *running.progress.borrow();
        self.copy_numbers(id, &last);
        let game_id: Option<GameId> = self.find_file(id).map(|(game, _)| game.id);
        let mut completed: Option<GameId> = None;
        match done.result {
            Ok(DownloadOutcome::Done { total, .. }) => {
                // A pause that came too late loses: the file is done.
                self.mark_done(id, total);
                if matches!(
                    stop,
                    Some(StopIntent::Remove { .. } | StopIntent::Redownload)
                ) {
                    self.after_stop(id, stop);
                } else {
                    completed = game_id;
                }
            }
            Ok(DownloadOutcome::Cancelled { bytes_done }) => {
                self.set_bytes_done(id, bytes_done);
                self.after_stop(id, stop);
            }
            Err(error) => match stop {
                Some(StopIntent::Remove { .. } | StopIntent::Redownload) => {
                    self.after_stop(id, stop);
                }
                _ => self.mark_failed(id, &error),
            },
        }
        self.finish_game_removals();
        if let Some(game) = completed {
            self.maybe_auto_extract(game);
        }
    }

    /// The new state of a file whose task stopped because of `stop`.
    fn after_stop(&mut self, id: FileId, stop: Option<StopIntent>) {
        match stop {
            Some(StopIntent::Remove { delete_files }) => self.remove_idle(id, delete_files),
            Some(StopIntent::Redownload) => self.redownload_idle(id),
            Some(StopIntent::Requeue) => {
                self.change_status(id, &FileEvent::Requeued);
            }
            Some(StopIntent::Defer) => {
                self.change_status(id, &FileEvent::WindowClosed);
            }
            // A move starts the file again once the folder has moved.
            Some(StopIntent::Pause | StopIntent::Move) => {
                self.change_status(id, &FileEvent::Paused);
            }
            None => {
                tracing::warn!("a download was cancelled without a reason; pausing the file");
                self.change_status(id, &FileEvent::Paused);
            }
        }
    }

    fn mark_done(&mut self, id: FileId, total: u64) {
        if let Some((_, file)) = self.find_file_mut(id) {
            file.bytes_done = total;
            file.bytes_total = Some(total);
            file.link_replaced = false;
        }
        self.change_status(id, &FileEvent::Finished);
    }

    fn mark_failed(&mut self, id: FileId, error: &DownloadError) {
        let attempts: u32 = match error {
            DownloadError::RetriesExhausted { attempts, .. } => *attempts,
            _ => 1,
        };
        if let Some((_, file)) = self.find_file_mut(id) {
            file.attempts = attempts;
            file.last_error = Some(error.to_string());
        }
        let reason: FailReason = FailReason::from_error(error);
        self.change_status(id, &FileEvent::Failed(reason));
    }

    // ----- resolver waiting -----

    fn handle_worker_event(&mut self, event: WorkerEvent) {
        // A status follows the engine's phase only on the 250 ms tick. Catch
        // up first, so the click request meets a current status.
        self.poll_progress();
        let WorkerEvent::Waiting(file) = event;
        let previous: Option<FileId> = std::mem::replace(&mut self.resolver_waiting, file);
        if let Some(previous) = previous
            && Some(previous) != file
        {
            self.change_status(previous, &FileEvent::ResolverDone);
        }
        if let Some(file) = file {
            self.change_status(file, &FileEvent::ResolverWaiting);
        }
        self.emit(QueueEvent::ResolverWaiting(file));
    }

    /// The resolver worker task ended: end any click request it left behind.
    fn worker_gone(&mut self) {
        self.handle_worker_event(WorkerEvent::Waiting(None));
    }

    // ----- progress -----

    /// Copies each running file's progress into the state, updates statuses
    /// from the engine's phase, and publishes one batch of what changed.
    fn poll_progress(&mut self) {
        let ids: Vec<FileId> = self.running.keys().copied().collect();
        let mut batch: Vec<FileProgress> = Vec::new();
        for id in ids {
            let Some(running) = self.running.get_mut(&id) else {
                continue;
            };
            let current: Progress = *running.progress.borrow();
            if current == running.last_seen {
                continue;
            }
            running.last_seen = current;

            self.copy_numbers(id, &current);
            self.change_status(id, &FileEvent::PhaseChanged(current.phase));
            if self.resolver_waiting == Some(id) {
                // The engine's phase stays `Resolving` during a click.
                self.change_status(id, &FileEvent::ResolverWaiting);
            }
            batch.push(FileProgress {
                id,
                bytes_done: current.bytes_done,
                bytes_total: current.bytes_total,
                bytes_per_second: current.bytes_per_second,
                seconds_left: current.seconds_left,
            });
        }
        if !batch.is_empty() {
            self.emit(QueueEvent::Progress(batch));
        }
        self.poll_extract_progress();
    }

    /// Copies byte counts from a progress report into the file.
    fn copy_numbers(&mut self, id: FileId, progress: &Progress) {
        let Some((_, file)) = self.find_file_mut(id) else {
            return;
        };
        let total: Option<u64> = progress.bytes_total.or(file.bytes_total);
        if file.bytes_done != progress.bytes_done || file.bytes_total != total {
            file.bytes_done = progress.bytes_done;
            file.bytes_total = total;
            self.dirty = true;
        }
    }

    fn set_bytes_done(&mut self, id: FileId, bytes_done: u64) {
        if let Some((_, file)) = self.find_file_mut(id) {
            file.bytes_done = bytes_done;
        }
    }

    // ----- scheduling -----

    /// Starts queued files while there are free slots (and no click is awaited).
    ///
    /// A file whose finished file is being deleted in the background (after a
    /// redownload or a remove) is skipped until the delete is done, so a
    /// restart can never race the deletion of its own files. The files of a
    /// game whose folder is moving are skipped until the move is over.
    fn schedule(&mut self) {
        if self.shutting_down {
            return;
        }
        let mut picked: Vec<FileId> = pick_next(
            &self.games,
            self.running.len(),
            self.max_concurrent,
            self.resolver_waiting.is_some(),
            self.moving_game(),
        );
        picked.retain(|id| !self.is_being_deleted(*id));
        for id in picked {
            self.start_file(id);
        }
    }

    fn is_being_deleted(&self, id: FileId) -> bool {
        self.destination_of(id)
            .is_some_and(|destination| self.deleting.contains_key(&destination.final_path()))
    }

    /// Deletes a file's `.part` (and, unless `parts_only`, its finished file)
    /// on a detached task, so a slow disk never stalls the manager loop. The
    /// path is remembered until the task reports back (see
    /// [`Manager::delete_finished`]).
    fn delete_in_background(&mut self, destination: Destination, parts_only: bool) {
        let key: PathBuf = destination.final_path();
        *self.deleting.entry(key.clone()).or_insert(0) += 1;
        let done: mpsc::UnboundedSender<PathBuf> = self.deleted_sender.clone();
        tokio::spawn(async move {
            delete_downloaded_files(&destination, parts_only).await;
            // The manager only stops after every delete has reported.
            let _ = done.send(key);
        });
    }

    /// A background delete ended: the path may be scheduled again.
    fn delete_finished(&mut self, path: &PathBuf) {
        if let Some(count) = self.deleting.get_mut(path) {
            *count -= 1;
            if *count == 0 {
                self.deleting.remove(path);
            }
        }
    }

    /// Gives a queued file its slot (status `Resolving`, C1) and spawns its task.
    fn start_file(&mut self, id: FileId) {
        let Some(destination) = self.destination_of(id) else {
            return;
        };
        let Some((_, file)) = self.find_file(id) else {
            return;
        };
        let link = file.link.clone();
        let initial = Progress {
            bytes_done: file.bytes_done,
            bytes_total: file.bytes_total,
            ..Progress::default()
        };
        if !self.change_status(id, &FileEvent::Scheduled) {
            return;
        }

        let cancel = CancellationToken::new();
        let (progress_sender, progress) = watch::channel(initial);
        let handle: ResolverHandle = self.resolver.handle(id, cancel.clone());
        self.running.insert(
            id,
            Running {
                cancel: cancel.clone(),
                progress,
                last_seen: initial,
                stop: None,
            },
        );

        let fetcher: F = self.fetcher.clone();
        let policy: RetryPolicy = self.retry.clone();
        let finished: mpsc::UnboundedSender<TaskFinished> = self.finished_sender.clone();
        tokio::spawn(async move {
            let result = run_download(
                handle,
                fetcher,
                link,
                destination,
                policy,
                cancel,
                progress_sender,
            )
            .await;
            // The manager only stops after every task has reported.
            let _ = finished.send(TaskFinished { file: id, result });
        });
    }

    // ----- saving -----

    async fn save_if_dirty(&mut self) {
        if self.dirty {
            self.save().await;
        }
    }

    /// Writes `state.json`. The state is serialized here, and the blocking
    /// task owns its bytes. The state counts as saved only if the write worked.
    /// Returns whether it did.
    async fn save(&mut self) -> bool {
        let bytes: Vec<u8> = match encode_state(&self.games) {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::error!(%error, "could not encode the queue state");
                return false;
            }
        };
        let dir: PathBuf = self.state_dir.clone();
        let written = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            std::fs::create_dir_all(&dir)?;
            write_atomic(&dir.join(STATE_FILE), &bytes)
        })
        .await;
        match written {
            Ok(Ok(())) => {
                self.dirty = false;
                if let Some(counter) = &self.save_counter {
                    counter.fetch_add(1, Ordering::SeqCst);
                }
                true
            }
            Ok(Err(error)) => {
                tracing::error!(%error, "could not save the queue state");
                false
            }
            Err(error) => {
                tracing::error!(%error, "the save task failed");
                false
            }
        }
    }

    // ----- lookups and small helpers -----

    fn emit(&self, event: QueueEvent) {
        // `Err` only means nobody is listening.
        let _ = self.events.send(event);
    }

    /// The ids of the files a command applies to, in queue order.
    fn file_ids(&self, target: Target) -> Vec<FileId> {
        let all_files = self.games.iter().flat_map(|game| game.files.iter());
        match target {
            Target::File(id) => all_files
                .filter(|file| file.id == id)
                .map(|file| file.id)
                .collect(),
            Target::Game(game_id) => self
                .games
                .iter()
                .filter(|game| game.id == game_id)
                .flat_map(|game| game.files.iter())
                .map(|file| file.id)
                .collect(),
            Target::All => all_files.map(|file| file.id).collect(),
        }
    }

    fn find_file(&self, id: FileId) -> Option<(&Game, &File)> {
        self.games.iter().find_map(|game| {
            game.files
                .iter()
                .find(|file| file.id == id)
                .map(|file| (game, file))
        })
    }

    fn find_file_mut(&mut self, id: FileId) -> Option<(GameId, &mut File)> {
        for game in &mut self.games {
            let game_id: GameId = game.id;
            if let Some(file) = game.files.iter_mut().find(|file| file.id == id) {
                return Some((game_id, file));
            }
        }
        None
    }

    /// Where a file goes, with the total we already know.
    fn destination_of(&self, id: FileId) -> Option<Destination> {
        let (game, file) = self.find_file(id)?;
        Some(Destination {
            folder: game.folder.clone(),
            filename: file.link.filename().to_string(),
            known_total: file.bytes_total,
            restart_on_size_change: file.link_replaced,
        })
    }

    /// True (and a warning) if the file's saved link could not be read: such a
    /// file must never be started, retried or downloaded again.
    fn refuse_unreadable(&self, id: FileId, action: &str) -> bool {
        let unreadable: bool = self
            .find_file(id)
            .is_some_and(|(_, file)| is_unreadable_link(&file.link));
        if unreadable {
            tracing::warn!(action, "ignored: the file's saved link could not be read");
        }
        unreadable
    }

    /// Applies a state-machine event. Returns true if the status changed.
    fn change_status(&mut self, id: FileId, event: &FileEvent) -> bool {
        let Some((_, file)) = self.find_file_mut(id) else {
            return false;
        };
        let Some(next) = apply(&file.status, event) else {
            tracing::debug!(?event, status = ?file.status, "event ignored");
            return false;
        };
        if next == file.status {
            return false;
        }
        file.status = next;
        self.file_updated(id);
        true
    }

    /// A file changed: mark the state dirty and tell the listeners.
    fn file_updated(&mut self, id: FileId) {
        self.dirty = true;
        if let Some((game, file)) = self.find_file(id) {
            self.emit(QueueEvent::FileChanged(file_view(game.id, file)));
        }
    }
}

/// The body of a download task: adopt an existing final file, then download.
async fn run_download<F: HttpFetcher>(
    mut handle: ResolverHandle,
    fetcher: F,
    link: crate::links::ParsedLink,
    destination: Destination,
    policy: RetryPolicy,
    cancel: CancellationToken,
    progress: watch::Sender<Progress>,
) -> Result<DownloadOutcome, DownloadError> {
    let adopted: Option<u64> = adopt_final_file(&destination).await?;
    let result = download_file(
        &mut handle,
        &fetcher,
        &link,
        &destination,
        &policy,
        &cancel,
        &progress,
    )
    .await;
    if result.is_err()
        && let Some(length) = adopted
    {
        restore_final_file(&destination, length).await;
    }
    result
}

/// After a failed attempt on an adopted file: if the `.part` still has the
/// length the user's file had, nothing was added to it, so give it back its
/// own name. A `.part` that grew holds download progress and stays.
async fn restore_final_file(destination: &Destination, length: u64) {
    let final_path: PathBuf = destination.final_path();
    let part_path: PathBuf = destination.part_path();
    let unchanged: bool = matches!(
        tokio::fs::metadata(&part_path).await,
        Ok(metadata) if metadata.len() == length
    );
    if unchanged && let Err(error) = tokio::fs::rename(&part_path, &final_path).await {
        tracing::warn!(path = %final_path.display(), %error, "could not restore the file's name");
    }
}

/// C8: if the final file exists and its `.part` does not, rename it to
/// `.part`. The engine then asks the server for the bytes after it: a `416`
/// whose total matches verifies it, a shorter file resumes, a longer one is a
/// size mismatch. If both exist, the final file is left alone and the engine
/// reports `DestinationExists`.
///
/// Returns the length of the file that was renamed, if one was.
async fn adopt_final_file(destination: &Destination) -> Result<Option<u64>, DownloadError> {
    let final_path: PathBuf = destination.final_path();
    let part_path: PathBuf = destination.part_path();
    if tokio::fs::try_exists(&final_path).await? && !tokio::fs::try_exists(&part_path).await? {
        let length: u64 = tokio::fs::metadata(&final_path).await?.len();
        tokio::fs::rename(&final_path, &part_path).await?;
        return Ok(Some(length));
    }
    Ok(None)
}

/// Deletes the `.part` and, unless `parts_only`, the finished file. A missing
/// file is not an error.
async fn delete_downloaded_files(destination: &Destination, parts_only: bool) {
    let paths: Vec<PathBuf> = if parts_only {
        vec![destination.part_path()]
    } else {
        vec![destination.part_path(), destination.final_path()]
    };
    for path in paths {
        match tokio::fs::remove_file(&path).await {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "could not delete a file");
            }
        }
    }
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}

fn file_view(game_id: GameId, file: &File) -> FileView {
    FileView {
        id: file.id,
        game_id,
        filename: file.link.filename().to_string(),
        link_id: file.link.file_id().to_string(),
        status: file.status,
        bytes_done: file.bytes_done,
        bytes_total: file.bytes_total,
        attempts: file.attempts,
        last_error: file.last_error.clone(),
    }
}

/// The view of `game`. `moving` is the move in progress, if any: the view
/// shows it when it is this game's.
fn game_view(game: &Game, moving: Option<&Moving>) -> GameView {
    let bytes_done: u64 = game.files.iter().map(|file| file.bytes_done).sum();
    let totals: Option<Vec<u64>> = game.files.iter().map(|file| file.bytes_total).collect();
    GameView {
        id: game.id,
        name: game.name.clone(),
        folder: game.folder.clone(),
        created_at: game.created_at,
        status: game_status(&game.files),
        bytes_done,
        bytes_total: totals.map(|totals| totals.iter().sum()),
        origin: game.origin.clone(),
        release: batch_release(game.files.iter().map(|file| file.link.filename())),
        scheduled: game.scheduled,
        extraction: game.extraction.clone(),
        delete_archives: game.delete_archives,
        delete_mode: game.delete_mode,
        file_groups: file_groups(game),
        files: game
            .files
            .iter()
            .map(|file| file_view(game.id, file))
            .collect(),
        moving: moving.and_then(|moving| moving.view_of(game.id)),
        left_out: game
            .left_out
            .iter()
            .map(|link| LeftOutView {
                link: link.url().to_string(),
                link_id: link.file_id().to_string(),
                filename: link.filename().to_string(),
            })
            .collect(),
        left_out_groups: left_out_groups(game),
    }
}

/// Folds the game's files into the real files they are pieces of. Every file
/// lands in exactly one group.
fn file_groups(game: &Game) -> Vec<FileGroupView> {
    let names: Vec<&str> = game.files.iter().map(|file| file.link.filename()).collect();
    group_files(&names)
        .into_iter()
        .map(|group| FileGroupView {
            name: group.name,
            kind: group.kind,
            file_ids: group
                .members
                .iter()
                .map(|&index| game.files[index].id)
                .collect(),
        })
        .collect()
}

/// Folds the game's left-out links into the real files they are pieces of.
/// Every left-out link lands in exactly one group.
fn left_out_groups(game: &Game) -> Vec<LeftOutGroupView> {
    let names: Vec<&str> = game.left_out.iter().map(|link| link.filename()).collect();
    group_files(&names)
        .into_iter()
        .map(|group| LeftOutGroupView {
            name: group.name,
            kind: group.kind,
            links: group
                .members
                .iter()
                .map(|&index| game.left_out[index].url().to_string())
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    //! Deterministic tests of the manager's rules. They call the handlers
    //! directly, so no scheduling luck decides the order of events.

    use super::*;
    use crate::download::{FetchRequest, FetchResponse, Phase};
    use crate::error::ResolveError;
    use crate::links::{ParsedLink, parse_link};
    use crate::queue::worker::spawn_resolver_worker;
    use crate::resolve::{LinkResolver, Resolved};
    use crate::window::SystemClock;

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

    /// A manager holding one running file, and what a test needs to poke it.
    struct Fixture {
        manager: Manager<NoFetcher>,
        id: FileId,
        progress: watch::Sender<Progress>,
        _deleted: mpsc::UnboundedReceiver<PathBuf>,
    }

    impl Fixture {
        fn status(&self) -> FileStatus {
            self.manager
                .find_file(self.id)
                .map(|(_, file)| file.status)
                .unwrap()
        }

        fn file(&self) -> &File {
            self.manager
                .find_file(self.id)
                .map(|(_, file)| file)
                .unwrap()
        }

        fn finish(&mut self, result: Result<DownloadOutcome, DownloadError>) {
            let done = TaskFinished {
                file: self.id,
                result,
            };
            self.manager.handle_finished(done);
        }
    }

    fn done_outcome() -> Result<DownloadOutcome, DownloadError> {
        Ok(DownloadOutcome::Done {
            path: PathBuf::from("/nonexistent/fitgal-test/a.rar"),
            total: 10,
        })
    }

    #[test]
    fn game_view_carries_extraction_and_delete_flag() {
        let mut game = crate::queue::test_support::game(Vec::new());
        game.extraction = Extraction::Extracting { percent: 42 };
        game.delete_archives = true;

        let view = game_view(&game, None);

        assert_eq!(view.extraction, Extraction::Extracting { percent: 42 });
        assert!(view.delete_archives);
    }

    #[test]
    fn game_view_carries_delete_mode() {
        let mut game = crate::queue::test_support::game(Vec::new());
        assert_eq!(game_view(&game, None).delete_mode, DeleteMode::AfterAll);

        game.delete_mode = DeleteMode::AfterEachSet;

        assert_eq!(game_view(&game, None).delete_mode, DeleteMode::AfterEachSet);
    }

    #[test]
    fn game_view_groups_every_file_once_in_list_order() {
        use crate::repack::FileKind;

        let names = [
            "opt.bin",
            "G_--_fitgirl-repacks.site_--_.part01.rar",
            "G_--_fitgirl-repacks.site_--_.part02.rar",
        ];
        let files: Vec<File> = names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let mut file = crate::queue::test_support::file(FileStatus::Paused);
                file.link =
                    parse_link(&format!("https://fuckingfast.co/id{index}abc#{name}")).unwrap();
                file
            })
            .collect();
        let ids: Vec<FileId> = files.iter().map(|file| file.id).collect();
        let game = crate::queue::test_support::game(files);

        let groups = game_view(&game, None).file_groups;

        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].name, "opt.bin");
        assert_eq!(groups[0].file_ids, vec![ids[0]]);
        assert_eq!(groups[1].kind, FileKind::Main);
        assert_eq!(groups[1].file_ids, vec![ids[1], ids[2]]);
    }

    /// One file with this status, whose task has `stop` recorded and whose
    /// progress was last seen as `last_seen`.
    fn fixture(status: FileStatus, stop: Option<StopIntent>, last_seen: Progress) -> Fixture {
        let file = File {
            id: FileId::new(),
            link: parse_link("https://fuckingfast.co/idarar#a.rar").unwrap(),
            status,
            bytes_done: 0,
            bytes_total: Some(10),
            attempts: 0,
            last_error: None,
            link_replaced: false,
        };
        let id: FileId = file.id;
        let game = Game {
            id: GameId::new(),
            name: "Some Game".to_string(),
            folder: PathBuf::from("/nonexistent/fitgal-test"),
            created_at: 0,
            origin: None,
            scheduled: false,
            extraction: Extraction::NotStarted,
            delete_archives: false,
            delete_mode: DeleteMode::default(),
            files: vec![file],
            left_out: Vec::new(),
        };
        let (event_sender, _worker_events) = mpsc::unbounded_channel();
        let (resolver, _worker) = spawn_resolver_worker(NoResolver, event_sender);
        let (progress, receiver) = watch::channel(last_seen);
        let (deleted_sender, deleted) = mpsc::unbounded_channel();
        let (finished_sender, _finished) = mpsc::unbounded_channel();
        let mut running = HashMap::new();
        running.insert(
            id,
            Running {
                cancel: CancellationToken::new(),
                progress: receiver,
                last_seen,
                stop,
            },
        );
        let manager = Manager {
            games: vec![game],
            max_concurrent: 3,
            state_dir: PathBuf::new(),
            fetcher: NoFetcher,
            retry: RetryPolicy::default(),
            resolver,
            running,
            resolver_waiting: None,
            pending_game_removal: HashSet::new(),
            events: broadcast::channel(16).0,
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
            extractor: Arc::new(crate::extract::fake::FakeExtractor::new()),
            extracting: HashMap::new(),
            extract_finished_sender: mpsc::unbounded_channel().0,
            next_extract_run: 0,
            auto_extract: false,
            extract_target: ExtractTarget::Subfolder,
            moving: None,
            old_copy_deletes: 0,
            move_finished_sender: mpsc::unbounded_channel().0,
            mover: Arc::new(crate::relocate::move_tree),
        };
        Fixture {
            manager,
            id,
            progress,
            _deleted: deleted,
        }
    }

    fn downloading(stop: Option<StopIntent>) -> Fixture {
        fixture(FileStatus::Downloading, stop, Progress::default())
    }

    fn phase(phase: Phase) -> Progress {
        Progress {
            phase,
            ..Progress::default()
        }
    }

    #[tokio::test]
    async fn done_beats_a_late_pause() {
        let mut f = downloading(Some(StopIntent::Pause));

        f.finish(done_outcome());

        assert_eq!(f.status(), FileStatus::Done);
        assert_eq!(f.file().bytes_done, 10);
    }

    #[tokio::test]
    async fn a_replaced_file_takes_bytes_done_going_down_from_the_engine() {
        let mut f = downloading(None);
        f.manager.games[0].files[0].link_replaced = true;
        f.manager.games[0].files[0].bytes_done = 40;

        f.progress.send_replace(Progress {
            bytes_done: 0,
            bytes_total: Some(20),
            phase: Phase::Downloading,
            ..Progress::default()
        });
        f.manager.poll_progress();

        assert_eq!(f.file().bytes_done, 0);
        assert_eq!(f.file().bytes_total, Some(20));
        assert!(
            f.file().link_replaced,
            "the flag stays until the file is done"
        );
    }

    #[tokio::test]
    async fn done_clears_the_replaced_flag() {
        let mut f = downloading(None);
        f.manager.games[0].files[0].link_replaced = true;

        f.finish(done_outcome());

        assert_eq!(f.status(), FileStatus::Done);
        assert!(!f.file().link_replaced);
    }

    #[tokio::test]
    async fn done_beats_a_late_requeue() {
        let mut f = downloading(Some(StopIntent::Requeue));

        f.finish(done_outcome());

        assert_eq!(f.status(), FileStatus::Done);
    }

    #[tokio::test]
    async fn done_beats_a_late_defer() {
        let mut f = downloading(Some(StopIntent::Defer));

        f.finish(done_outcome());

        assert_eq!(f.status(), FileStatus::Done);
    }

    #[tokio::test]
    async fn a_deferred_download_that_stops_ends_waiting_for_the_schedule_with_its_bytes() {
        let mut f = downloading(Some(StopIntent::Defer));

        f.finish(Ok(DownloadOutcome::Cancelled { bytes_done: 40 }));

        assert_eq!(f.status(), FileStatus::WaitingForSchedule);
        assert_eq!(f.file().bytes_done, 40);
        assert!(f.manager.running.is_empty());
    }

    #[tokio::test]
    async fn a_pause_beats_a_defer_in_either_order() {
        let mut pause_first = downloading(None);
        pause_first
            .manager
            .stop_running(pause_first.id, StopIntent::Pause);
        pause_first
            .manager
            .stop_running(pause_first.id, StopIntent::Defer);
        assert_eq!(
            pause_first.manager.running[&pause_first.id].stop,
            Some(StopIntent::Pause)
        );

        let mut defer_first = downloading(None);
        defer_first
            .manager
            .stop_running(defer_first.id, StopIntent::Defer);
        defer_first
            .manager
            .stop_running(defer_first.id, StopIntent::Pause);
        assert_eq!(
            defer_first.manager.running[&defer_first.id].stop,
            Some(StopIntent::Pause)
        );
    }

    #[tokio::test]
    async fn a_defer_beats_a_requeue_and_loses_to_remove_and_redownload() {
        assert_eq!(StopIntent::Requeue.or(StopIntent::Defer), StopIntent::Defer);
        assert_eq!(StopIntent::Defer.or(StopIntent::Requeue), StopIntent::Defer);
        assert_eq!(
            StopIntent::Defer.or(StopIntent::Redownload),
            StopIntent::Redownload
        );
        assert_eq!(
            StopIntent::Redownload.or(StopIntent::Remove {
                delete_files: false
            }),
            StopIntent::Remove {
                delete_files: false
            }
        );
    }

    #[tokio::test]
    async fn the_window_sweep_does_not_stop_a_verifying_file() {
        let mut f = fixture(FileStatus::Verifying, None, Progress::default());
        f.manager.games[0].scheduled = true;
        f.manager.window = Schedule {
            enabled: true,
            start_minute: 0,
            end_minute: 0,
            days: [true; 7],
        };

        f.manager.apply_schedule();

        assert_eq!(f.manager.running[&f.id].stop, None);
        assert!(!f.manager.running[&f.id].cancel.is_cancelled());
    }

    #[tokio::test]
    async fn the_window_sweep_defers_a_downloading_file_when_the_window_is_closed() {
        let mut f = downloading(None);
        f.manager.games[0].scheduled = true;
        f.manager.window = Schedule {
            enabled: true,
            start_minute: 0,
            end_minute: 0,
            days: [true; 7],
        };

        f.manager.apply_schedule();

        assert_eq!(f.manager.running[&f.id].stop, Some(StopIntent::Defer));
        assert!(f.manager.running[&f.id].cancel.is_cancelled());
    }

    #[tokio::test]
    async fn done_with_a_redownload_intent_starts_over_and_deletes_once() {
        let mut f = downloading(Some(StopIntent::Redownload));

        f.finish(done_outcome());

        assert_eq!(f.status(), FileStatus::Queued);
        assert_eq!(f.file().bytes_done, 0);
        assert_eq!(
            f.manager.deleting.values().copied().collect::<Vec<_>>(),
            [1]
        );
    }

    #[tokio::test]
    async fn double_redownload_on_a_running_file_deletes_once_and_restarts_once() {
        let mut f = downloading(None);

        f.manager.redownload(Target::File(f.id));
        f.manager.redownload(Target::File(f.id));
        assert_eq!(f.manager.running[&f.id].stop, Some(StopIntent::Redownload));
        assert!(f.manager.running[&f.id].cancel.is_cancelled());
        f.finish(Ok(DownloadOutcome::Cancelled { bytes_done: 40 }));

        assert_eq!(f.status(), FileStatus::Queued);
        assert_eq!(f.file().bytes_done, 0);
        assert_eq!(f.file().bytes_total, None);
        assert!(f.manager.running.is_empty());
        assert_eq!(
            f.manager.deleting.values().copied().collect::<Vec<_>>(),
            [1]
        );
    }

    #[tokio::test]
    async fn start_after_pause_on_a_running_file_turns_the_pause_into_a_requeue() {
        let mut f = downloading(None);

        f.manager.pause(Target::All);
        f.manager.start(Target::All);
        assert_eq!(f.manager.running[&f.id].stop, Some(StopIntent::Requeue));
        f.finish(Ok(DownloadOutcome::Cancelled { bytes_done: 40 }));

        assert_eq!(f.status(), FileStatus::Queued);
    }

    #[tokio::test]
    async fn a_file_being_redownloaded_is_not_scheduled_until_its_files_are_deleted() {
        let mut f = downloading(Some(StopIntent::Redownload));
        f.finish(Ok(DownloadOutcome::Cancelled { bytes_done: 40 }));
        assert_eq!(f.status(), FileStatus::Queued);

        f.manager.schedule();
        assert!(
            f.manager.running.is_empty(),
            "the delete is still in flight"
        );

        let path: PathBuf = f.manager.destination_of(f.id).unwrap().final_path();
        f.manager.delete_finished(&path);
        f.manager.schedule();
        assert!(f.manager.running.contains_key(&f.id));
    }

    #[tokio::test]
    async fn commands_other_than_snapshot_and_shutdown_are_ignored_while_shutting_down() {
        let mut f = fixture(FileStatus::Paused, None, Progress::default());
        f.manager.running.clear();
        f.manager.shutting_down = true;

        f.manager.handle_command(Command::Start(Target::All)).await;
        assert_eq!(f.status(), FileStatus::Paused);

        let (reply, answer) = oneshot::channel();
        let link = parse_link("https://fuckingfast.co/idbrar#b.rar").unwrap();
        let add = Command::AddGame {
            name: "Other".to_string(),
            folder: PathBuf::from("/nonexistent/other"),
            links: vec![link],
            origin: Origin::Pasted,
            left_out: Vec::new(),
            reply,
        };
        f.manager.handle_command(add).await;
        assert!(answer.await.is_err(), "the caller sees Stopped");

        let (reply, answer) = oneshot::channel();
        f.manager.handle_command(Command::Snapshot(reply)).await;
        assert!(answer.await.is_ok());
    }

    #[tokio::test]
    async fn a_click_request_reaches_a_file_whose_status_is_stale() {
        // The engine is already resolving again after a retry, but the 250 ms
        // tick has not copied that into the status yet.
        let stale = phase(Phase::Retrying { attempt: 2 });
        let mut f = fixture(FileStatus::Retrying { attempt: 2 }, None, stale);
        f.progress.send_replace(phase(Phase::Resolving));

        f.manager
            .handle_worker_event(WorkerEvent::Waiting(Some(f.id)));

        assert_eq!(f.status(), FileStatus::WaitingForUser);
        assert_eq!(f.manager.resolver_waiting, Some(f.id));
    }

    #[tokio::test]
    async fn the_progress_poll_keeps_a_waiting_file_waiting() {
        let stale = phase(Phase::Retrying { attempt: 2 });
        let mut f = fixture(FileStatus::Retrying { attempt: 2 }, None, stale);
        f.manager.resolver_waiting = Some(f.id);
        f.progress.send_replace(phase(Phase::Resolving));

        f.manager.poll_progress();

        assert_eq!(f.status(), FileStatus::WaitingForUser);
    }

    #[tokio::test]
    async fn a_cleared_click_request_does_not_lose_a_later_phase() {
        let seen = phase(Phase::Resolving);
        let mut f = fixture(FileStatus::WaitingForUser, None, seen);
        f.manager.resolver_waiting = Some(f.id);
        f.progress.send_replace(phase(Phase::Downloading));

        f.manager.handle_worker_event(WorkerEvent::Waiting(None));

        assert_eq!(f.status(), FileStatus::Downloading);
        assert_eq!(f.manager.resolver_waiting, None);
    }

    #[tokio::test]
    async fn a_dead_worker_clears_the_click_request() {
        let seen = phase(Phase::Resolving);
        let mut f = fixture(FileStatus::WaitingForUser, None, seen);
        f.manager.resolver_waiting = Some(f.id);

        f.manager.worker_gone();

        assert_eq!(f.manager.resolver_waiting, None);
        assert_ne!(f.status(), FileStatus::WaitingForUser);
    }
}
