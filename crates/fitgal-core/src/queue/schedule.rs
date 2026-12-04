//! Which queued files get a download slot next, which running files stop
//! when the slot limit is lowered, and what the download window does to files.
//!
//! Three pure functions, so the rules (slot limit, order, the pause while a
//! click is awaited, the game being moved, the window) are easy to test.

use std::collections::HashSet;

use super::{File, FileId, FileStatus, Game, GameId};
use crate::window::Schedule;

/// What the download window wants done to one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowAction {
    /// A waiting file goes back to the queue.
    Queue,
    /// A waiting file becomes paused (the window was switched off).
    Pause,
    /// A queued file waits for the next window.
    Wait,
    /// A running file is stopped and then waits for the next window.
    Defer,
}

/// What the window rules want done now, file by file.
///
/// `window_open` is `schedule.is_open(now)`; `stopping` holds the running
/// files that already have a stop intent.
///
/// - An unscheduled game: a waiting file is queued.
/// - A scheduled game with the schedule switched off: a waiting file is paused.
/// - A scheduled game with the schedule on and the window open: a waiting
///   file is queued.
/// - A scheduled game with the schedule on and the window closed: a queued
///   file waits, and a running file that has no stop intent is deferred
///   (`Verifying` files are left to finish).
pub fn pick_window_changes(
    games: &[Game],
    schedule: &Schedule,
    window_open: bool,
    stopping: &HashSet<FileId>,
) -> Vec<(FileId, WindowAction)> {
    let mut changes: Vec<(FileId, WindowAction)> = Vec::new();
    for game in games {
        let gated_and_closed: bool = game.scheduled && schedule.enabled && !window_open;
        for file in &game.files {
            let action: Option<WindowAction> = match file.status {
                FileStatus::WaitingForSchedule if !game.scheduled => Some(WindowAction::Queue),
                FileStatus::WaitingForSchedule if !schedule.enabled => Some(WindowAction::Pause),
                FileStatus::WaitingForSchedule if window_open => Some(WindowAction::Queue),
                FileStatus::Queued if gated_and_closed => Some(WindowAction::Wait),
                FileStatus::Verifying => None,
                status if status.is_active() && gated_and_closed => {
                    (!stopping.contains(&file.id)).then_some(WindowAction::Defer)
                }
                _ => None,
            };
            if let Some(action) = action {
                changes.push((file.id, action));
            }
        }
    }
    changes
}

/// The queued files to start now.
///
/// - Nothing while `resolver_waiting` is true: a human must click first, and
///   starting more files would only queue more clicks.
/// - Otherwise up to `max_concurrent - running` files, taking games in the
///   order they were added and files in the order they were pasted.
/// - Never a file of `skip`, the game whose folder is being moved; its files
///   do not take a slot from the other games either.
/// - If `running` is already at or above `max_concurrent`, nothing starts.
///   (Stopping the extra files is [`pick_to_stop`]'s job.)
pub fn pick_next(
    games: &[Game],
    running: usize,
    max_concurrent: usize,
    resolver_waiting: bool,
    skip: Option<GameId>,
) -> Vec<FileId> {
    if resolver_waiting {
        return Vec::new();
    }
    let free_slots: usize = max_concurrent.saturating_sub(running);
    games
        .iter()
        .filter(|game| Some(game.id) != skip)
        .flat_map(|game| game.files.iter())
        .filter(|file| file.status == FileStatus::Queued)
        .map(|file| file.id)
        .take(free_slots)
        .collect()
}

/// The running files to stop because `max_concurrent` was lowered.
///
/// Running means active and not in `stopping` (files that already have a stop
/// intent are neither counted nor picked again). If more run than allowed,
/// `running - max_concurrent` files are chosen:
///
/// 1. files that move no bytes first (`Retrying`, `WaitingForUser`, `Resolving`),
///    then `Downloading` ones;
/// 2. within each group, the file last in queue order first, the exact reverse
///    of [`pick_next`], so the earliest files keep running;
/// 3. `Verifying` files are never stopped, so the queue may run over the limit
///    for a moment.
pub fn pick_to_stop(
    games: &[Game],
    stopping: &HashSet<FileId>,
    max_concurrent: usize,
) -> Vec<FileId> {
    let running: Vec<&File> = games
        .iter()
        .flat_map(|game| game.files.iter())
        .filter(|file| file.status.is_active() && !stopping.contains(&file.id))
        .collect();
    let excess: usize = running.len().saturating_sub(max_concurrent);

    let not_moving_bytes = |file: &File| {
        matches!(
            file.status,
            FileStatus::Retrying { .. } | FileStatus::WaitingForUser | FileStatus::Resolving
        )
    };
    let downloading = |file: &File| file.status == FileStatus::Downloading;

    let first_group = running
        .iter()
        .rev()
        .copied()
        .filter(|f| not_moving_bytes(f));
    let second_group = running.iter().rev().copied().filter(|f| downloading(f));
    first_group
        .chain(second_group)
        .map(|file| file.id)
        .take(excess)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::test_support::{file, game};

    fn queued(count: usize) -> Vec<File> {
        (0..count).map(|_| file(FileStatus::Queued)).collect()
    }

    fn ids(files: &[File]) -> Vec<FileId> {
        files.iter().map(|file| file.id).collect()
    }

    fn with_statuses(statuses: &[FileStatus]) -> Vec<File> {
        statuses.iter().map(|status| file(*status)).collect()
    }

    #[test]
    fn never_exceeds_max_concurrent() {
        let games = vec![game(queued(5))];
        assert_eq!(pick_next(&games, 0, 2, false, None).len(), 2);
        assert_eq!(pick_next(&games, 1, 2, false, None).len(), 1);
        assert_eq!(pick_next(&games, 2, 2, false, None).len(), 0);
    }

    #[test]
    fn picks_games_in_add_order_then_files_in_paste_order() {
        let first = game(queued(2));
        let second = game(queued(2));
        let expected: Vec<FileId> = ids(&first.files)
            .into_iter()
            .chain(ids(&second.files))
            .collect();
        let games = vec![first, second];

        assert_eq!(pick_next(&games, 0, 8, false, None), expected);
    }

    #[test]
    fn skips_files_that_are_not_queued() {
        let mut files = queued(3);
        files[0].status = FileStatus::Paused;
        files[1].status = FileStatus::Done;
        let wanted: FileId = files[2].id;

        assert_eq!(pick_next(&[game(files)], 0, 3, false, None), vec![wanted]);
    }

    #[test]
    fn picks_nothing_while_the_resolver_waits() {
        let games = vec![game(queued(3))];
        assert!(pick_next(&games, 0, 3, true, None).is_empty());
    }

    #[test]
    fn picks_nothing_after_max_concurrent_is_lowered_below_running() {
        let games = vec![game(queued(3))];
        assert!(pick_next(&games, 3, 1, false, None).is_empty());
    }

    #[test]
    fn skips_the_game_being_moved_without_using_its_slots() {
        let moving = game(queued(2));
        let other = game(queued(1));
        let (skipped, wanted) = (moving.id, other.files[0].id);
        let games = vec![moving, other];

        assert_eq!(pick_next(&games, 0, 1, false, Some(skipped)), vec![wanted]);
    }

    #[test]
    fn stops_nothing_when_within_the_limit() {
        let files = with_statuses(&[FileStatus::Downloading, FileStatus::Resolving]);
        let games = vec![game(files)];

        assert!(pick_to_stop(&games, &HashSet::new(), 2).is_empty());
        assert!(pick_to_stop(&games, &HashSet::new(), 5).is_empty());
    }

    #[test]
    fn stops_files_not_moving_bytes_before_downloading_ones() {
        // Queue order: downloading, retrying, downloading, waiting, resolving.
        let files = with_statuses(&[
            FileStatus::Downloading,
            FileStatus::Retrying { attempt: 2 },
            FileStatus::Downloading,
            FileStatus::WaitingForUser,
            FileStatus::Resolving,
        ]);
        let expected: Vec<FileId> = vec![files[4].id, files[3].id, files[1].id];
        let games = vec![game(files)];

        assert_eq!(pick_to_stop(&games, &HashSet::new(), 2), expected);
    }

    #[test]
    fn stops_downloading_files_after_the_others_run_out() {
        let files = with_statuses(&[
            FileStatus::Downloading,
            FileStatus::Downloading,
            FileStatus::Resolving,
        ]);
        let expected: Vec<FileId> = vec![files[2].id, files[1].id];
        let games = vec![game(files)];

        assert_eq!(pick_to_stop(&games, &HashSet::new(), 1), expected);
    }

    #[test]
    fn stops_the_latest_in_queue_order_first() {
        let first = game(with_statuses(&[
            FileStatus::Downloading,
            FileStatus::Downloading,
        ]));
        let second = game(with_statuses(&[FileStatus::Downloading]));
        let expected: Vec<FileId> = vec![second.files[0].id, first.files[1].id];
        let games = vec![first, second];

        assert_eq!(pick_to_stop(&games, &HashSet::new(), 1), expected);
    }

    #[test]
    fn never_stops_a_verifying_file() {
        let files = with_statuses(&[
            FileStatus::Downloading,
            FileStatus::Verifying,
            FileStatus::Verifying,
        ]);
        let downloading: FileId = files[0].id;
        let games = vec![game(files)];

        // Three run, one is allowed: only the downloading file can go.
        assert_eq!(pick_to_stop(&games, &HashSet::new(), 1), vec![downloading]);
        // Only verifying files over the limit: nothing to stop.
        let only_verifying = vec![game(with_statuses(&[
            FileStatus::Verifying,
            FileStatus::Verifying,
        ]))];
        assert!(pick_to_stop(&only_verifying, &HashSet::new(), 1).is_empty());
    }

    #[test]
    fn files_already_stopping_are_not_counted_or_picked() {
        let files = with_statuses(&[
            FileStatus::Downloading,
            FileStatus::Downloading,
            FileStatus::Downloading,
        ]);
        let stopping: HashSet<FileId> = HashSet::from([files[2].id]);
        let expected: Vec<FileId> = vec![files[1].id];
        let games = vec![game(files)];

        // Two files still run; one must go, and it is not the one already stopping.
        assert_eq!(pick_to_stop(&games, &stopping, 1), expected);
        // The limit is already met by the two that remain.
        assert!(pick_to_stop(&games, &stopping, 2).is_empty());
    }

    // --- pick_window_changes ---

    fn enabled() -> Schedule {
        Schedule {
            enabled: true,
            ..Schedule::default()
        }
    }

    fn scheduled_game(statuses: &[FileStatus]) -> Game {
        let mut scheduled = game(with_statuses(statuses));
        scheduled.scheduled = true;
        scheduled
    }

    fn changes(
        game: Game,
        schedule: &Schedule,
        open: bool,
        stopping: &HashSet<FileId>,
    ) -> Vec<WindowAction> {
        pick_window_changes(&[game], schedule, open, stopping)
            .into_iter()
            .map(|(_, action)| action)
            .collect()
    }

    #[test]
    fn an_unscheduled_game_gets_its_waiting_files_queued_whatever_the_window_says() {
        let none = HashSet::new();
        for (schedule, open) in [
            (enabled(), false),
            (enabled(), true),
            (Schedule::default(), false),
        ] {
            let unscheduled = game(with_statuses(&[
                FileStatus::WaitingForSchedule,
                FileStatus::Queued,
                FileStatus::Downloading,
            ]));
            assert_eq!(
                changes(unscheduled, &schedule, open, &none),
                vec![WindowAction::Queue]
            );
        }
    }

    #[test]
    fn a_scheduled_game_with_the_schedule_off_gets_its_waiting_files_paused() {
        let game = scheduled_game(&[FileStatus::WaitingForSchedule, FileStatus::Queued]);
        let off = Schedule::default();
        assert_eq!(
            changes(game, &off, false, &HashSet::new()),
            vec![WindowAction::Pause]
        );
    }

    #[test]
    fn an_open_window_queues_waiting_files_and_leaves_the_rest() {
        let game = scheduled_game(&[
            FileStatus::WaitingForSchedule,
            FileStatus::Queued,
            FileStatus::Downloading,
            FileStatus::Paused,
        ]);
        assert_eq!(
            changes(game, &enabled(), true, &HashSet::new()),
            vec![WindowAction::Queue]
        );
    }

    #[test]
    fn a_closed_window_parks_queued_files_and_defers_running_ones() {
        let game = scheduled_game(&[
            FileStatus::Queued,
            FileStatus::Downloading,
            FileStatus::Resolving,
            FileStatus::WaitingForUser,
            FileStatus::Retrying { attempt: 2 },
            FileStatus::WaitingForSchedule,
            FileStatus::Paused,
            FileStatus::Done,
        ]);
        assert_eq!(
            changes(game, &enabled(), false, &HashSet::new()),
            vec![
                WindowAction::Wait,
                WindowAction::Defer,
                WindowAction::Defer,
                WindowAction::Defer,
                WindowAction::Defer,
            ]
        );
    }

    #[test]
    fn a_closed_window_does_not_stop_a_verifying_file_or_one_already_stopping() {
        let game = scheduled_game(&[FileStatus::Verifying, FileStatus::Downloading]);
        let stopping: HashSet<FileId> = HashSet::from([game.files[1].id]);
        assert!(changes(game, &enabled(), false, &stopping).is_empty());
    }

    #[test]
    fn a_scheduled_game_is_not_gated_while_the_schedule_is_off() {
        let game = scheduled_game(&[FileStatus::Queued, FileStatus::Downloading]);
        assert!(changes(game, &Schedule::default(), false, &HashSet::new()).is_empty());
    }
}
