//! Editing a game's files in one step (`Command::EditFiles`, spec 4.3, 6a).
//!
//! The edit removes files (and deletes them from disk), adds links as new
//! `Paused` files and replaces the game's left-out list. It is all or nothing:
//! every check runs first and changes nothing, so a refusal leaves the files
//! on disk, their statuses, the left-out list and the save flag as they were.
//! Only then does the manager act, and a deletion that fails on disk later is
//! best effort in the background, as for any other removal.

use std::collections::HashSet;

use super::{LinkClash, Manager, StopIntent, game_view};
use crate::download::HttpFetcher;
use crate::links::ParsedLink;
use crate::queue::api::{EditFilesError, EditedFiles, QueueEvent};
use crate::queue::{File, FileId, FileStatus, Game, GameId, Origin};

impl<F> Manager<F>
where
    F: HttpFetcher + Clone + Send + Sync + 'static,
{
    /// Applies an edit of a game's files (`Command::EditFiles`).
    ///
    /// Checks, in this order, each changing nothing: the game exists and is
    /// not marked for removal; it is not a local game; its folder is not
    /// moving; every file in `remove` belongs to it; at least one file would
    /// stay (a file already stopping for a removal does not count as staying,
    /// and `add` counts only links the game does not hold); no link of `add`
    /// is held by another game or listed twice, and no new file name matches
    /// a kept one. Checks 1-3 run even for an empty edit.
    ///
    /// Then the new files are appended `Paused`, the removed files go through
    /// [`Manager::remove_files`] with `delete_files: true` (a running file is
    /// stopped first), the extraction is reset when files were added, and the
    /// left-out list is replaced by its normal form: without links in `add`,
    /// links the game holds after the edit, links another game holds, and
    /// repeats (first one wins, order kept). One final `GameChanged` goes out.
    ///
    /// The new files are appended *before* the removal so that a game whose
    /// every held file is replaced is never marked for removal by
    /// `remove_files`; the result in the list is the same.
    ///
    /// An edit that changes nothing returns `Ok` with nothing added or
    /// removed, marks no save and sends no event.
    pub(super) fn edit_files(
        &mut self,
        game_id: GameId,
        add: Vec<ParsedLink>,
        remove: Vec<FileId>,
        left_out: Vec<ParsedLink>,
    ) -> Result<EditedFiles, EditFilesError> {
        let game: &Game = self
            .games
            .iter()
            .find(|game| game.id == game_id)
            .ok_or(EditFilesError::GameNotFound)?;
        // A marked game never regains files.
        if self.pending_game_removal.contains(&game_id) {
            return Err(EditFilesError::GameNotFound);
        }
        if matches!(game.origin, Some(Origin::Local)) {
            return Err(EditFilesError::LocalGame);
        }
        if self.is_moving(game_id) {
            return Err(EditFilesError::Moving);
        }

        // Check 4: every file belongs to the game. Repeats count once.
        let mut remove_set: HashSet<FileId> = HashSet::new();
        let mut removed: Vec<FileId> = Vec::new();
        for id in remove {
            if !game.files.iter().any(|file| file.id == id) {
                return Err(EditFilesError::FileNotFound);
            }
            if remove_set.insert(id) {
                removed.push(id);
            }
        }

        // Check 5: something stays.
        let held: HashSet<&str> = game.files.iter().map(|file| file.link.file_id()).collect();
        let keeps_a_file: bool = game.files.iter().any(|file| {
            !remove_set.contains(&file.id)
                && !matches!(
                    self.running.get(&file.id).and_then(|running| running.stop),
                    Some(StopIntent::Remove { .. })
                )
        });
        let adds_a_file: bool = add.iter().any(|link| !held.contains(link.file_id()));
        if !keeps_a_file && !adds_a_file {
            return Err(EditFilesError::NoFilesLeft);
        }

        // Check 6: the links.
        let add_ids: HashSet<String> = add.iter().map(|link| link.file_id().to_string()).collect();
        let (fresh, _skipped) =
            self.new_links(game, add, &remove_set)
                .map_err(|clash| match clash {
                    LinkClash::DuplicateLink => EditFilesError::DuplicateLink,
                    LinkClash::DuplicateFilename => EditFilesError::DuplicateFilename,
                })?;

        // The saved list never holds what the load rule would drop.
        let mut taken: HashSet<String> = game
            .files
            .iter()
            .filter(|file| !remove_set.contains(&file.id))
            .map(|file| file.link.file_id().to_string())
            .chain(fresh.iter().map(|link| link.file_id().to_string()))
            .collect();
        taken.extend(
            self.games
                .iter()
                .filter(|other| other.id != game_id)
                .flat_map(|other| other.files.iter())
                .map(|file| file.link.file_id().to_string()),
        );
        let left_out: Vec<ParsedLink> = left_out
            .into_iter()
            .filter(|link| {
                !add_ids.contains(link.file_id()) && taken.insert(link.file_id().to_string())
            })
            .collect();

        if fresh.is_empty() && removed.is_empty() && left_out == game.left_out {
            return Ok(EditedFiles {
                added: Vec::new(),
                removed: 0,
            });
        }

        // Every check has passed; from here on the edit is applied.
        let added: Vec<FileId> = {
            let Some(game) = self.games.iter_mut().find(|game| game.id == game_id) else {
                return Err(EditFilesError::GameNotFound);
            };
            fresh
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
                .collect()
        };
        let removed_count: usize = removed.len();
        if !removed.is_empty() {
            self.remove_files(removed, true);
        }
        if !added.is_empty() {
            self.extraction_after_links_added(game_id);
        }
        if let Some(game) = self.games.iter_mut().find(|game| game.id == game_id) {
            game.left_out = left_out;
        }
        self.dirty = true;
        tracing::info!(
            added = added.len(),
            removed = removed_count,
            "edited a game's files"
        );
        if let Some(game) = self.games.iter().find(|game| game.id == game_id) {
            self.emit(QueueEvent::GameChanged(game_view(
                game,
                self.moving.as_ref(),
            )));
        }
        Ok(EditedFiles {
            added,
            removed: removed_count,
        })
    }
}
