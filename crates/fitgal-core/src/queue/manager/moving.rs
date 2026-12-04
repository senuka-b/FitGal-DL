//! The manager's side of moving a game's folder (B17, spec 6.1, 6.2, 6.9).
//!
//! One move runs at a time, kept in `Manager::moving`. From the moment a move
//! is accepted until it is over, the scheduler skips the game and every
//! command that could write to its folder is refused or skipped, so nothing
//! writes to the old or the new folder while the data moves.
//!
//! A move goes through these phases:
//!
//! 1. `Stopping`: the game's running downloads stop (with
//!    [`StopIntent::Move`]) and its queued files pause. The files that were
//!    running or queued are remembered, to start again afterwards.
//! 2. `Working`: once nothing of the game runs, the checks on disk run again
//!    (the disk may have changed meanwhile) and a worker moves the folder on
//!    a blocking thread. It writes `move.json` first (see [`relocate::note`]),
//!    then calls [`relocate::move_tree`]; after a rename it deletes the note
//!    at once, as nothing is left to clean up. Its progress and result come
//!    back on the `move_finished` channel, like extraction results do. A
//!    worker that panics deletes nothing and leaves the note, so the next
//!    start can clean up. A game with no folder on disk needs no worker:
//!    only its stored folder changes (refused unless nothing was
//!    downloaded, so an unplugged drive never orphans a game's data).
//! 3. The new folder is saved to `state.json` at once, awaited, before
//!    anything else; nothing in the old folder is deleted before that. If
//!    the save fails the move is undone: a rename is renamed back at once, a
//!    copy is removed in the background (`Undoing`).
//! 4. The move ends with `MoveFinished` or `MoveFailed`, then a
//!    `GameChanged`, and the remembered files go back to the queue. If one
//!    of the game's files completed meanwhile, auto-extract may start now.
//! 5. After a saved copy, and after the move has ended, the old copy is
//!    deleted in the background. It is tracked in `deleting` (shutdown waits
//!    for it) and no other move starts meanwhile. A delete that fails is
//!    reported by `MoveOldCopyLeft`.
//!
//! Logs never carry a full path, only the folder's last name.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{Manager, PROGRESS_TICK, StopIntent, game_view, overlaps_any, unix_seconds};
use crate::download::HttpFetcher;
use crate::queue::api::{MoveError, MoveView, QueueEvent, RecoveredMove};
use crate::queue::state::FileEvent;
use crate::queue::{FileId, FileStatus, Game, GameId, Origin};
use crate::relocate::{self, MOVE_NOTE, MoveFailure, MoveMethod, MoveNote, NotePhase, TargetCheck};

/// Free space a copy to another drive needs beyond the folder's size.
const SPACE_MARGIN: u64 = 64 * 1024 * 1024;

/// Why a move was undone after the folder had moved.
const NOT_SAVED: &str = "the new folder could not be saved, so the move was undone";

/// Why a move failed and the game still uses the new folder.
const NOT_RESTORED: &str = "the new folder could not be saved, and the folder could not be moved back; the game keeps the new folder";

/// Why a move failed when its worker ended without a result.
const CRASHED: &str = "the move stopped unexpectedly; the game stays in its old folder, and the next start removes anything copied to the new place";

/// Moves a folder on disk: [`relocate::move_tree`]; tests swap in fakes.
pub(super) type Mover = Arc<
    dyn Fn(
            &Path,
            &Path,
            &CancellationToken,
            &mut dyn FnMut(relocate::Progress),
        ) -> Result<MoveMethod, MoveFailure>
        + Send
        + Sync,
>;

/// What a move's background work reports to the manager loop.
pub(super) enum MoveReport {
    /// How far the copy has got; at most four a second.
    Progress(relocate::Progress),
    /// The worker ended with a result.
    Done(Result<MoveMethod, MoveFailure>),
    /// The worker ended without a result: it panicked.
    Crashed,
    /// The old copy of a moved game was deleted after the move ended, or
    /// could not be.
    OldRemoved {
        /// The game that moved.
        game: GameId,
        /// The old folder.
        from: PathBuf,
        /// The new folder.
        to: PathBuf,
        /// How the delete went.
        result: io::Result<()>,
    },
    /// The copy was removed after a failed save, or could not be.
    Undone(io::Result<()>),
}

/// How far a move has got.
#[derive(Debug, Clone, PartialEq, Eq)]
enum MovePhase {
    /// The game's downloads are stopping.
    Stopping,
    /// The worker is moving the folder.
    Working {
        /// The game's folder with symlinks resolved: what a rename takes.
        from_real: PathBuf,
        /// The target folder did not exist, so the move creates it.
        to_created: bool,
    },
    /// The save failed; the copy is being removed.
    Undoing,
}

/// The move in progress.
pub(super) struct Moving {
    /// The game being moved.
    game: GameId,
    /// Its folder before the move, as stored.
    from: PathBuf,
    /// Where the folder goes.
    to: PathBuf,
    /// The files to start again afterwards: those running or queued when
    /// the move began, minus any the user paused (just before or during the
    /// move).
    resume: Vec<FileId>,
    /// How far the move has got.
    phase: MovePhase,
    /// Stops the worker, or the move itself while the downloads stop.
    cancel: CancellationToken,
    /// The worker's newest progress, for the view.
    progress: relocate::Progress,
    /// How many of the game's files were `Done` when the move began. More
    /// at the end means a file completed while the downloads stopped; its
    /// auto-extract was held back, as nothing may write to a moving folder.
    done_at_start: usize,
}

impl Moving {
    /// What the UI shows of this move, if it is `game`'s.
    pub(super) fn view_of(&self, game: GameId) -> Option<MoveView> {
        (self.game == game).then(|| MoveView {
            to: self.to.clone(),
            bytes_done: self.progress.bytes_done,
            bytes_total: self.progress.bytes_total,
        })
    }
}

/// What the checks on disk found out.
struct Checked {
    /// The game's folder with symlinks resolved; `None` when it does not
    /// exist, so there is nothing to move.
    from_real: Option<PathBuf>,
    /// The target does not exist yet, so the move creates it.
    to_created: bool,
}

/// Lets a report through at most once every `every`; the first one always
/// passes. The copy reports every 1 MiB, far more often than a UI needs.
pub(super) struct Throttle {
    every: Duration,
    last: Option<Instant>,
}

impl Throttle {
    pub(super) fn new(every: Duration) -> Throttle {
        Throttle { every, last: None }
    }

    /// True when a report may go out at `now`; it then counts as sent.
    pub(super) fn ready(&mut self, now: Instant) -> bool {
        let too_soon: bool = self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) < self.every);
        if too_soon {
            return false;
        }
        self.last = Some(now);
        true
    }
}

/// True when `free` bytes hold a copy of `size` bytes plus the safety margin.
pub(super) fn has_room(free: u64, size: u64) -> bool {
    size.checked_add(SPACE_MARGIN)
        .is_some_and(|needed| free >= needed)
}

impl<F> Manager<F>
where
    F: HttpFetcher + Clone + Send + Sync + 'static,
{
    // ----- asking -----

    /// True while `game`'s folder is being moved.
    pub(super) fn is_moving(&self, game: GameId) -> bool {
        self.moving_game() == Some(game)
    }

    /// The game whose folder is being moved, if any.
    pub(super) fn moving_game(&self) -> Option<GameId> {
        self.moving.as_ref().map(|moving| moving.game)
    }

    /// The folders of a running move: the old one (read by the worker, then
    /// deleted after a copy) and the new one (being filled). No other game
    /// may use either while the move runs.
    pub(super) fn move_folders(&self) -> impl Iterator<Item = &Path> {
        self.moving
            .iter()
            .flat_map(|moving| [moving.from.as_path(), moving.to.as_path()])
    }

    /// `ids` without the files of the game being moved: nothing may write to
    /// its folder. Logs when any were left out.
    pub(super) fn without_moving_files(&self, mut ids: Vec<FileId>, action: &str) -> Vec<FileId> {
        let Some(game) = self.moving_game() else {
            return ids;
        };
        let before: usize = ids.len();
        ids.retain(|&id| self.find_file(id).is_none_or(|(owner, _)| owner.id != game));
        if ids.len() != before {
            tracing::info!(action, "ignored for the game whose folder is being moved");
        }
        ids
    }

    /// `games` without the game being moved. Logs when it was left out.
    pub(super) fn without_moving_game(&self, mut games: Vec<GameId>, action: &str) -> Vec<GameId> {
        let Some(game) = self.moving_game() else {
            return games;
        };
        let before: usize = games.len();
        games.retain(|&id| id != game);
        if games.len() != before {
            tracing::info!(action, "ignored for the game whose folder is being moved");
        }
        games
    }

    /// A pause during a move wins: these files stay paused after it.
    pub(super) fn keep_paused_after_move(&mut self, ids: &[FileId]) {
        if let Some(moving) = self.moving.as_mut() {
            moving.resume.retain(|id| !ids.contains(id));
        }
    }

    // ----- starting -----

    /// `Command::MoveGame`: checks the move (spec 6.1) and, if it may go
    /// ahead, stops the game's downloads. Nothing on disk changes here; the
    /// move goes on in [`Self::advance_move`] once the downloads have stopped.
    pub(super) async fn move_game(
        &mut self,
        game_id: GameId,
        parent: PathBuf,
    ) -> Result<(), MoveError> {
        let game: &Game = self
            .games
            .iter()
            .find(|game| game.id == game_id)
            .ok_or(MoveError::NotFound)?;
        if game.origin == Some(Origin::Local) {
            return Err(MoveError::LocalGame);
        }
        if !parent.is_absolute() {
            return Err(MoveError::NotAbsolute);
        }
        let from: PathBuf = game.folder.clone();
        if self.pending_game_removal.contains(&game_id)
            || self.extracting.contains_key(&game_id)
            || self.deleting_under(&from)
        {
            return Err(MoveError::Busy);
        }
        if self.moving.is_some() || self.old_copy_deletes > 0 {
            return Err(MoveError::AnotherMove);
        }
        // A folder with no last name is the root, which holds every target.
        let to: PathBuf = relocate::target_for(&from, &parent).ok_or(MoveError::InsideItself)?;
        // A running file the user is already pausing stays paused afterwards.
        let pausing = |id: FileId| -> bool {
            self.running
                .get(&id)
                .is_some_and(|running| running.stop == Some(StopIntent::Pause))
        };
        let resume: Vec<FileId> = game
            .files
            .iter()
            .filter(|file| file.status.is_active() || file.status == FileStatus::Queued)
            .map(|file| file.id)
            .filter(|&id| !pausing(id))
            .collect();
        let done_at_start: usize = game
            .files
            .iter()
            .filter(|file| file.status == FileStatus::Done)
            .count();
        self.check_move(game_id, from.clone(), to.clone()).await?;

        tracing::info!(folder = %relocate::folder_name(&to), "moving a game's folder");
        for &id in &resume {
            if !self.stop_running(id, StopIntent::Move) {
                self.change_status(id, &FileEvent::Paused);
            }
        }
        self.moving = Some(Moving {
            game: game_id,
            from,
            to,
            resume,
            phase: MovePhase::Stopping,
            cancel: CancellationToken::new(),
            progress: relocate::Progress {
                bytes_done: 0,
                bytes_total: 0,
            },
            done_at_start,
        });
        self.emit_game_changed(game_id);
        Ok(())
    }

    /// `Command::CancelMove`. A move that has already moved the folder
    /// finishes anyway.
    pub(super) fn cancel_move(&mut self, game: GameId) {
        match &self.moving {
            Some(moving) if moving.game == game => {
                tracing::info!("cancelling a folder move");
                moving.cancel.cancel();
            }
            _ => tracing::debug!("cancel ignored: that game's folder is not being moved"),
        }
    }

    /// Runs after every event of the loop: once the moving game has no
    /// running download and no background delete in its folder, checks the
    /// disk again and starts the worker (or ends a cancelled move).
    pub(super) async fn advance_move(&mut self) {
        let Some(moving) = &self.moving else {
            return;
        };
        if moving.phase != MovePhase::Stopping
            || self.has_running_files(moving.game)
            || self.deleting_under(&moving.from)
        {
            return;
        }
        if moving.cancel.is_cancelled() {
            self.finish_failed(MoveFailure::Cancelled.to_string());
            return;
        }
        let (game, from, to) = (moving.game, moving.from.clone(), moving.to.clone());
        match self.check_move(game, from, to).await {
            Err(refusal) => {
                tracing::info!(%refusal, "a folder move was refused at its last check");
                self.finish_failed(refusal.to_string());
            }
            Ok(Checked {
                from_real: None, ..
            }) => self.change_folder_only().await,
            Ok(Checked {
                from_real: Some(from_real),
                to_created,
            }) => self.start_worker(from_real, to_created),
        }
    }

    /// The game has no folder on disk: only the stored folder changes.
    async fn change_folder_only(&mut self) {
        let Some((game, from, to)) = self.move_paths() else {
            return;
        };
        if self.save_folder(game, to).await {
            self.finish_moved(None);
        } else {
            self.set_folder(game, from);
            self.finish_failed(NOT_SAVED.to_string());
        }
    }

    /// Moves the folder on a blocking thread (see [`run_worker`]). The worker
    /// reports its progress, at most four times a second, and its result on
    /// the `move_finished` channel.
    fn start_worker(&mut self, from_real: PathBuf, to_created: bool) {
        let Some(moving) = self.moving.as_mut() else {
            return;
        };
        moving.phase = MovePhase::Working {
            from_real,
            to_created,
        };
        let note = MoveNote {
            game: moving.game,
            from: moving.from.clone(),
            to: moving.to.clone(),
            to_created,
            phase: NotePhase::Copying,
            created_at: unix_seconds(),
        };
        let cancel: CancellationToken = moving.cancel.clone();
        let state_dir: PathBuf = self.state_dir.clone();
        let mover: Mover = Arc::clone(&self.mover);
        let reports: mpsc::UnboundedSender<MoveReport> = self.move_finished_sender.clone();
        tokio::spawn(async move {
            let progress = reports.clone();
            let work = tokio::task::spawn_blocking(move || {
                run_worker(&state_dir, &note, &mover, &cancel, &progress)
            });
            let report: MoveReport = match work.await {
                Ok(result) => MoveReport::Done(result),
                Err(error) => {
                    // The panic payload is not printed: it could hold a path.
                    tracing::error!(
                        panicked = error.is_panic(),
                        "the move worker ended abnormally"
                    );
                    MoveReport::Crashed
                }
            };
            // The manager only stops after the move has reported.
            let _ = reports.send(report);
        });
    }

    // ----- reports -----

    /// A report from the move's background work.
    pub(super) async fn handle_move_report(&mut self, report: MoveReport) {
        match report {
            MoveReport::Progress(progress) => self.move_progressed(progress),
            MoveReport::Done(result) => self.worker_done(result).await,
            MoveReport::Crashed => self.worker_crashed(),
            MoveReport::OldRemoved {
                game,
                from,
                to,
                result,
            } => self.old_copy_removed(game, from, to, result),
            MoveReport::Undone(result) => self.copy_removed(result),
        }
    }

    /// Keeps the newest progress for the view and publishes it.
    fn move_progressed(&mut self, progress: relocate::Progress) {
        let Some(moving) = self
            .moving
            .as_mut()
            .filter(|moving| matches!(moving.phase, MovePhase::Working { .. }))
        else {
            return;
        };
        moving.progress = progress;
        let game: GameId = moving.game;
        self.emit(QueueEvent::MoveProgress {
            game,
            bytes_done: progress.bytes_done,
            bytes_total: progress.bytes_total,
        });
    }

    /// The worker ended. A moved folder is saved before anything else; a
    /// failed worker has already removed what it made, and after a rename
    /// it has already deleted the note.
    async fn worker_done(&mut self, result: Result<MoveMethod, MoveFailure>) {
        let Some(moving) = self.moving.as_ref() else {
            tracing::warn!("a move worker reported with no move running");
            return;
        };
        let MovePhase::Working {
            from_real,
            to_created,
        } = moving.phase.clone()
        else {
            tracing::warn!("a move worker reported in the wrong phase");
            return;
        };
        let (game, from, to) = (moving.game, moving.from.clone(), moving.to.clone());
        match result {
            Err(failure) => {
                if failure == MoveFailure::Cancelled {
                    tracing::info!("a folder move was cancelled");
                } else {
                    tracing::warn!("a folder move failed; the game stays in its folder");
                }
                self.remove_note().await;
                self.finish_failed(failure.to_string());
            }
            Ok(MoveMethod::Renamed) => {
                if self.save_folder(game, to.clone()).await {
                    self.finish_moved(Some(from_real));
                } else {
                    self.rename_back(game, from, to, from_real, to_created)
                        .await;
                }
            }
            Ok(MoveMethod::Copied) => {
                if self.save_folder(game, to.clone()).await {
                    self.finish_moved(Some(from_real));
                    self.delete_old_copy(game, from, to, to_created);
                } else {
                    self.set_folder(game, from);
                    self.undo_copy(to_created);
                }
            }
        }
    }

    /// The worker ended without a result: it panicked. What it left on disk
    /// is unknown, so nothing is deleted here and `move.json` stays for the
    /// next start to clean up from. The game keeps its old folder.
    fn worker_crashed(&mut self) {
        let working: bool = self
            .moving
            .as_ref()
            .is_some_and(|moving| matches!(moving.phase, MovePhase::Working { .. }));
        if !working {
            tracing::warn!("a move worker crash arrived with no worker running");
            return;
        }
        self.finish_failed(CRASHED.to_string());
    }

    /// The save failed after a rename: the folder goes back where it was.
    /// If even that fails, the game keeps the new folder, where its data is,
    /// and nothing is deleted.
    async fn rename_back(
        &mut self,
        game: GameId,
        from: PathBuf,
        to: PathBuf,
        from_real: PathBuf,
        to_created: bool,
    ) {
        let undo = move || rename_back(&to, &from_real, to_created);
        let moved_back: io::Result<()> = match tokio::task::spawn_blocking(undo).await {
            Ok(result) => result,
            Err(error) => Err(io::Error::other(error)),
        };
        match moved_back {
            Ok(()) => {
                self.set_folder(game, from);
                self.finish_failed(NOT_SAVED.to_string());
            }
            Err(error) => {
                tracing::error!(
                    kind = %error.kind(),
                    "could not move a folder back after a failed save; the game keeps the new folder"
                );
                self.end_failed(NOT_RESTORED.to_string(), true);
            }
        }
    }

    /// The copy is saved, so the old folder may go. The move has ended by
    /// now; the delete runs in the background and is tracked in `deleting`
    /// (so shutdown waits for it and no game may use the folder) and in
    /// `old_copy_deletes` (so no other move starts and shares `move.json`).
    /// The note says `Saved` meanwhile and is deleted after.
    fn delete_old_copy(&mut self, game: GameId, from: PathBuf, to: PathBuf, to_created: bool) {
        let note = MoveNote {
            game,
            from: from.clone(),
            to: to.clone(),
            to_created,
            phase: NotePhase::Saved,
            created_at: unix_seconds(),
        };
        *self.deleting.entry(from.clone()).or_insert(0) += 1;
        self.old_copy_deletes += 1;
        let state_dir: PathBuf = self.state_dir.clone();
        let old: PathBuf = from.clone();
        self.in_background(
            move |result| MoveReport::OldRemoved {
                game,
                from,
                to,
                result,
            },
            move || {
                if let Err(error) = relocate::write_note(&state_dir, &note) {
                    tracing::warn!(kind = %error.kind(), "could not update the move note");
                }
                let removed: io::Result<()> = relocate::remove_old(&old);
                delete_note(&state_dir);
                removed
            },
        );
    }

    /// The old copy is gone, or could not be deleted: only a failure is
    /// reported, as the game has moved already.
    fn old_copy_removed(
        &mut self,
        game: GameId,
        from: PathBuf,
        to: PathBuf,
        result: io::Result<()>,
    ) {
        self.old_copy_deletes = self.old_copy_deletes.saturating_sub(1);
        self.delete_finished(&from);
        if let Err(error) = result {
            tracing::warn!(kind = %error.kind(), "could not delete the old copy of a moved folder");
            let warning: String = format!(
                "the old folder could not be deleted ({}); you can delete {} yourself",
                error.kind(),
                from.display()
            );
            self.emit(QueueEvent::MoveOldCopyLeft {
                game,
                from,
                to,
                warning,
            });
        }
    }

    /// The save failed after a copy: the game stays at its old folder, which
    /// was never touched, and the copy is removed in the background.
    fn undo_copy(&mut self, to_created: bool) {
        let Some(moving) = self.moving.as_mut() else {
            return;
        };
        moving.phase = MovePhase::Undoing;
        let to: PathBuf = moving.to.clone();
        let state_dir: PathBuf = self.state_dir.clone();
        self.in_background(MoveReport::Undone, move || {
            let removed: io::Result<()> = relocate::remove_partial(&to, to_created);
            delete_note(&state_dir);
            removed
        });
    }

    /// The copy is removed after a failed save, or could not be.
    fn copy_removed(&mut self, result: io::Result<()>) {
        let undoing: bool = self
            .moving
            .as_ref()
            .is_some_and(|moving| moving.phase == MovePhase::Undoing);
        if !undoing {
            tracing::warn!("an undo report arrived with no move being undone");
            return;
        }
        let reason: String = match result {
            Ok(()) => NOT_SAVED.to_string(),
            Err(error) => {
                tracing::warn!(kind = %error.kind(), "could not remove the copy after a failed save");
                format!("{NOT_SAVED}; the copy at the new place could not be removed")
            }
        };
        self.finish_failed(reason);
    }

    // ----- ending -----

    /// The move is done: tell the listeners, then start the files again.
    /// `from_real` is the old folder with symlinks resolved, when it existed.
    fn finish_moved(&mut self, from_real: Option<PathBuf>) {
        let Some(moving) = self.moving.take() else {
            return;
        };
        tracing::info!(folder = %relocate::folder_name(&moving.to), "moved a game's folder");
        self.emit(QueueEvent::MoveFinished {
            game: moving.game,
            from: moving.from,
            from_real,
            to: moving.to,
        });
        self.after_move(moving.game, &moving.resume, moving.done_at_start);
    }

    /// The move did not complete: tell the listeners, then start the files again.
    fn finish_failed(&mut self, reason: String) {
        self.end_failed(reason, false);
    }

    /// Ends a failed move. `left_at_target` is true only when the folder
    /// stays at the new place because it could not be moved back.
    fn end_failed(&mut self, reason: String, left_at_target: bool) {
        let Some(moving) = self.moving.take() else {
            return;
        };
        self.emit(QueueEvent::MoveFailed {
            game: moving.game,
            from: moving.from,
            to: moving.to,
            left_at_target,
            reason,
        });
        self.after_move(moving.game, &moving.resume, moving.done_at_start);
    }

    /// Either way the game's view loses the move, and the files that were
    /// running or queued when it began go back to the queue. Only a `Paused`
    /// file starts, so one that finished meanwhile stays `Done`. If a file
    /// finished meanwhile, the auto-extract it could not start then gets its
    /// chance now. Shutdown keeps everything paused; those files are in
    /// `interrupted` already.
    fn after_move(&mut self, game: GameId, resume: &[FileId], done_at_start: usize) {
        self.emit_game_changed(game);
        if self.shutting_down {
            return;
        }
        for &id in resume {
            self.change_status(id, &FileEvent::Start);
        }
        if self.done_count(game) > done_at_start {
            self.maybe_auto_extract(game);
        }
    }

    /// Shutdown: cancels the move (the loop waits for its clean-up) and adds
    /// the files it would have started again to `interrupted`, so an update
    /// restart resumes them (B16). Files that finished are left out.
    pub(super) fn stop_move_for_shutdown(&mut self) {
        let Some(moving) = &self.moving else {
            return;
        };
        moving.cancel.cancel();
        let resume: Vec<FileId> = moving
            .resume
            .iter()
            .copied()
            .filter(|id| !self.interrupted.contains(id))
            .filter(|&id| {
                self.find_file(id)
                    .is_some_and(|(_, file)| file.status != FileStatus::Done)
            })
            .collect();
        self.interrupted.extend(resume);
    }

    // ----- helpers -----

    /// Runs the checks on disk (spec 6.1) on a blocking thread and waits:
    /// they are short metadata calls.
    async fn check_move(
        &self,
        game: GameId,
        from: PathBuf,
        to: PathBuf,
    ) -> Result<Checked, MoveError> {
        let others: Vec<PathBuf> = self
            .games
            .iter()
            .filter(|other| other.id != game)
            .map(|other| other.folder.clone())
            .collect();
        let nothing_downloaded: bool = self
            .games
            .iter()
            .find(|found| found.id == game)
            .is_some_and(|found| {
                found
                    .files
                    .iter()
                    .all(|file| file.status != FileStatus::Done && file.bytes_done == 0)
            });
        let checked = tokio::task::spawn_blocking(move || {
            check_on_disk(&from, &to, &others, nothing_downloaded)
        })
        .await;
        match checked {
            Ok(checked) => checked,
            Err(error) => {
                tracing::error!(%error, "the move check task failed");
                Err(MoveError::Unreadable)
            }
        }
    }

    /// True while a download of `game` still has a task.
    fn has_running_files(&self, game: GameId) -> bool {
        self.running.keys().any(|&id| {
            self.find_file(id)
                .is_some_and(|(owner, _)| owner.id == game)
        })
    }

    /// How many of `game`'s files are `Done`.
    fn done_count(&self, game: GameId) -> usize {
        self.games
            .iter()
            .find(|found| found.id == game)
            .map_or(0, |found| {
                found
                    .files
                    .iter()
                    .filter(|file| file.status == FileStatus::Done)
                    .count()
            })
    }

    /// True while a background delete runs inside `folder`.
    fn deleting_under(&self, folder: &Path) -> bool {
        self.deleting.keys().any(|path| path.starts_with(folder))
    }

    /// The moving game, its old folder and its new one.
    fn move_paths(&self) -> Option<(GameId, PathBuf, PathBuf)> {
        self.moving
            .as_ref()
            .map(|moving| (moving.game, moving.from.clone(), moving.to.clone()))
    }

    fn set_folder(&mut self, game: GameId, folder: PathBuf) {
        if let Some(found) = self.games.iter_mut().find(|found| found.id == game) {
            found.folder = folder;
            self.dirty = true;
        }
    }

    /// Points `game` at `folder` and saves `state.json` right away, not on
    /// the 1 s tick. Returns whether the save worked.
    async fn save_folder(&mut self, game: GameId, folder: PathBuf) -> bool {
        self.set_folder(game, folder);
        self.save().await
    }

    /// Deletes `move.json` and waits for it, so a late delete can never
    /// remove the note of the next move.
    async fn remove_note(&self) {
        let dir: PathBuf = self.state_dir.clone();
        if let Err(error) = tokio::task::spawn_blocking(move || delete_note(&dir)).await {
            tracing::warn!(%error, "the move note delete task failed");
        }
    }

    /// Runs `job` on the blocking pool and reports its result as `report`.
    fn in_background(
        &self,
        report: impl FnOnce(io::Result<()>) -> MoveReport + Send + 'static,
        job: impl FnOnce() -> io::Result<()> + Send + 'static,
    ) {
        let reports = self.move_finished_sender.clone();
        tokio::spawn(async move {
            let result: io::Result<()> = match tokio::task::spawn_blocking(job).await {
                Ok(result) => result,
                Err(error) => Err(io::Error::other(error)),
            };
            // The manager only stops after the move has reported.
            let _ = reports.send(report(result));
        });
    }

    /// Tells the listeners about `game` as it is now.
    fn emit_game_changed(&self, game: GameId) {
        if let Some(found) = self.games.iter().find(|found| found.id == game) {
            self.emit(QueueEvent::GameChanged(game_view(
                found,
                self.moving.as_ref(),
            )));
        }
    }
}

/// The checks on disk of spec 6.1, in order: the target against the game's
/// own folder, then against the other games' folders, then the free space a
/// copy to another drive needs. Blocking.
///
/// A game folder that is not on disk is fine only for a game with nothing
/// downloaded (`nothing_downloaded`); otherwise the drive may just be
/// unplugged, and moving would orphan the data.
fn check_on_disk(
    from: &Path,
    to: &Path,
    others: &[PathBuf],
    nothing_downloaded: bool,
) -> Result<Checked, MoveError> {
    let from_real: Option<PathBuf> = match std::fs::canonicalize(from) {
        Ok(real) => Some(real),
        Err(error) if error.kind() == io::ErrorKind::NotFound && nothing_downloaded => None,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(MoveError::FolderMissing);
        }
        Err(error) => return Err(unreadable(error)),
    };
    let target: TargetCheck = match from_real {
        Some(_) => relocate::check_target(from, to),
        None => check_target_without_folder(from, to),
    }
    .map_err(unreadable)?;
    let to_created: bool = match target {
        TargetCheck::Ok { exists_empty } => !exists_empty,
        TargetCheck::SameFolder => return Err(MoveError::SameFolder),
        TargetCheck::InsideItself => return Err(MoveError::InsideItself),
        TargetCheck::NotEmpty => return Err(MoveError::TargetNotEmpty),
    };
    if overlaps_any(to, others.iter().map(PathBuf::as_path)) {
        return Err(MoveError::FolderInUse);
    }
    if from_real.is_some() && !relocate::same_device(from, to).map_err(unreadable)? {
        let size: u64 = relocate::tree_size(from).map_err(unreadable)?;
        let anchor: &Path = to
            .ancestors()
            .find(|path| path.exists())
            .ok_or(MoveError::Unreadable)?;
        let free: u64 = fs4::available_space(anchor).map_err(unreadable)?;
        if !has_room(free, size) {
            return Err(MoveError::NotEnoughSpace);
        }
    }
    Ok(Checked {
        from_real,
        to_created,
    })
}

/// [`relocate::check_target`] for a game whose folder does not exist yet:
/// there is nothing to resolve, so the paths are compared as they are.
fn check_target_without_folder(from: &Path, to: &Path) -> io::Result<TargetCheck> {
    if to == from {
        return Ok(TargetCheck::SameFolder);
    }
    if to.starts_with(from) {
        return Ok(TargetCheck::InsideItself);
    }
    match std::fs::symlink_metadata(to) {
        Ok(meta) if meta.is_dir() => {
            let empty: bool = std::fs::read_dir(to)?.next().is_none();
            Ok(if empty {
                TargetCheck::Ok { exists_empty: true }
            } else {
                TargetCheck::NotEmpty
            })
        }
        Ok(_) => Ok(TargetCheck::NotEmpty),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(TargetCheck::Ok {
            exists_empty: false,
        }),
        Err(error) => Err(error),
    }
}

/// An I/O error during the checks: logged by kind (never by path).
fn unreadable(error: io::Error) -> MoveError {
    tracing::info!(kind = %error.kind(), "a folder move could not be checked");
    MoveError::Unreadable
}

/// The worker's job on its blocking thread: writes `move.json`, moves the
/// folder with `mover`, and passes its progress on to the manager at most
/// four times a second.
///
/// A cancel that came before the worker started moves nothing. After a
/// rename the note is deleted at once: all the data is in the new folder,
/// and a "copying" note would make a start after a crash delete that folder
/// as a half-made copy.
fn run_worker(
    state_dir: &Path,
    note: &MoveNote,
    mover: &Mover,
    cancel: &CancellationToken,
    reports: &mpsc::UnboundedSender<MoveReport>,
) -> Result<MoveMethod, MoveFailure> {
    if cancel.is_cancelled() {
        return Err(MoveFailure::Cancelled);
    }
    write_copying_note(state_dir, note)?;
    let mut throttle = Throttle::new(PROGRESS_TICK);
    let mut on_progress = |done: relocate::Progress| {
        if throttle.ready(Instant::now()) {
            // `Err` only means the manager has stopped.
            let _ = reports.send(MoveReport::Progress(done));
        }
    };
    let result: Result<MoveMethod, MoveFailure> =
        mover(&note.from, &note.to, cancel, &mut on_progress);
    if matches!(result, Ok(MoveMethod::Renamed)) {
        delete_note(state_dir);
    }
    result
}

/// Writes `move.json` into `dir` before anything moves.
fn write_copying_note(dir: &Path, note: &MoveNote) -> Result<(), MoveFailure> {
    std::fs::create_dir_all(dir)
        .and_then(|()| relocate::write_note(dir, note))
        .map_err(|error| MoveFailure::Io {
            path: dir.join(MOVE_NOTE),
            kind: error.kind(),
        })
}

/// Undoes a rename: `to` goes back to `from_real`. A target folder that was
/// there before the move (empty) is made again.
fn rename_back(to: &Path, from_real: &Path, to_created: bool) -> io::Result<()> {
    std::fs::rename(to, from_real)?;
    if !to_created && let Err(error) = std::fs::create_dir(to) {
        tracing::warn!(kind = %error.kind(), "could not make the empty target folder again");
    }
    Ok(())
}

/// Deletes `move.json` in `dir`; a missing note is fine.
fn delete_note(dir: &Path) {
    match std::fs::remove_file(dir.join(MOVE_NOTE)) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => tracing::warn!(kind = %error.kind(), "could not delete the move note"),
    }
}

/// Decides what to clean up after a move that a crash or a kill interrupted
/// (spec 6.4), and does the quick part of it.
///
/// Reads and always deletes `move.json`, then:
///
/// - phase `copying`, the game still stored at `from`: the copy at `to` is
///   removed here (only its contents when `to` existed before the move). If
///   `from` is gone while `to` exists, `to` may be the only copy, so nothing
///   is deleted.
/// - the game stored at `to`: the move was saved, so the library's paths may
///   still name the old folder (reported in [`Recovery::moved`]), and the
///   old folder `from` has to go. That can take long, so its real path is
///   returned for the caller to delete in the background (see
///   [`Manager::remove_old_folder_in_background`]).
/// - anything else (game removed, paths changed): nothing is touched.
///
/// Deletions are checked on resolved paths (symlinks followed): nothing is
/// deleted that contains or lies inside the stored game's folder or any
/// other game's folder. A path that cannot be resolved is not deleted.
/// Failures are logged (by folder name only) and never stop the start.
pub(super) fn recover_interrupted_move(state_dir: &Path, games: &[Game]) -> Recovery {
    let Some(note) = relocate::take_note(state_dir) else {
        return Recovery::default();
    };
    let Some(game) = games.iter().find(|game| game.id == note.game) else {
        tracing::info!("the move note names a game that is gone; nothing was touched");
        return Recovery::default();
    };
    if game.folder == note.from && note.phase == NotePhase::Copying {
        remove_unfinished_copy(&note, game, games);
        Recovery::default()
    } else if game.folder == note.to {
        let old_folder: Option<PathBuf> = real_old_folder(&note, game, games);
        Recovery {
            moved: Some(RecoveredMove {
                game: game.id,
                from: note.from,
                from_real: old_folder.clone(),
                to: note.to,
            }),
            old_folder,
        }
    } else {
        tracing::info!("the move note no longer matches the game; nothing was touched");
        Recovery::default()
    }
}

/// What the start found out about an interrupted move.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Recovery {
    /// The game was stored at the new folder: the library may need rebasing.
    pub(super) moved: Option<RecoveredMove>,
    /// The old folder's real path, to delete in the background.
    pub(super) old_folder: Option<PathBuf>,
}

/// Removes the half-made copy at `note.to`; `game` is stored at `note.from`.
fn remove_unfinished_copy(note: &MoveNote, game: &Game, games: &[Game]) {
    match std::fs::symlink_metadata(&note.from) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // `to` may now hold the only copy of the data.
            tracing::warn!(
                folder = %relocate::folder_name(&note.to),
                "the old folder is gone after an interrupted move; the copy was kept"
            );
            return;
        }
        Err(error) => {
            tracing::warn!(kind = %error.kind(), "could not check the old folder; nothing was removed");
            return;
        }
    }
    match deletable(&note.to, game, games) {
        Deletable::Yes(_) => {}
        Deletable::Gone | Deletable::No => return,
    }
    match relocate::remove_partial(&note.to, note.to_created) {
        Ok(()) => tracing::info!(
            folder = %relocate::folder_name(&note.to),
            "removed the copy of an interrupted move"
        ),
        Err(error) => tracing::warn!(
            folder = %relocate::folder_name(&note.to),
            kind = %error.kind(),
            "could not remove the copy of an interrupted move"
        ),
    }
}

/// The real path of the old folder `note.from` of a saved move, if it may be
/// deleted; `game` is stored at `note.to`.
fn real_old_folder(note: &MoveNote, game: &Game, games: &[Game]) -> Option<PathBuf> {
    match deletable(&note.from, game, games) {
        Deletable::Yes(real) => Some(real),
        Deletable::Gone | Deletable::No => None,
    }
}

/// Whether a folder named by the note may be deleted.
enum Deletable {
    /// It may; this is its resolved path.
    Yes(PathBuf),
    /// It is already gone.
    Gone,
    /// It may not (it overlaps a game's folder, or cannot be resolved);
    /// this was logged.
    No,
}

/// Resolves `target` (following symlinks) and checks it against the stored
/// folder of `stored` and every other game's folder.
fn deletable(target: &Path, stored: &Game, games: &[Game]) -> Deletable {
    let name: String = relocate::folder_name(target);
    let real: PathBuf = match target.canonicalize() {
        Ok(real) => real,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Deletable::Gone,
        Err(error) => {
            tracing::warn!(folder = %name, kind = %error.kind(), "could not resolve a folder of an interrupted move; nothing was removed");
            return Deletable::No;
        }
    };
    let stored_real: PathBuf = match stored.folder.canonicalize() {
        Ok(real) => real,
        Err(error) => {
            tracing::warn!(kind = %error.kind(), "could not resolve the game's folder; nothing was removed after an interrupted move");
            return Deletable::No;
        }
    };
    let others = games
        .iter()
        .filter(|other| other.id != stored.id)
        .map(|other| other.folder.as_path());
    if nested(&real, &stored_real) || overlaps_any(&real, others) {
        tracing::warn!(folder = %name, "a folder of an interrupted move overlaps a game's folder; nothing was removed");
        return Deletable::No;
    }
    Deletable::Yes(real)
}

/// Whether one path is the other or lies inside it.
fn nested(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

impl<F> Manager<F>
where
    F: HttpFetcher + Clone + Send + Sync + 'static,
{
    /// Deletes the old folder of a recovered move on a blocking thread, so
    /// the start does not wait for it. The folder is listed in `deleting`
    /// until the delete reports back, so shutdown waits for it and no game
    /// may take the folder meanwhile. `remove` does the deleting; the start
    /// passes [`relocate::remove_old`], tests pass fakes.
    pub(super) fn remove_old_folder_in_background(
        &mut self,
        old: PathBuf,
        remove: impl FnOnce(&Path) -> io::Result<()> + Send + 'static,
    ) {
        *self.deleting.entry(old.clone()).or_insert(0) += 1;
        let done = self.deleted_sender.clone();
        tokio::task::spawn_blocking(move || {
            match remove(&old) {
                Ok(()) => tracing::info!(
                    folder = %relocate::folder_name(&old),
                    "removed the old folder of a saved move"
                ),
                Err(error) => tracing::warn!(
                    folder = %relocate::folder_name(&old),
                    kind = %error.kind(),
                    "could not remove the old folder of a saved move"
                ),
            }
            // The manager only stops after every delete has reported.
            let _ = done.send(old);
        });
    }
}
