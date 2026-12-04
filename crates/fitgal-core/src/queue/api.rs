//! The queue's public surface: what you can ask it, what it tells you, and
//! the [`QueueHandle`] you ask through.
//!
//! The queue itself runs as one task (see `manager.rs`). Other code never
//! touches its data: it sends a [`Command`] through a channel and listens to
//! [`QueueEvent`]s on a broadcast channel. [`QueueHandle`] wraps both.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::{broadcast, mpsc, oneshot};

use super::state::GameStatus;
use super::worker::{ResolverClient, WorkerEvent};
use super::{FileId, FileStatus, GameId, Origin};
use crate::download::RetryPolicy;
use crate::extract::{DeleteMode, ExtractTarget, Extraction, Extractor, Password};
use crate::links::ParsedLink;
use crate::repack::FileKind;
use crate::window::{Clock, Schedule};

/// What a command applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    /// One file.
    File(FileId),
    /// Every file of one game.
    Game(GameId),
    /// Every file of every game.
    All,
}

/// What a bulk command does to each target. Each variant runs the same code
/// as the matching single command ([`Command::Start`], [`Command::Pause`],
/// [`Command::Retry`], [`Command::Remove`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BulkAction {
    /// Resume paused files. On games, `Failed` files are retried too.
    Start,
    /// Stop files; running ones stop within a moment and keep their `.part` files.
    Pause,
    /// `Failed` to `Queued`.
    Retry,
    /// Take the targets out of the queue.
    Remove {
        /// Also delete the `.part` and finished files from the disk.
        delete_files: bool,
    },
}

/// The targets of a bulk command: files or games, never a mix. Ids that no
/// longer exist are skipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Selection {
    /// These files, in any games.
    Files(Vec<FileId>),
    /// Every file of these games.
    Games(Vec<GameId>),
}

/// Everything the manager can be asked to do. [`QueueHandle`] has one method
/// per command, so most callers never build these by hand.
#[derive(Debug)]
pub enum Command {
    /// Add a game. Its files start `Paused`; nothing downloads until a `Start`.
    AddGame {
        /// The name shown to the user.
        name: String,
        /// Where the files go.
        folder: PathBuf,
        /// The files' links, in paste order.
        links: Vec<ParsedLink>,
        /// Where the links came from.
        origin: Origin,
        /// Links the user unticked; kept for later, never downloaded.
        left_out: Vec<ParsedLink>,
        /// Receives the new game's id, or why it was refused.
        reply: oneshot::Sender<Result<GameId, AddError>>,
    },
    /// Add a game that is already installed: no files, `folder` is its
    /// install folder, and removing it never deletes anything on disk.
    AddLocalGame {
        /// The name shown to the user.
        name: String,
        /// The install folder.
        folder: PathBuf,
        /// Receives the new game's id, or why it was refused.
        reply: oneshot::Sender<Result<GameId, AddError>>,
    },
    /// `Paused` to `Queued`. For a game or `All`, `Failed` files are retried too.
    Start(Target),
    /// Stop files; running ones stop within a moment and keep their `.part` files.
    Pause(Target),
    /// `Failed` to `Queued`, with the attempts and error cleared.
    Retry(Target),
    /// Delete the downloaded bytes and start over.
    Redownload(Target),
    /// Run one action on many files or games in a single step: no other
    /// command, task report or save runs in the middle. Nothing is an error;
    /// unknown ids and files whose status does not allow the action are skipped.
    Bulk {
        /// What to do to each target.
        action: BulkAction,
        /// The targets.
        selection: Selection,
    },
    /// Give a file a new link (see [`LinkEditError`] for the refusals). The
    /// file's status stays, except that `Failed` becomes `Paused`; the
    /// attempts and the error clear. With the same file name and a known
    /// total the bytes are kept; otherwise they are cleared and the old
    /// `.part` is deleted.
    ReplaceLink {
        /// The file.
        file: FileId,
        /// The new link.
        link: ParsedLink,
        /// Receives `Ok` or why the link was not replaced.
        reply: oneshot::Sender<Result<(), LinkEditError>>,
    },
    /// Add links to an existing game (see [`AddLinksError`] for the refusals).
    /// Links already in the game are skipped. New files start `Paused`, after
    /// the existing files in paste order. The game's extraction is reset the
    /// way removing a file does it.
    AddLinks {
        /// The game.
        game: GameId,
        /// The links, in paste order.
        links: Vec<ParsedLink>,
        /// Receives the new file ids, or why nothing was added.
        reply: oneshot::Sender<Result<AddedLinks, AddLinksError>>,
    },
    /// Change which files a game holds in one step (see [`EditFilesError`]
    /// for the refusals). Every check runs before anything changes. The
    /// `remove` files are deleted from disk (a running one is stopped first),
    /// the `add` links join as `Paused` files after the existing ones, and
    /// the game's left-out list becomes `left_out`, without the links the
    /// game holds after the edit or another game holds.
    EditFiles {
        /// The game.
        game: GameId,
        /// Links to add, in order. Links the game already holds are skipped.
        add: Vec<ParsedLink>,
        /// Files of the game to remove and delete from disk.
        remove: Vec<FileId>,
        /// The links the game leaves out from now on.
        left_out: Vec<ParsedLink>,
        /// Receives what changed, or why nothing did.
        reply: oneshot::Sender<Result<EditedFiles, EditFilesError>>,
    },
    /// Take files (or whole games) out of the queue.
    Remove {
        /// What to remove.
        target: Target,
        /// Also delete the `.part` and finished files from the disk.
        delete_files: bool,
    },
    /// Change how many downloads run at once (clamped to 1 to 8, applied in
    /// memory; the queue does not save it).
    SetMaxConcurrent(usize),
    /// Replace the download window. The queue keeps it in memory only (the
    /// settings file is the app shell's).
    SetSchedule(Schedule),
    /// Turn a game's "only download in the schedule window" switch on or off.
    SetGameScheduled {
        /// The game.
        game: GameId,
        /// The new value.
        scheduled: bool,
    },
    /// Unpack a game whose files are all `Done`. Ignored while the game is
    /// being removed, already extracting, has no archive, or its archives
    /// were removed after an earlier success. Works from every other state.
    Extract {
        /// The game.
        game: GameId,
        /// The archive password, if the user gave one. Moved into the
        /// extraction task and dropped after the run; never stored.
        password: Option<Password>,
    },
    /// Stop a running extraction; the game goes back to `NotStarted`.
    CancelExtract(GameId),
    /// Replace the extraction settings. The queue keeps them in memory only
    /// (the settings file is the app shell's).
    SetExtractOptions {
        /// Start unpacking by itself when a game's last file is done.
        auto_extract: bool,
        /// Where unpacked files go, for the runs that start from now on.
        target: ExtractTarget,
    },
    /// Turn a game's "delete the archives after unpacking" switch on or off.
    SetGameDeleteArchives {
        /// The game.
        game: GameId,
        /// The new value, used by the next run.
        delete_archives: bool,
    },
    /// Choose when a game's archives are deleted (only used while its
    /// `delete_archives` switch is on).
    SetGameDeleteMode {
        /// The game.
        game: GameId,
        /// The new mode, used by the next run.
        mode: DeleteMode,
    },
    /// Move a game's whole folder into `parent`: the game ends up in
    /// `parent/<its folder's name>` (see [`MoveError`] for the refusals).
    /// Its downloads pause for the move, and the files that were running or
    /// queued start again after it. `Ok` means the move started; how it ends
    /// arrives as [`QueueEvent::MoveFinished`] or [`QueueEvent::MoveFailed`].
    MoveGame {
        /// The game.
        game: GameId,
        /// The folder to move the game's folder into. Must be absolute.
        parent: PathBuf,
        /// Receives `Ok` once the move has started, or why it was refused.
        reply: oneshot::Sender<Result<(), MoveError>>,
    },
    /// Stop a running move. The game stays in its old folder, unless the
    /// move has got too far to stop (then it finishes).
    CancelMove(GameId),
    /// Ask for a copy of everything.
    Snapshot(oneshot::Sender<QueueSnapshot>),
    /// Pause everything, wait for the tasks to stop, save and stop the manager.
    /// Other commands sent after this are ignored; `Snapshot` is still answered.
    /// The answer lists the files that were running or queued in unscheduled
    /// games when the shutdown began.
    Shutdown(oneshot::Sender<Result<Vec<FileId>, QueueError>>),
}

/// Why a game was not added.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AddError {
    /// Another game already uses this folder.
    #[error("another game already uses this folder")]
    FolderInUse,
    /// A link is already in the queue (same file id), or listed twice.
    #[error("a link is already in the queue")]
    DuplicateLink,
    /// Two links would be saved under the same file name (compared without
    /// regard to case), so they would share one file on disk.
    #[error("two links have the same file name")]
    DuplicateFilename,
    /// The game has no links.
    #[error("the game has no links")]
    NoLinks,
    /// A game with links cannot have the local origin; local games are added
    /// without files.
    #[error("a game with links cannot be local")]
    LocalOrigin,
}

/// Why the link of a file was not replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum LinkEditError {
    /// No such file.
    #[error("the file is not in the queue")]
    NotFound,
    /// The file is being downloaded; pause it first.
    #[error("the file is running; pause it first")]
    Busy,
    /// The file is done, so nothing about its link is dead.
    #[error("the file is already downloaded")]
    NotReplaceable,
    /// Another file in the queue already uses this link.
    #[error("another file already uses this link")]
    DuplicateLink,
    /// Another file of the game already has this file name (compared
    /// without regard to case).
    #[error("another file of the game has the same file name")]
    DuplicateFilename,
    /// The file's game is being moved to another folder.
    #[error("the game's folder is being moved")]
    Moving,
}

/// What [`QueueHandle::add_links`] did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AddedLinks {
    /// The new files, in paste order. Empty when every link was already in the game.
    pub added: Vec<FileId>,
    /// How many links were left out because the game already had them.
    pub skipped: usize,
}

/// Why links were not added to a game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AddLinksError {
    /// No such game, or it is about to be removed.
    #[error("the game is not in the queue")]
    GameNotFound,
    /// The list of links was empty.
    #[error("there are no links to add")]
    NoLinks,
    /// The game was added from disk; it has no downloads.
    #[error("the game was added from disk and has no downloads")]
    LocalGame,
    /// A link belongs to another game, or is listed twice.
    #[error("a link is already in the queue")]
    DuplicateLink,
    /// Two files of the game would have the same file name (compared
    /// without regard to case).
    #[error("two links have the same file name")]
    DuplicateFilename,
    /// The game is being moved to another folder.
    #[error("the game's folder is being moved")]
    Moving,
}

/// What [`QueueHandle::edit_files`] did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EditedFiles {
    /// The new files, in the order of `add`. Empty when nothing was added.
    pub added: Vec<FileId>,
    /// How many files were removed (and deleted from disk).
    pub removed: usize,
}

/// Why a game's files were not edited. Nothing changed, on disk or in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum EditFilesError {
    /// No such game, or it is about to be removed.
    #[error("the game is not in the queue")]
    GameNotFound,
    /// The game was added from disk; it has no downloads.
    #[error("the game was added from disk and has no downloads")]
    LocalGame,
    /// The game is being moved to another folder.
    #[error("the game's folder is being moved")]
    Moving,
    /// A file to remove is not a file of this game.
    #[error("a file is not in the game")]
    FileNotFound,
    /// The edit would leave the game without files; removing the game is a
    /// different command.
    #[error("at least one file must stay")]
    NoFilesLeft,
    /// A link belongs to another game, or is listed twice.
    #[error("a link is already in the queue")]
    DuplicateLink,
    /// Two files of the game would have the same file name (compared
    /// without regard to case).
    #[error("two links have the same file name")]
    DuplicateFilename,
}

/// Why a game's folder was not moved. Nothing changed, on disk or in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum MoveError {
    /// No such game.
    #[error("the game is not in the queue")]
    NotFound,
    /// The game was added from disk: its folder is the user's own install.
    #[error("a game added from disk cannot be moved")]
    LocalGame,
    /// The game is unpacking, being removed, or deleting some of its files.
    #[error("the game is busy; try again when it has finished")]
    Busy,
    /// Another game's folder is being moved (one move at a time).
    #[error("another folder is being moved")]
    AnotherMove,
    /// The new place is not a full path.
    #[error("the new place must be a full path")]
    NotAbsolute,
    /// The game is already there.
    #[error("the game is already in that folder")]
    SameFolder,
    /// The new place is inside the game's own folder.
    #[error("a folder cannot be moved into itself")]
    InsideItself,
    /// Something is already at the new place (an empty folder is fine).
    #[error("the folder there is not empty")]
    TargetNotEmpty,
    /// The new place is, holds, or sits inside another game's folder.
    #[error("another game uses that folder")]
    FolderInUse,
    /// The other drive has too little free space for a copy.
    #[error("there is not enough free space there")]
    NotEnoughSpace,
    /// The game's folder or the new place could not be read, so the move
    /// could not be checked.
    #[error("the folders could not be read")]
    Unreadable,
    /// The game's folder is not on disk although files were downloaded into
    /// it (an unplugged drive, say), so there is nothing to move.
    #[error("the game's folder cannot be found; is its drive connected?")]
    FolderMissing,
}

/// Why a [`QueueHandle`] call failed.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum QueueError {
    /// The manager refused to add the game.
    #[error("could not add the game: {0}")]
    Add(#[from] AddError),
    /// The link of a file was not replaced.
    #[error("could not replace the link: {0}")]
    LinkEdit(#[from] LinkEditError),
    /// Links were not added to a game.
    #[error("could not add the links: {0}")]
    AddLinks(#[from] AddLinksError),
    /// A game's files were not edited.
    #[error("could not edit the files: {0}")]
    EditFiles(#[from] EditFilesError),
    /// The manager has stopped.
    #[error("the queue has stopped")]
    Stopped,
    /// The final save at shutdown failed; the state on disk may be out of date.
    #[error("the queue state could not be saved")]
    SaveFailed,
    /// A game's folder was not moved.
    #[error("could not move the folder: {0}")]
    Move(#[from] MoveError),
}

/// Something that happened in the queue.
#[derive(Debug, Clone, Serialize)]
pub enum QueueEvent {
    /// A game was added.
    GameAdded(GameView),
    /// A game's own fields changed (its release label, after a file was removed).
    GameChanged(GameView),
    /// A game was removed.
    GameRemoved(GameId),
    /// A file left its game (the game stays).
    FileRemoved(FileId),
    /// A file's status, attempts or error changed.
    FileChanged(FileView),
    /// The 250 ms batch of byte counts and speeds for running files.
    Progress(Vec<FileProgress>),
    /// `Some(file)` while that file needs a human click in the browser window.
    ResolverWaiting(Option<FileId>),
    /// A running extraction reached a new percent (coalesced, at most every 250 ms).
    ExtractProgress {
        /// The game being unpacked.
        game: GameId,
        /// Progress, 0 to 100.
        percent: u8,
    },
    /// A move to another drive copied more of the folder (coalesced, at
    /// most four a second). A move within one drive is a single rename and
    /// sends none.
    MoveProgress {
        /// The game being moved.
        game: GameId,
        /// Bytes copied so far.
        bytes_done: u64,
        /// Bytes to copy in total.
        bytes_total: u64,
    },
    /// A game's folder moved and the new folder is saved. A `GameChanged`
    /// with the new folder follows. After a copy to another drive the old
    /// folder is still deleted in the background; a delete that fails is
    /// reported by [`QueueEvent::MoveOldCopyLeft`].
    MoveFinished {
        /// The game that moved.
        game: GameId,
        /// The old folder, as stored.
        from: PathBuf,
        /// The old folder with symlinks resolved, when it existed. Paths the
        /// user picked through the real path start with it.
        from_real: Option<PathBuf>,
        /// The new folder.
        to: PathBuf,
    },
    /// The old copy of a moved folder could not be deleted. The game has
    /// moved; the user may delete the leftover by hand.
    MoveOldCopyLeft {
        /// The game that moved.
        game: GameId,
        /// The old folder.
        from: PathBuf,
        /// The new folder.
        to: PathBuf,
        /// What the user should know.
        warning: String,
    },
    /// A move did not complete: it was cancelled, refused at the last check
    /// or failed. The game stays in its old folder, except when
    /// `left_at_target` is set. A `GameChanged` follows.
    MoveFailed {
        /// The game that did not move.
        game: GameId,
        /// The folder before the move.
        from: PathBuf,
        /// The folder the move was going to.
        to: PathBuf,
        /// True if the folder could not be moved back, so the game keeps
        /// the new folder (`to`) and its data is there.
        left_at_target: bool,
        /// Why, in plain words.
        reason: String,
    },
}

/// A copy of one file, safe to hand to a UI.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileView {
    /// The file's id.
    pub id: FileId,
    /// The game the file belongs to.
    pub game_id: GameId,
    /// The name the finished file gets.
    pub filename: String,
    /// The link's file id on the host (what `already_in_queue` compares against).
    pub link_id: String,
    /// Where the file is in its life.
    pub status: FileStatus,
    /// Bytes on disk.
    pub bytes_done: u64,
    /// The total size, once known.
    pub bytes_total: Option<u64>,
    /// Failed attempts since the last reset.
    pub attempts: u32,
    /// The text of the last error, for "copy error".
    pub last_error: Option<String>,
}

/// One real file of a game: the archive pieces a person thinks of as a single
/// file, named and labelled by [`crate::repack::group_files`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileGroupView {
    /// Friendly name shown to the user.
    pub name: String,
    /// Role of the file in the repack.
    pub kind: FileKind,
    /// The pieces, in piece order. Every file of the game is in exactly one group.
    pub file_ids: Vec<FileId>,
}

/// One link the user left out of a game.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LeftOutView {
    /// The link's URL.
    pub link: String,
    /// The link's file id.
    pub link_id: String,
    /// The file name the link carries.
    pub filename: String,
}

/// One real file among a game's left-out links, folded like [`FileGroupView`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LeftOutGroupView {
    /// Friendly name shown to the user.
    pub name: String,
    /// Role of the file in the repack.
    pub kind: FileKind,
    /// The pieces' [`LeftOutView::link`] values, in piece order. Every
    /// left-out link is in exactly one group.
    pub links: Vec<String>,
}

/// A copy of one game, with the values derived from its files.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GameView {
    /// The game's id.
    pub id: GameId,
    /// The name shown to the user.
    pub name: String,
    /// Where the files go.
    pub folder: PathBuf,
    /// When the game was added, in Unix seconds.
    pub created_at: u64,
    /// The status worked out from the files (C6).
    pub status: GameStatus,
    /// Bytes on disk, summed over the files.
    pub bytes_done: u64,
    /// The summed total, once every file's total is known.
    pub bytes_total: Option<u64>,
    /// The files, in paste order.
    pub files: Vec<FileView>,
    /// The files, folded into the real files they are pieces of.
    pub file_groups: Vec<FileGroupView>,
    /// Where the links came from; `None` for a game saved before origins were recorded.
    pub origin: Option<Origin>,
    /// The release name taken from the tagged file names, if any carries one.
    /// Derived each time the view is built, never stored.
    pub release: Option<String>,
    /// True if the game only downloads while the download window is open.
    pub scheduled: bool,
    /// The unpacking layer; the UI shows it once the status is `Done`.
    pub extraction: Extraction,
    /// True if the archives are deleted after a successful extraction.
    pub delete_archives: bool,
    /// When the archives are deleted; only used while `delete_archives` is on.
    pub delete_mode: DeleteMode,
    /// The move of the game's folder, while one runs. Derived, never stored.
    pub moving: Option<MoveView>,
    /// Links the user unticked at paste time; they are not downloaded and can
    /// be added later.
    pub left_out: Vec<LeftOutView>,
    /// The left-out links, folded into the real files they are pieces of.
    pub left_out_groups: Vec<LeftOutGroupView>,
}

/// A move of a game's folder, as the UI shows it. Never stored.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MoveView {
    /// Where the folder goes.
    pub to: PathBuf,
    /// Bytes copied so far: 0 while the downloads stop, and for a move within
    /// one drive, which is a single rename.
    pub bytes_done: u64,
    /// Bytes to copy in total, once the copy has started (0 before).
    pub bytes_total: u64,
}

/// The numbers that change while a file downloads.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileProgress {
    /// The file's id.
    pub id: FileId,
    /// Bytes on disk.
    pub bytes_done: u64,
    /// The total size, once known.
    pub bytes_total: Option<u64>,
    /// Speed over the last few seconds.
    pub bytes_per_second: f64,
    /// Estimated time left.
    pub seconds_left: Option<f64>,
}

/// A copy of everything the queue holds.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QueueSnapshot {
    /// The games, in the order they were added.
    pub games: Vec<GameView>,
    /// How many downloads may run at once.
    pub max_concurrent: usize,
    /// The file that needs a human click right now, if any.
    pub resolver_waiting: Option<FileId>,
}

/// What [`spawn_queue`](super::spawn_queue) needs.
pub struct QueueConfig<F> {
    /// The folder holding `state.json`.
    pub state_dir: PathBuf,
    /// How many downloads may run at once at the start (clamped to 1 to 8).
    pub max_concurrent: usize,
    /// How bytes are fetched. Cloned for each download.
    pub fetcher: F,
    /// How often and how patiently a download is retried.
    pub retry: RetryPolicy,
    /// How downloads reach the shared resolver.
    pub resolver: ResolverClient,
    /// The "click needed" reports from the resolver worker.
    pub worker_events: mpsc::UnboundedReceiver<WorkerEvent>,
    /// Test hook: if set, incremented after every successful write of `state.json`.
    pub save_counter: Option<Arc<AtomicUsize>>,
    /// The download window at the start (the settings file owns it).
    pub schedule: Schedule,
    /// Where the queue reads the local time from.
    pub clock: Arc<dyn Clock>,
    /// Unpacks archives. Shared by every extraction.
    pub extractor: Arc<dyn Extractor>,
    /// Start unpacking by itself when a game's last file is done.
    pub auto_extract: bool,
    /// Where unpacked files go (the settings file owns it).
    pub extract_target: ExtractTarget,
}

/// A folder move that a crash or kill cut short after its new folder was
/// saved. The start found it; the library's paths may still name the old
/// folder, so the caller rebases them once (a rebase is safe to repeat).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveredMove {
    /// The game that moved.
    pub game: GameId,
    /// The old folder, as stored.
    pub from: PathBuf,
    /// The old folder with symlinks resolved, if it was still there.
    pub from_real: Option<PathBuf>,
    /// The new folder.
    pub to: PathBuf,
}

/// How to talk to the queue. Cheap to clone; every clone reaches the same manager.
#[derive(Clone)]
pub struct QueueHandle {
    commands: mpsc::Sender<Command>,
    events: broadcast::Sender<QueueEvent>,
    recovered: Option<RecoveredMove>,
}

impl QueueHandle {
    pub(super) fn new(
        commands: mpsc::Sender<Command>,
        events: broadcast::Sender<QueueEvent>,
    ) -> QueueHandle {
        QueueHandle {
            commands,
            events,
            recovered: None,
        }
    }

    /// The same handle, remembering the move the start recovered.
    pub(super) fn with_recovered(mut self, recovered: Option<RecoveredMove>) -> QueueHandle {
        self.recovered = recovered;
        self
    }

    /// The saved move that a crash interrupted before the last start, if
    /// there was one (see [`RecoveredMove`]).
    pub fn recovered_move(&self) -> Option<&RecoveredMove> {
        self.recovered.as_ref()
    }

    async fn send(&self, command: Command) -> Result<(), QueueError> {
        self.commands
            .send(command)
            .await
            .map_err(|_| QueueError::Stopped)
    }

    /// Adds a game whose files start `Paused`.
    pub async fn add_game(
        &self,
        name: String,
        folder: PathBuf,
        links: Vec<ParsedLink>,
        origin: Origin,
        left_out: Vec<ParsedLink>,
    ) -> Result<GameId, QueueError> {
        let (reply, answer) = oneshot::channel();
        self.send(Command::AddGame {
            name,
            folder,
            links,
            origin,
            left_out,
            reply,
        })
        .await?;
        let result: Result<GameId, AddError> = answer.await.map_err(|_| QueueError::Stopped)?;
        Ok(result?)
    }

    /// Adds a game that is already installed (see [`Command::AddLocalGame`]).
    pub async fn add_local_game(
        &self,
        name: String,
        folder: PathBuf,
    ) -> Result<GameId, QueueError> {
        let (reply, answer) = oneshot::channel();
        self.send(Command::AddLocalGame {
            name,
            folder,
            reply,
        })
        .await?;
        let result: Result<GameId, AddError> = answer.await.map_err(|_| QueueError::Stopped)?;
        Ok(result?)
    }

    /// Gives a file a new link (see [`Command::ReplaceLink`]).
    pub async fn replace_link(&self, file: FileId, link: ParsedLink) -> Result<(), QueueError> {
        let (reply, answer) = oneshot::channel();
        self.send(Command::ReplaceLink { file, link, reply })
            .await?;
        let result: Result<(), LinkEditError> = answer.await.map_err(|_| QueueError::Stopped)?;
        Ok(result?)
    }

    /// Adds links to an existing game (see [`Command::AddLinks`]).
    pub async fn add_links(
        &self,
        game: GameId,
        links: Vec<ParsedLink>,
    ) -> Result<AddedLinks, QueueError> {
        let (reply, answer) = oneshot::channel();
        self.send(Command::AddLinks { game, links, reply }).await?;
        let result: Result<AddedLinks, AddLinksError> =
            answer.await.map_err(|_| QueueError::Stopped)?;
        Ok(result?)
    }

    /// Adds, removes and leaves out files of a game in one step (see
    /// [`Command::EditFiles`]).
    pub async fn edit_files(
        &self,
        game: GameId,
        add: Vec<ParsedLink>,
        remove: Vec<FileId>,
        left_out: Vec<ParsedLink>,
    ) -> Result<EditedFiles, QueueError> {
        let (reply, answer) = oneshot::channel();
        self.send(Command::EditFiles {
            game,
            add,
            remove,
            left_out,
            reply,
        })
        .await?;
        let result: Result<EditedFiles, EditFilesError> =
            answer.await.map_err(|_| QueueError::Stopped)?;
        Ok(result?)
    }

    /// Resumes paused files (see [`Command::Start`]).
    pub async fn start(&self, target: Target) -> Result<(), QueueError> {
        self.send(Command::Start(target)).await
    }

    /// Pauses files (see [`Command::Pause`]).
    pub async fn pause(&self, target: Target) -> Result<(), QueueError> {
        self.send(Command::Pause(target)).await
    }

    /// Retries failed files (see [`Command::Retry`]).
    pub async fn retry(&self, target: Target) -> Result<(), QueueError> {
        self.send(Command::Retry(target)).await
    }

    /// Starts files over from byte 0 (see [`Command::Redownload`]).
    pub async fn redownload(&self, target: Target) -> Result<(), QueueError> {
        self.send(Command::Redownload(target)).await
    }

    /// Removes files or games (see [`Command::Remove`]).
    pub async fn remove(&self, target: Target, delete_files: bool) -> Result<(), QueueError> {
        self.send(Command::Remove {
            target,
            delete_files,
        })
        .await
    }

    /// Runs one action on many files or games at once (see [`Command::Bulk`]).
    pub async fn bulk(&self, action: BulkAction, selection: Selection) -> Result<(), QueueError> {
        self.send(Command::Bulk { action, selection }).await
    }

    /// Changes the download limit (see [`Command::SetMaxConcurrent`]).
    pub async fn set_max_concurrent(&self, max_concurrent: usize) -> Result<(), QueueError> {
        self.send(Command::SetMaxConcurrent(max_concurrent)).await
    }

    /// Replaces the download window (see [`Command::SetSchedule`]).
    pub async fn set_schedule(&self, schedule: Schedule) -> Result<(), QueueError> {
        self.send(Command::SetSchedule(schedule)).await
    }

    /// Switches a game's scheduling on or off (see [`Command::SetGameScheduled`]).
    pub async fn set_game_scheduled(
        &self,
        game: GameId,
        scheduled: bool,
    ) -> Result<(), QueueError> {
        self.send(Command::SetGameScheduled { game, scheduled })
            .await
    }

    /// Unpacks a finished game (see [`Command::Extract`]). The password is
    /// wrapped so it never shows up in a `Debug` print.
    pub async fn extract(&self, game: GameId, password: Option<String>) -> Result<(), QueueError> {
        self.send(Command::Extract {
            game,
            password: password.map(Password::new),
        })
        .await
    }

    /// Stops a running extraction (see [`Command::CancelExtract`]).
    pub async fn cancel_extract(&self, game: GameId) -> Result<(), QueueError> {
        self.send(Command::CancelExtract(game)).await
    }

    /// Replaces the extraction settings (see [`Command::SetExtractOptions`]).
    pub async fn set_extract_options(
        &self,
        auto_extract: bool,
        target: ExtractTarget,
    ) -> Result<(), QueueError> {
        self.send(Command::SetExtractOptions {
            auto_extract,
            target,
        })
        .await
    }

    /// Switches a game's archive cleanup on or off (see
    /// [`Command::SetGameDeleteArchives`]).
    pub async fn set_game_delete_archives(
        &self,
        game: GameId,
        delete_archives: bool,
    ) -> Result<(), QueueError> {
        self.send(Command::SetGameDeleteArchives {
            game,
            delete_archives,
        })
        .await
    }

    /// Chooses when a game's archives are deleted (see
    /// [`Command::SetGameDeleteMode`]).
    pub async fn set_game_delete_mode(
        &self,
        game: GameId,
        mode: DeleteMode,
    ) -> Result<(), QueueError> {
        self.send(Command::SetGameDeleteMode { game, mode }).await
    }

    /// Moves a game's folder into `parent` (see [`Command::MoveGame`]). `Ok`
    /// means the move started; [`QueueEvent::MoveFinished`] or
    /// [`QueueEvent::MoveFailed`] says how it ended.
    pub async fn move_game(&self, game: GameId, parent: PathBuf) -> Result<(), QueueError> {
        let (reply, answer) = oneshot::channel();
        self.send(Command::MoveGame {
            game,
            parent,
            reply,
        })
        .await?;
        let result: Result<(), MoveError> = answer.await.map_err(|_| QueueError::Stopped)?;
        Ok(result?)
    }

    /// Stops a running move (see [`Command::CancelMove`]).
    pub async fn cancel_move(&self, game: GameId) -> Result<(), QueueError> {
        self.send(Command::CancelMove(game)).await
    }

    /// A copy of everything, taken after every command sent before this one.
    pub async fn snapshot(&self) -> Result<QueueSnapshot, QueueError> {
        let (reply, answer) = oneshot::channel();
        self.send(Command::Snapshot(reply)).await?;
        answer.await.map_err(|_| QueueError::Stopped)
    }

    /// Pauses everything, saves, and stops the manager. Returns once the state
    /// is on disk, or [`QueueError::SaveFailed`] if the final save failed.
    ///
    /// On success it lists the files that were running or queued in
    /// unscheduled games just before they were paused. The updater saves them
    /// in the resume note so they start again after the restart.
    pub async fn shutdown(&self) -> Result<Vec<FileId>, QueueError> {
        let (reply, answer) = oneshot::channel();
        self.send(Command::Shutdown(reply)).await?;
        answer.await.map_err(|_| QueueError::Stopped)?
    }

    /// Listens to events from now on. A listener that falls behind gets
    /// `RecvError::Lagged` and should ask for a fresh [`snapshot`](Self::snapshot).
    ///
    /// The channel never closes while any handle exists, so a listener should
    /// stop when [`shutdown`](Self::shutdown) returns.
    pub fn subscribe(&self) -> broadcast::Receiver<QueueEvent> {
        self.events.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_json_shapes() {
        let file: FileId = FileId::new();
        let game: GameId = GameId::new();
        let cases: [(Target, String); 3] = [
            (
                Target::File(file),
                format!(r#"{{"file":"{}"}}"#, uuid_text(&file)),
            ),
            (
                Target::Game(game),
                format!(r#"{{"game":"{}"}}"#, uuid_text(&game)),
            ),
            (Target::All, r#""all""#.to_string()),
        ];
        for (target, json) in cases {
            assert_eq!(serde_json::to_string(&target).expect("serialize"), json);
            let back: Target = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(back, target);
        }
    }

    fn uuid_text<T: Serialize>(id: &T) -> String {
        match serde_json::to_value(id) {
            Ok(serde_json::Value::String(text)) => text,
            other => panic!("an id should serialize as a string, got {other:?}"),
        }
    }
}
