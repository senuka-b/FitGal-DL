//! Which queued files get a download slot next, and which running files stop
//! when the slot limit is lowered.
//!
//! Two pure functions, so the rules (slot limit, order, the pause while a
//! click is awaited) are easy to test.

use std::collections::HashSet;

use super::{File, FileId, FileStatus, Game};

/// The queued files to start now.
///
/// - Nothing while `resolver_waiting` is true: a human must click first, and
///   starting more files would only queue more clicks.
/// - Otherwise up to `max_concurrent - running` files, taking games in the
///   order they were added and files in the order they were pasted.
/// - If `running` is already at or above `max_concurrent`, nothing starts.
///   (Stopping the extra files is [`pick_to_stop`]'s job.)
pub fn pick_next(
    games: &[Game],
    running: usize,
    max_concurrent: usize,
    resolver_waiting: bool,
) -> Vec<FileId> {
    if resolver_waiting {
        return Vec::new();
    }
    let free_slots: usize = max_concurrent.saturating_sub(running);
    games
        .iter()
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
        assert_eq!(pick_next(&games, 0, 2, false).len(), 2);
        assert_eq!(pick_next(&games, 1, 2, false).len(), 1);
        assert_eq!(pick_next(&games, 2, 2, false).len(), 0);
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

        assert_eq!(pick_next(&games, 0, 8, false), expected);
    }

    #[test]
    fn skips_files_that_are_not_queued() {
        let mut files = queued(3);
        files[0].status = FileStatus::Paused;
        files[1].status = FileStatus::Done;
        let wanted: FileId = files[2].id;

        assert_eq!(pick_next(&[game(files)], 0, 3, false), vec![wanted]);
    }

    #[test]
    fn picks_nothing_while_the_resolver_waits() {
        let games = vec![game(queued(3))];
        assert!(pick_next(&games, 0, 3, true).is_empty());
    }

    #[test]
    fn picks_nothing_after_max_concurrent_is_lowered_below_running() {
        let games = vec![game(queued(3))];
        assert!(pick_next(&games, 3, 1, false).is_empty());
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
}
