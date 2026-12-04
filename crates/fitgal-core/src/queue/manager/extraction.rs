//! The manager's side of extraction: when a game starts unpacking, how its
//! task is tracked and stopped, and what each way of ending does to the game.
//!
//! A run is a spawned task with its own cancel token and a progress channel.
//! Its entry stays in `Manager::extracting` until the task has reported back
//! on the `extract_finished` channel, so:
//!
//! - at most one run exists per game, and a new run never starts while an old
//!   one is still cleaning up its staging folder;
//! - a report is matched by game *and* run number, so a late report can never
//!   change the state of a newer run;
//! - a game being removed stays in the queue until its run has stopped;
//! - shutdown waits for every run, so no child process is left behind.
//!
//! The password is moved into the task and dropped when the run ends. It is
//! never stored in a [`Game`], never logged, and scrubbed from the failure
//! text before that text is kept.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{Manager, game_view};
use crate::download::HttpFetcher;
use crate::extract::fs_ops::{self, OUTPUT_DIR, STAGING_DIR};
use crate::extract::{
    DeleteMode, ExtractFailure, ExtractTarget, Extraction, Extractor, Password, RunOutcome,
    RunRequest, TrackedFile, archive_sets, run_extraction,
};
use crate::queue::api::QueueEvent;
use crate::queue::{FileId, Game, GameId, Origin};

/// Why a running extraction is being stopped. A stronger reason replaces a
/// weaker one: `Shutdown` < `Cancel` < `Reset` < `Redownload` < `Remove`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExtractStop {
    /// The app is shutting down; the game stays `Extracting` (saved as `Interrupted`).
    Shutdown,
    /// The user cancelled; a run that was already finished keeps its result.
    Cancel,
    /// A file of the game was removed: the game ends `NotStarted`.
    Reset,
    /// A file of the game is downloaded again: the game ends `NotStarted`,
    /// and starts again by itself if the files are all done by then.
    Redownload,
    /// The game is being removed.
    Remove {
        /// Also delete the unpacked files once the run has stopped.
        delete_output: bool,
    },
}

impl ExtractStop {
    fn strength(self) -> u8 {
        match self {
            ExtractStop::Shutdown => 0,
            ExtractStop::Cancel => 1,
            ExtractStop::Reset => 2,
            ExtractStop::Redownload => 3,
            ExtractStop::Remove { .. } => 4,
        }
    }

    /// The reason to keep when a second stop arrives before the task ended.
    fn or(self, other: ExtractStop) -> ExtractStop {
        match (self, other) {
            (
                ExtractStop::Remove {
                    delete_output: first,
                },
                ExtractStop::Remove {
                    delete_output: second,
                },
            ) => ExtractStop::Remove {
                delete_output: first || second,
            },
            _ if other.strength() > self.strength() => other,
            _ => self,
        }
    }
}

/// A game that has an extraction task.
pub(super) struct RunningExtraction {
    /// Tells a report of this run from a late report of an older one.
    pub(super) run: u64,
    /// Stops the task and kills its child process.
    pub(super) cancel: CancellationToken,
    /// The percentages the task reports.
    pub(super) progress: mpsc::UnboundedReceiver<u8>,
    /// The percent last published.
    pub(super) percent: u8,
    /// Why the task is being stopped, if it is.
    pub(super) stop: Option<ExtractStop>,
}

/// What an extraction task reports when it ends.
pub(super) struct ExtractFinished {
    pub(super) game: GameId,
    pub(super) run: u64,
    pub(super) outcome: RunOutcome,
}

/// Replaces every occurrence of the password in `message`.
pub(super) fn redact(message: &str, password: &Password) -> String {
    let secret = password.expose();
    if secret.is_empty() {
        message.to_string()
    } else {
        message.replace(secret, "***")
    }
}

/// Runs the extraction in its own task, so a panic inside it still ends in a
/// report instead of a game that stays `Extracting` forever.
async fn run_guarded(
    extractor: Arc<dyn Extractor>,
    request: RunRequest,
    progress: mpsc::UnboundedSender<u8>,
    cancel: CancellationToken,
) -> RunOutcome {
    let secret: Option<Password> = request.password.clone();
    let task =
        tokio::spawn(
            async move { run_extraction(extractor.as_ref(), request, progress, cancel).await },
        );
    let outcome = match task.await {
        Ok(outcome) => outcome,
        Err(error) => {
            // The panic payload is not printed: it could hold the command line.
            tracing::error!(
                panicked = error.is_panic(),
                "an extraction task ended abnormally"
            );
            RunOutcome::Failed {
                reason: ExtractFailure::Other,
                message: "The extraction stopped unexpectedly.".to_string(),
            }
        }
    };
    match (outcome, secret) {
        (RunOutcome::Failed { reason, message }, Some(secret)) => RunOutcome::Failed {
            reason,
            message: redact(&message, &secret),
        },
        (outcome, _) => outcome,
    }
}

impl<F> Manager<F>
where
    F: HttpFetcher + Clone + Send + Sync + 'static,
{
    // ----- starting -----

    /// A file turned `Done`: start unpacking if the settings and the game allow.
    /// Only a game that was never tried (`NotStarted`) starts by itself.
    pub(super) fn maybe_auto_extract(&mut self, game: GameId) {
        if !self.auto_extract {
            return;
        }
        let untouched: bool = self
            .games
            .iter()
            .find(|candidate| candidate.id == game)
            .is_some_and(|found| found.extraction == Extraction::NotStarted);
        if untouched {
            self.start_extraction(game, None);
        }
    }

    /// `Command::Extract`.
    pub(super) fn extract(&mut self, game: GameId, password: Option<Password>) {
        self.start_extraction(game, password);
    }

    /// Why the game may not start unpacking right now, if it may not.
    fn extract_refusal(&self, game_id: GameId) -> Option<&'static str> {
        if self.shutting_down {
            return Some("the queue is shutting down");
        }
        let Some(game) = self.games.iter().find(|game| game.id == game_id) else {
            return Some("unknown game");
        };
        if self.pending_game_removal.contains(&game_id) {
            return Some("the game is being removed");
        }
        if self.extracting.contains_key(&game_id) {
            return Some("an extraction is already running or still stopping");
        }
        // Nothing may write to the folder while it moves.
        if self.is_moving(game_id) {
            return Some("the game's folder is being moved");
        }
        if game.files.is_empty()
            || game
                .files
                .iter()
                .any(|file| file.status != crate::queue::FileStatus::Done)
        {
            return Some("not every file is done");
        }
        if game.extraction
            == (Extraction::Done {
                archives_removed: true,
            })
        {
            return Some("the archives were removed after the last extraction");
        }
        let names: Vec<String> = game
            .files
            .iter()
            .map(|file| file.link.filename().to_string())
            .collect();
        if archive_sets(&names).is_empty() {
            return Some("the game has no archive");
        }
        if self.deleting.contains_key(&game.folder.join(STAGING_DIR))
            || self.deleting.contains_key(&game.folder.join(OUTPUT_DIR))
        {
            return Some("an older cleanup of the game's output is still running");
        }
        None
    }

    /// Sets the game to `Extracting` and spawns the task. Ignored (with a
    /// debug line that never names the password) when [`Self::extract_refusal`] says so.
    fn start_extraction(&mut self, game_id: GameId, password: Option<Password>) {
        if let Some(reason) = self.extract_refusal(game_id) {
            tracing::debug!(reason, "extract ignored");
            return;
        }
        let target: ExtractTarget = self.extract_target;
        let Some(game) = self.games.iter_mut().find(|game| game.id == game_id) else {
            return;
        };
        let request = RunRequest {
            folder: game.folder.clone(),
            files: game
                .files
                .iter()
                .map(|file| TrackedFile {
                    name: file.link.filename().to_string(),
                    size: file.bytes_total,
                })
                .collect(),
            target,
            delete_archives: game.delete_archives,
            delete_mode: game.delete_mode,
            password,
        };
        game.extraction = Extraction::Extracting { percent: 0 };
        let view = game_view(game, self.moving.as_ref());
        self.dirty = true;
        self.emit(QueueEvent::GameChanged(view));

        self.next_extract_run += 1;
        let run: u64 = self.next_extract_run;
        let cancel = CancellationToken::new();
        let (progress_sender, progress) = mpsc::unbounded_channel();
        self.extracting.insert(
            game_id,
            RunningExtraction {
                run,
                cancel: cancel.clone(),
                progress,
                percent: 0,
                stop: None,
            },
        );
        let extractor: Arc<dyn Extractor> = Arc::clone(&self.extractor);
        let finished = self.extract_finished_sender.clone();
        tokio::spawn(async move {
            let outcome = run_guarded(extractor, request, progress_sender, cancel).await;
            // The manager only stops after every task has reported.
            let _ = finished.send(ExtractFinished {
                game: game_id,
                run,
                outcome,
            });
        });
    }

    // ----- stopping -----

    /// Cancels a game's run and records why. Returns false if it has none.
    fn stop_extraction(&mut self, game: GameId, reason: ExtractStop) -> bool {
        let Some(running) = self.extracting.get_mut(&game) else {
            return false;
        };
        running.stop = Some(match running.stop {
            None => reason,
            Some(existing) => existing.or(reason),
        });
        running.cancel.cancel();
        true
    }

    /// `Command::CancelExtract`.
    pub(super) fn cancel_extract(&mut self, game: GameId) {
        self.stop_extraction(game, ExtractStop::Cancel);
    }

    /// Shutdown: stops every run. The loop waits for their reports.
    pub(super) fn cancel_all_extractions(&mut self) {
        let games: Vec<GameId> = self.extracting.keys().copied().collect();
        for game in games {
            self.stop_extraction(game, ExtractStop::Shutdown);
        }
    }

    /// The game a file belongs to.
    fn game_of_file(&self, file: FileId) -> Option<GameId> {
        self.games
            .iter()
            .find(|game| game.files.iter().any(|candidate| candidate.id == file))
            .map(|game| game.id)
    }

    /// A file of the game is being downloaded again: its unpacked state is
    /// out of date, so a run stops and the game goes back to `NotStarted`.
    pub(super) fn reset_extraction_of_file(&mut self, file: FileId) {
        let Some(game) = self.game_of_file(file) else {
            return;
        };
        self.stop_extraction(game, ExtractStop::Redownload);
        self.set_extraction(game, Extraction::NotStarted);
    }

    /// Whole games are about to be removed: stop their runs, and with
    /// `delete_files` delete the unpacked output too (now, or right after the
    /// run has stopped).
    pub(super) fn extractions_before_game_removal(&mut self, games: &[GameId], delete_files: bool) {
        for &game in games {
            self.extraction_before_game_removal(game, delete_files);
        }
    }

    /// Files are about to leave `games` (each game loses at least one): a run
    /// is stopped with `Reset` and the game goes back to `NotStarted`, so the UI
    /// offers UNPACK again once the files are done. A finished `Done` stays as
    /// it is: the unpacked output on disk is still what it was. The output
    /// stays on disk either way. A game that is about to be dropped needs no
    /// state change.
    pub(super) fn extractions_before_file_removal(&mut self, games: &[GameId]) {
        for &game in games {
            let stopped = self.stop_extraction(game, ExtractStop::Reset);
            if stopped && !self.pending_game_removal.contains(&game) {
                self.set_extraction(game, Extraction::NotStarted);
            }
        }
    }

    /// A game gained files: its unpacked state is out of date. A run is
    /// stopped with `Reset` and the game goes back to `NotStarted`, so the UI
    /// offers UNPACK again once the files are done.
    pub(super) fn extraction_after_links_added(&mut self, game: GameId) {
        self.stop_extraction(game, ExtractStop::Reset);
        self.set_extraction(game, Extraction::NotStarted);
    }

    fn extraction_before_game_removal(&mut self, game_id: GameId, delete_files: bool) {
        let Some((folder, local)) = self
            .games
            .iter()
            .find(|game| game.id == game_id)
            .map(|game| (game.folder.clone(), game.origin == Some(Origin::Local)))
        else {
            return;
        };
        // A local game's folder is the user's own install: it is never
        // deleted, whatever the caller asked for.
        let delete_files: bool = delete_files && !local;
        let stopping = self.stop_extraction(
            game_id,
            ExtractStop::Remove {
                delete_output: delete_files,
            },
        );
        if !stopping && delete_files {
            // Not tied to `extract_target`: see `remove_output_in_background`.
            self.remove_output_in_background(folder);
        }
    }

    // ----- finishing -----

    /// An extraction task reported back. A report that does not match the
    /// game's current run (a removed game, an older run) is ignored.
    pub(super) fn handle_extract_finished(&mut self, done: ExtractFinished) {
        let current = self.extracting.get(&done.game).map(|running| running.run);
        if current != Some(done.run) {
            tracing::debug!(run = done.run, "a stale extraction report was ignored");
            return;
        }
        let Some(mut running) = self.extracting.remove(&done.game) else {
            return;
        };
        let stop: Option<ExtractStop> = running.stop;
        let game_id: GameId = done.game;

        // Catch up first, so the last percent is published before the result.
        if matches!(done.outcome, RunOutcome::Done { .. }) {
            let latest = drain_latest(&mut running.progress);
            if let Some(percent) = latest.filter(|percent| *percent != running.percent) {
                self.publish_percent(game_id, percent);
            }
        }

        if let Some(ExtractStop::Remove { delete_output }) = stop {
            // The game is still here: its removal waited for this report.
            if delete_output
                && let Some(folder) = self
                    .games
                    .iter()
                    .find(|game| game.id == game_id)
                    .map(|game| game.folder.clone())
            {
                // Not tied to `extract_target`: see `remove_output_in_background`.
                self.remove_output_in_background(folder);
            }
            self.finish_game_removals();
            return;
        }

        let next: Option<Extraction> = match (done.outcome, stop) {
            (
                RunOutcome::Done { .. } | RunOutcome::Failed { .. },
                Some(ExtractStop::Reset | ExtractStop::Redownload),
            )
            | (
                RunOutcome::Cancelled,
                Some(ExtractStop::Cancel | ExtractStop::Reset | ExtractStop::Redownload),
            ) => Some(Extraction::NotStarted),
            (RunOutcome::Done { archives_removed }, _) => {
                Some(Extraction::Done { archives_removed })
            }
            (RunOutcome::Failed { reason, message }, _) => {
                Some(Extraction::Failed { reason, message })
            }
            // Kept as it is: `Extracting` is saved as `Interrupted`.
            (RunOutcome::Cancelled, Some(ExtractStop::Shutdown)) => None,
            (RunOutcome::Cancelled, None) => {
                tracing::warn!("an extraction was cancelled without a reason");
                Some(Extraction::NotStarted)
            }
            // Handled above; the arm only completes the match.
            (_, Some(ExtractStop::Remove { .. })) => None,
        };
        if let Some(next) = next {
            self.set_extraction(game_id, next);
        }
        if stop == Some(ExtractStop::Redownload) {
            // The files may have finished downloading again while the old run stopped.
            self.maybe_auto_extract(game_id);
        }
        // A removal that covered every file of the game waited for this
        // report too (it is a no-op for any other game).
        self.finish_game_removals();
    }

    // ----- state -----

    /// Sets a game's extraction state, saves it and tells the listeners.
    fn set_extraction(&mut self, game_id: GameId, next: Extraction) {
        let Some(game) = self.games.iter_mut().find(|game| game.id == game_id) else {
            return;
        };
        if game.extraction == next {
            return;
        }
        game.extraction = next;
        let view = game_view(game, self.moving.as_ref());
        self.dirty = true;
        self.emit(QueueEvent::GameChanged(view));
    }

    /// Writes a percent into a game that is still `Extracting` and publishes it.
    fn publish_percent(&mut self, game_id: GameId, percent: u8) {
        let Some(game) = self.games.iter_mut().find(|game| game.id == game_id) else {
            return;
        };
        if !matches!(game.extraction, Extraction::Extracting { .. }) {
            return;
        }
        game.extraction = Extraction::Extracting { percent };
        if let Some(running) = self.extracting.get_mut(&game_id) {
            running.percent = percent;
        }
        self.emit(QueueEvent::ExtractProgress {
            game: game_id,
            percent,
        });
    }

    /// The 250 ms tick: copies each run's newest percent into its game and
    /// publishes it, only when it changed.
    pub(super) fn poll_extract_progress(&mut self) {
        let ids: Vec<GameId> = self.extracting.keys().copied().collect();
        for id in ids {
            let Some(running) = self.extracting.get_mut(&id) else {
                continue;
            };
            let latest = drain_latest(&mut running.progress);
            if let Some(percent) = latest.filter(|percent| *percent != running.percent) {
                self.publish_percent(id, percent);
            }
        }
    }

    /// `Command::SetGameDeleteArchives`.
    pub(super) fn set_game_delete_archives(&mut self, game_id: GameId, delete_archives: bool) {
        let Some(game) = self.games.iter_mut().find(|game| game.id == game_id) else {
            return;
        };
        if game.delete_archives == delete_archives {
            return;
        }
        game.delete_archives = delete_archives;
        let view = game_view(game, self.moving.as_ref());
        self.dirty = true;
        self.emit(QueueEvent::GameChanged(view));
    }

    /// `Command::SetGameDeleteMode`.
    pub(super) fn set_game_delete_mode(&mut self, game_id: GameId, mode: DeleteMode) {
        let Some(game) = self.games.iter_mut().find(|game| game.id == game_id) else {
            return;
        };
        if game.delete_mode == mode {
            return;
        }
        game.delete_mode = mode;
        let view = game_view(game, self.moving.as_ref());
        self.dirty = true;
        self.emit(QueueEvent::GameChanged(view));
    }

    // ----- cleanup of leftovers -----

    /// At start: a game left `Interrupted` in subfolder mode may have a half
    /// written `extracted.partial`. It is deleted in the background; the queue
    /// does not wait for it, but an extract of that game waits for it.
    pub(super) fn discard_stale_staging(&mut self) {
        if self.extract_target != ExtractTarget::Subfolder {
            return;
        }
        let folders: Vec<PathBuf> = self
            .games
            .iter()
            .filter(|game: &&Game| game.extraction == Extraction::Interrupted)
            .map(|game| game.folder.clone())
            .collect();
        for folder in folders {
            let key = folder.join(STAGING_DIR);
            self.cleanup_in_background(key, move || fs_ops::discard_staging(&folder));
        }
    }

    /// Deletes a removed game's `extracted` folder (and any staging folder).
    /// Both are removed whatever the current `extract_target` is: the target
    /// may have changed since the output was made, and a removed game's
    /// output should not be left behind.
    fn remove_output_in_background(&mut self, folder: PathBuf) {
        let key = folder.join(OUTPUT_DIR);
        self.cleanup_in_background(key, move || fs_ops::remove_output_dir(&folder));
    }

    /// Runs a file-system job on the blocking pool. `key` is remembered in
    /// `deleting` until the job reports back, so shutdown waits for it.
    fn cleanup_in_background(
        &mut self,
        key: PathBuf,
        job: impl FnOnce() -> io::Result<()> + Send + 'static,
    ) {
        *self.deleting.entry(key.clone()).or_insert(0) += 1;
        let done = self.deleted_sender.clone();
        tokio::spawn(async move {
            match tokio::task::spawn_blocking(job).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => tracing::warn!(%error, "could not clean up extraction output"),
                Err(error) => tracing::warn!(%error, "the cleanup task failed"),
            }
            let _ = done.send(key);
        });
    }
}

/// The newest percent waiting in the channel, if any.
fn drain_latest(progress: &mut mpsc::UnboundedReceiver<u8>) -> Option<u8> {
    let mut latest = None;
    while let Ok(percent) = progress.try_recv() {
        latest = Some(percent);
    }
    latest
}
