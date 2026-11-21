//! The file state machine, the game status and the restart rule.
//!
//! Everything here is a pure function: it takes values and returns values, so
//! the manager can use it without any I/O and the tests need no setup.

use serde::Serialize;

use super::{FailReason, File, FileStatus};
use crate::download::Phase;

/// Something that can happen to a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileEvent {
    /// The scheduler gave the file a download slot.
    Scheduled,
    /// The engine moved to another [`Phase`].
    PhaseChanged(Phase),
    /// The resolver needs a human click for this file.
    ResolverWaiting,
    /// The resolver no longer waits for a click.
    ResolverDone,
    /// The download task ended with a verified file.
    Finished,
    /// The download task ended with an error.
    Failed(FailReason),
    /// The user paused the file, or its task stopped after a pause.
    Paused,
    /// The user resumed a paused file.
    Start,
    /// The user retries a failed file.
    Retry,
    /// The task was stopped because `max_concurrent` was lowered; the file
    /// waits for a slot again instead of pausing.
    Requeued,
    /// Redownload: the files are deleted and the file starts from scratch.
    Reset,
}

/// The status a file gets when `event` happens, or `None` if the event does
/// not apply to that status and must be ignored.
///
/// Resetting the attempt counter and the error text on `Retry` and `Reset` is
/// the manager's job; this function only returns the next status.
pub fn apply(status: &FileStatus, event: &FileEvent) -> Option<FileStatus> {
    match (status, event) {
        (FileStatus::Queued, FileEvent::Scheduled) => Some(FileStatus::Resolving),

        // While a click is awaited, the engine's phase stays `Resolving`; only
        // the resolver's own signal may end the wait.
        (FileStatus::WaitingForUser, FileEvent::PhaseChanged(Phase::Resolving)) => None,
        (current, FileEvent::PhaseChanged(phase)) if current.is_active() => {
            Some(status_for_phase(*phase))
        }

        (FileStatus::Resolving, FileEvent::ResolverWaiting) => Some(FileStatus::WaitingForUser),
        (FileStatus::WaitingForUser, FileEvent::ResolverDone) => Some(FileStatus::Resolving),

        (current, FileEvent::Finished) if current.is_active() => Some(FileStatus::Done),
        (current, FileEvent::Failed(reason)) if current.is_active() => {
            Some(FileStatus::Failed(*reason))
        }

        (current, FileEvent::Paused) if current.is_active() => Some(FileStatus::Paused),
        (FileStatus::Queued, FileEvent::Paused) => Some(FileStatus::Paused),

        (FileStatus::Paused, FileEvent::Start) => Some(FileStatus::Queued),
        (FileStatus::Failed(_), FileEvent::Retry) => Some(FileStatus::Queued),
        (current, FileEvent::Requeued) if current.is_active() => Some(FileStatus::Queued),

        (_, FileEvent::Reset) => Some(FileStatus::Queued),

        _ => None,
    }
}

/// The active status that shows an engine phase.
fn status_for_phase(phase: Phase) -> FileStatus {
    match phase {
        Phase::Resolving => FileStatus::Resolving,
        Phase::Downloading => FileStatus::Downloading,
        Phase::Verifying => FileStatus::Verifying,
        Phase::Retrying { attempt } => FileStatus::Retrying { attempt },
    }
}

/// The one status a game shows, worked out from its files (never stored).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum GameStatus {
    /// At least one file needs a click.
    WaitingForUser,
    /// At least one file is resolving, downloading or verifying.
    Active,
    /// Nothing is active, but at least one file waits to retry.
    Retrying,
    /// Nothing is active or retrying, and `count` files failed.
    Failed {
        /// How many files failed.
        count: usize,
    },
    /// Nothing above, and at least one file is paused.
    Paused,
    /// Nothing above, and at least one file is queued.
    Queued,
    /// Every file is done (also true for a game with no files).
    Done,
}

/// The game status for `files`, from the highest precedence down:
/// waiting for the user, active, retrying, failed, paused, queued, done.
pub fn game_status(files: &[File]) -> GameStatus {
    let any = |wanted: fn(&FileStatus) -> bool| files.iter().any(|file| wanted(&file.status));

    if any(|status| matches!(status, FileStatus::WaitingForUser)) {
        return GameStatus::WaitingForUser;
    }
    if any(|status| {
        matches!(
            status,
            FileStatus::Resolving | FileStatus::Downloading | FileStatus::Verifying
        )
    }) {
        return GameStatus::Active;
    }
    if any(|status| matches!(status, FileStatus::Retrying { .. })) {
        return GameStatus::Retrying;
    }
    let failed: usize = files
        .iter()
        .filter(|file| matches!(file.status, FileStatus::Failed(_)))
        .count();
    if failed > 0 {
        return GameStatus::Failed { count: failed };
    }
    if any(|status| matches!(status, FileStatus::Paused)) {
        return GameStatus::Paused;
    }
    if any(|status| matches!(status, FileStatus::Queued)) {
        return GameStatus::Queued;
    }
    GameStatus::Done
}

/// The status a file has after the app restarts (FR-23): nothing may start
/// by itself, so an active file (its task is gone) and a `Queued` file (the
/// scheduler would start it) both become `Paused`. Other statuses are kept.
pub fn status_after_restart(status: &FileStatus) -> FileStatus {
    if status.is_active() || *status == FileStatus::Queued {
        FileStatus::Paused
    } else {
        *status
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::test_support::file;

    const ACTIVE: [FileStatus; 5] = [
        FileStatus::Resolving,
        FileStatus::WaitingForUser,
        FileStatus::Downloading,
        FileStatus::Verifying,
        FileStatus::Retrying { attempt: 2 },
    ];

    fn failed() -> FileStatus {
        FileStatus::Failed(FailReason::Network)
    }

    // --- apply: one test per row of the transition table ---

    #[test]
    fn queued_file_becomes_resolving_when_scheduled() {
        let next = apply(&FileStatus::Queued, &FileEvent::Scheduled);
        assert_eq!(next, Some(FileStatus::Resolving));
    }

    #[test]
    fn scheduling_only_applies_to_queued_files() {
        for status in ACTIVE
            .iter()
            .chain(&[FileStatus::Paused, failed(), FileStatus::Done])
        {
            assert_eq!(apply(status, &FileEvent::Scheduled), None, "{status:?}");
        }
    }

    #[test]
    fn phase_changes_move_an_active_file_to_the_matching_status() {
        let cases = [
            (Phase::Resolving, FileStatus::Resolving),
            (Phase::Downloading, FileStatus::Downloading),
            (Phase::Verifying, FileStatus::Verifying),
            (
                Phase::Retrying { attempt: 3 },
                FileStatus::Retrying { attempt: 3 },
            ),
        ];
        for (phase, expected) in cases {
            let next = apply(&FileStatus::Downloading, &FileEvent::PhaseChanged(phase));
            assert_eq!(next, Some(expected), "{phase:?}");
        }
    }

    #[test]
    fn a_resolving_phase_does_not_end_the_wait_for_a_click() {
        let event = FileEvent::PhaseChanged(Phase::Resolving);
        assert_eq!(apply(&FileStatus::WaitingForUser, &event), None);
    }

    #[test]
    fn a_later_phase_ends_the_wait_for_a_click() {
        let event = FileEvent::PhaseChanged(Phase::Downloading);
        assert_eq!(
            apply(&FileStatus::WaitingForUser, &event),
            Some(FileStatus::Downloading)
        );
    }

    #[test]
    fn idle_files_ignore_phase_changes() {
        let event = FileEvent::PhaseChanged(Phase::Downloading);
        for status in [
            FileStatus::Queued,
            FileStatus::Paused,
            failed(),
            FileStatus::Done,
        ] {
            assert_eq!(apply(&status, &event), None, "{status:?}");
        }
    }

    #[test]
    fn resolving_file_waits_for_the_user_when_the_resolver_asks() {
        let next = apply(&FileStatus::Resolving, &FileEvent::ResolverWaiting);
        assert_eq!(next, Some(FileStatus::WaitingForUser));
    }

    #[test]
    fn waiting_signal_only_applies_to_a_resolving_file() {
        for status in [
            FileStatus::Queued,
            FileStatus::Downloading,
            FileStatus::Done,
        ] {
            assert_eq!(apply(&status, &FileEvent::ResolverWaiting), None);
        }
    }

    #[test]
    fn waiting_file_goes_back_to_resolving_when_the_signal_clears() {
        let next = apply(&FileStatus::WaitingForUser, &FileEvent::ResolverDone);
        assert_eq!(next, Some(FileStatus::Resolving));
        assert_eq!(
            apply(&FileStatus::Downloading, &FileEvent::ResolverDone),
            None
        );
    }

    #[test]
    fn every_active_file_becomes_done_when_its_task_finishes() {
        for status in ACTIVE {
            assert_eq!(
                apply(&status, &FileEvent::Finished),
                Some(FileStatus::Done),
                "{status:?}"
            );
        }
    }

    #[test]
    fn idle_files_ignore_finished() {
        for status in [
            FileStatus::Queued,
            FileStatus::Paused,
            failed(),
            FileStatus::Done,
        ] {
            assert_eq!(apply(&status, &FileEvent::Finished), None, "{status:?}");
        }
    }

    #[test]
    fn every_active_file_fails_with_the_reason_from_its_task() {
        let event = FileEvent::Failed(FailReason::FileRemoved);
        for status in ACTIVE {
            assert_eq!(
                apply(&status, &event),
                Some(FileStatus::Failed(FailReason::FileRemoved)),
                "{status:?}"
            );
        }
    }

    #[test]
    fn idle_files_ignore_a_task_failure() {
        let event = FileEvent::Failed(FailReason::Io);
        for status in [
            FileStatus::Queued,
            FileStatus::Paused,
            failed(),
            FileStatus::Done,
        ] {
            assert_eq!(apply(&status, &event), None, "{status:?}");
        }
    }

    #[test]
    fn every_active_file_becomes_paused_when_its_task_stops_after_a_pause() {
        for status in ACTIVE {
            assert_eq!(
                apply(&status, &FileEvent::Paused),
                Some(FileStatus::Paused),
                "{status:?}"
            );
        }
    }

    #[test]
    fn queued_file_becomes_paused_without_a_task() {
        let next = apply(&FileStatus::Queued, &FileEvent::Paused);
        assert_eq!(next, Some(FileStatus::Paused));
    }

    #[test]
    fn done_file_ignores_pause() {
        assert_eq!(apply(&FileStatus::Done, &FileEvent::Paused), None);
    }

    #[test]
    fn failed_and_paused_files_ignore_pause() {
        assert_eq!(apply(&failed(), &FileEvent::Paused), None);
        assert_eq!(apply(&FileStatus::Paused, &FileEvent::Paused), None);
    }

    #[test]
    fn paused_file_start_goes_to_queued() {
        let next = apply(&FileStatus::Paused, &FileEvent::Start);
        assert_eq!(next, Some(FileStatus::Queued));
    }

    #[test]
    fn done_file_ignores_start() {
        assert_eq!(apply(&FileStatus::Done, &FileEvent::Start), None);
    }

    #[test]
    fn only_a_paused_file_can_be_started() {
        for status in ACTIVE.iter().chain(&[FileStatus::Queued, failed()]) {
            assert_eq!(apply(status, &FileEvent::Start), None, "{status:?}");
        }
    }

    #[test]
    fn failed_file_retry_goes_to_queued() {
        let next = apply(&failed(), &FileEvent::Retry);
        assert_eq!(next, Some(FileStatus::Queued));
    }

    #[test]
    fn done_file_ignores_retry() {
        assert_eq!(apply(&FileStatus::Done, &FileEvent::Retry), None);
    }

    #[test]
    fn only_a_failed_file_can_be_retried() {
        for status in ACTIVE
            .iter()
            .chain(&[FileStatus::Queued, FileStatus::Paused])
        {
            assert_eq!(apply(status, &FileEvent::Retry), None, "{status:?}");
        }
    }

    #[test]
    fn every_active_file_goes_back_to_queued_when_requeued() {
        for status in ACTIVE {
            assert_eq!(
                apply(&status, &FileEvent::Requeued),
                Some(FileStatus::Queued),
                "{status:?}"
            );
        }
    }

    #[test]
    fn idle_files_ignore_requeued() {
        for status in [
            FileStatus::Queued,
            FileStatus::Paused,
            failed(),
            FileStatus::Done,
        ] {
            assert_eq!(apply(&status, &FileEvent::Requeued), None, "{status:?}");
        }
    }

    #[test]
    fn reset_sends_any_status_to_queued() {
        let idle = [
            FileStatus::Queued,
            FileStatus::Paused,
            failed(),
            FileStatus::Done,
        ];
        let all = ACTIVE.iter().chain(&idle);
        for status in all {
            assert_eq!(
                apply(status, &FileEvent::Reset),
                Some(FileStatus::Queued),
                "{status:?}"
            );
        }
    }

    // --- game_status: one test per precedence rule ---

    fn files(statuses: &[FileStatus]) -> Vec<File> {
        statuses.iter().map(|status| file(*status)).collect()
    }

    #[test]
    fn waiting_beats_downloading() {
        let list = files(&[FileStatus::Downloading, FileStatus::WaitingForUser]);
        assert_eq!(game_status(&list), GameStatus::WaitingForUser);
    }

    #[test]
    fn resolving_downloading_and_verifying_make_a_game_active() {
        for status in [
            FileStatus::Resolving,
            FileStatus::Downloading,
            FileStatus::Verifying,
        ] {
            let list = files(&[FileStatus::Paused, failed(), status]);
            assert_eq!(game_status(&list), GameStatus::Active, "{status:?}");
        }
    }

    #[test]
    fn active_beats_retrying() {
        let list = files(&[FileStatus::Retrying { attempt: 2 }, FileStatus::Downloading]);
        assert_eq!(game_status(&list), GameStatus::Active);
    }

    #[test]
    fn retrying_beats_failed() {
        let list = files(&[failed(), FileStatus::Retrying { attempt: 2 }]);
        assert_eq!(game_status(&list), GameStatus::Retrying);
    }

    #[test]
    fn failed_shows_count_when_nothing_is_active() {
        let list = files(&[failed(), FileStatus::Paused, failed(), FileStatus::Queued]);
        assert_eq!(game_status(&list), GameStatus::Failed { count: 2 });
    }

    #[test]
    fn failed_beats_paused_and_queued() {
        let list = files(&[FileStatus::Paused, FileStatus::Queued, failed()]);
        assert_eq!(game_status(&list), GameStatus::Failed { count: 1 });
    }

    #[test]
    fn paused_beats_queued() {
        let list = files(&[FileStatus::Queued, FileStatus::Paused, FileStatus::Done]);
        assert_eq!(game_status(&list), GameStatus::Paused);
    }

    #[test]
    fn queued_beats_done() {
        let list = files(&[FileStatus::Done, FileStatus::Queued]);
        assert_eq!(game_status(&list), GameStatus::Queued);
    }

    #[test]
    fn all_done_is_done() {
        let list = files(&[FileStatus::Done, FileStatus::Done]);
        assert_eq!(game_status(&list), GameStatus::Done);
    }

    #[test]
    fn empty_game_is_done() {
        assert_eq!(game_status(&[]), GameStatus::Done);
    }

    // --- restart rule ---

    #[test]
    fn active_states_become_paused_after_restart() {
        for status in ACTIVE {
            assert_eq!(
                status_after_restart(&status),
                FileStatus::Paused,
                "{status:?}"
            );
        }
    }

    #[test]
    fn queued_becomes_paused_after_restart() {
        assert_eq!(
            status_after_restart(&FileStatus::Queued),
            FileStatus::Paused
        );
    }

    #[test]
    fn other_idle_states_are_kept_after_restart() {
        for status in [FileStatus::Paused, failed(), FileStatus::Done] {
            assert_eq!(status_after_restart(&status), status);
        }
    }
}
