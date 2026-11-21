//! Which queued files get a download slot next.
//!
//! One pure function, so the rules (slot limit, order, the pause while a
//! click is awaited) are easy to test.

use super::{FileId, FileStatus, Game};

/// The queued files to start now.
///
/// - Nothing while `resolver_waiting` is true: a human must click first, and
///   starting more files would only queue more clicks.
/// - Otherwise up to `max_concurrent - running` files, taking games in the
///   order they were added and files in the order they were pasted.
/// - If `running` is already at or above `max_concurrent` (the limit was just
///   lowered), nothing starts; running files are never stopped.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::File;
    use crate::queue::test_support::{file, game};

    fn queued(count: usize) -> Vec<File> {
        (0..count).map(|_| file(FileStatus::Queued)).collect()
    }

    fn ids(files: &[File]) -> Vec<FileId> {
        files.iter().map(|file| file.id).collect()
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
}
