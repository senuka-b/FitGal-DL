//! The download queue: the games and files the app knows about, the rules
//! that move a file from one status to the next, and the task that runs them.
//!
//! This file holds the plain data types. The pieces are:
//!
//! - [`state`]: which status changes are allowed, and what a game's status is
//!   (pure: no I/O, no tasks, so it is easy to test).
//! - [`schedule`]: which queued files get a download slot, and which running
//!   files stop when the limit is lowered (pure).
//! - [`worker`]: the task that owns the one resolver (the browser) and shares
//!   it between downloads through channels.
//! - `manager` (private): the task that owns every game and file, runs the
//!   downloads and the extractions (see [`crate::extract`]), moves a game's
//!   folder (see [`crate::relocate`]) and saves the state. Start it with
//!   [`spawn_queue`].
//! - `api` (private, re-exported here): the commands you send it, the events
//!   it publishes, and the [`QueueHandle`] you talk to it through.

pub mod schedule;
pub mod state;
pub mod worker;

mod api;
mod manager;

pub use api::{
    AddError, AddLinksError, AddedLinks, BulkAction, Command, EditFilesError, EditedFiles,
    FileGroupView, FileProgress, FileView, GameView, LeftOutGroupView, LeftOutView, LinkEditError,
    MoveError, MoveView, QueueConfig, QueueError, QueueEvent, QueueHandle, QueueSnapshot,
    RecoveredMove, Selection, Target,
};
pub use manager::spawn_queue;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::extract::{DeleteMode, Extraction};
use url::Url;
use uuid::Uuid;

use crate::error::DownloadError;
use crate::links::ParsedLink;

/// Identifies a game. A newtype, so a `GameId` can't be passed where a
/// [`FileId`] belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GameId(Uuid);

impl GameId {
    /// A new random id.
    pub fn new() -> Self {
        GameId(Uuid::new_v4())
    }
}

impl Default for GameId {
    fn default() -> Self {
        GameId::new()
    }
}

/// Identifies one file of one game. See [`GameId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FileId(Uuid);

impl FileId {
    /// A new random id.
    pub fn new() -> Self {
        FileId(Uuid::new_v4())
    }
}

impl Default for FileId {
    fn default() -> Self {
        FileId::new()
    }
}

/// Where a game's links came from.
///
/// Written to `state.json` and sent over IPC as `{"kind":"pasted"}`,
/// `{"kind":"text_file","name":"…"}`, `{"kind":"page","url":"…"}` or
/// `{"kind":"local"}`; the variant names are part of the file format.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Origin {
    /// The links were typed or pasted into the app.
    Pasted,
    /// The links were read from a text file.
    TextFile {
        /// The file's name (no folders), as shown to the user.
        name: String,
    },
    /// The links were imported from a FitGirl post or paste.
    ///
    /// The URL passed `trust::check_page_trusted` (https, a FitGirl page
    /// host) before it was stored. A paste's URL keeps its `#key` fragment.
    Page {
        /// The post or paste address.
        url: Url,
    },
    /// A game already installed on disk, added by the user. It has no files,
    /// and its folder is the install folder, which the queue never deletes.
    Local,
}

/// One game: a folder and the files that go into it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    /// Stable id, saved to disk.
    pub id: GameId,
    /// The name shown to the user.
    pub name: String,
    /// Where the files go. Absolute.
    pub folder: PathBuf,
    /// When the game was added, in Unix seconds.
    pub created_at: u64,
    /// Where the links came from. `None`: saved before origins were recorded.
    pub origin: Option<Origin>,
    /// True if the game only downloads while the download window is open.
    pub scheduled: bool,
    /// The unpacking layer, shown once the downloads are done.
    pub extraction: Extraction,
    /// True if the archives are deleted after a successful extraction.
    pub delete_archives: bool,
    /// When the archives are deleted; only used while `delete_archives` is on.
    pub delete_mode: DeleteMode,
    /// The files, in the order they were pasted.
    pub files: Vec<File>,
    /// Links the user took out of the checklist, in checklist order. They are
    /// not files: they can be put back later. Never a file's link.
    pub left_out: Vec<ParsedLink>,
}

/// One file of a game and everything the queue knows about it.
///
/// The file's name and link id come from `link`, so they are not stored twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// Stable id, saved to disk.
    pub id: FileId,
    /// The page link. Never a direct URL: those are resolved just in time.
    pub link: ParsedLink,
    /// Where the file is in its life.
    pub status: FileStatus,
    /// Bytes on disk so far.
    pub bytes_done: u64,
    /// The total size, once the server has said.
    pub bytes_total: Option<u64>,
    /// How many download attempts have failed since the last reset.
    pub attempts: u32,
    /// The text of the last error, for the "copy error" button.
    pub last_error: Option<String>,
    /// True after the file's link was replaced and its bytes were kept: the
    /// engine then treats a size that differs from `bytes_total` as a different
    /// file and restarts from zero. Stays set until the file is done,
    /// redownloaded or replaced again.
    pub link_replaced: bool,
}

/// Where a file is in its life.
///
/// `Resolving`, `WaitingForUser`, `Downloading`, `Verifying` and `Retrying` are
/// *active*: the file holds a download slot and has a running task.
/// The others (including `WaitingForSchedule`) are *idle*.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum FileStatus {
    /// Waiting for a download slot.
    Queued,
    /// Has a slot; asking the resolver for a direct URL.
    Resolving,
    /// The resolver needs a human to click in the browser window.
    WaitingForUser,
    /// Fetching the file.
    Downloading,
    /// Checking the size and renaming the `.part` file.
    Verifying,
    /// Waiting before attempt `attempt` (2, 3, ...).
    Retrying {
        /// The number of the attempt that comes next.
        attempt: u32,
    },
    /// Stopped by the user (or by a restart). Resumes from the `.part` file.
    Paused,
    /// A scheduled game's file outside the download window. It starts by
    /// itself when the window opens.
    WaitingForSchedule,
    /// Gave up; the reason says why.
    Failed(FailReason),
    /// Downloaded and verified.
    Done,
}

impl FileStatus {
    /// True if the file holds a download slot and has a running task.
    pub fn is_active(&self) -> bool {
        matches!(
            self,
            FileStatus::Resolving
                | FileStatus::WaitingForUser
                | FileStatus::Downloading
                | FileStatus::Verifying
                | FileStatus::Retrying { .. }
        )
    }
}

/// Why a file failed. One variant per kind of [`DownloadError`].
///
/// The names are written to the state file (as snake_case text), so renaming
/// a variant changes the file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailReason {
    /// The host removed the file.
    FileRemoved,
    /// The download server answered with this HTTP status.
    HttpStatus(u16),
    /// The file's size is not the size the server promised.
    SizeMismatch,
    /// The body ended early.
    Incomplete,
    /// A network error.
    Network,
    /// A web page came back instead of the file.
    UnexpectedBody,
    /// The finished file already exists.
    DestinationExists,
    /// A disk error.
    Io,
    /// The resolver cannot work.
    ResolverUnavailable,
    /// Every retry failed. The error text holds the last cause.
    RetriesExhausted,
    /// The download URL or one of its redirects pointed at a host that is not on the trusted list.
    UntrustedDomain,
}

impl FailReason {
    /// Sorts a download error into the reason shown to the user.
    ///
    /// A bare [`DownloadError::Resolve`] never leaves `download_file` (it is
    /// retryable, so it ends up inside `RetriesExhausted`); it is mapped to
    /// `ResolverUnavailable` as the closest reason.
    pub fn from_error(error: &DownloadError) -> FailReason {
        match error {
            DownloadError::FileRemoved => FailReason::FileRemoved,
            DownloadError::ResolverUnavailable(_) | DownloadError::Resolve(_) => {
                FailReason::ResolverUnavailable
            }
            DownloadError::HttpStatus(status) => FailReason::HttpStatus(*status),
            DownloadError::Network(_) => FailReason::Network,
            DownloadError::SizeMismatch { .. } => FailReason::SizeMismatch,
            DownloadError::Incomplete { .. } => FailReason::Incomplete,
            DownloadError::UnexpectedBody => FailReason::UnexpectedBody,
            DownloadError::DestinationExists(_) => FailReason::DestinationExists,
            DownloadError::Io(_) => FailReason::Io,
            DownloadError::RetriesExhausted { .. } => FailReason::RetriesExhausted,
            DownloadError::UntrustedDomain { .. } => FailReason::UntrustedDomain,
        }
    }
}

/// Builders shared by the unit tests of this module's children.
#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use crate::links::parse_link;

    /// A file with the given status and a made-up link.
    pub fn file(status: FileStatus) -> File {
        File {
            id: FileId::new(),
            link: parse_link("https://fuckingfast.co/abc123#file.rar").unwrap(),
            status,
            bytes_done: 0,
            bytes_total: None,
            attempts: 0,
            last_error: None,
            link_replaced: false,
        }
    }

    /// A game holding `files`.
    pub fn game(files: Vec<File>) -> Game {
        Game {
            id: GameId::new(),
            name: "Some Game".to_string(),
            folder: PathBuf::from("/games/some-game"),
            created_at: 0,
            origin: None,
            scheduled: false,
            extraction: Extraction::NotStarted,
            delete_archives: false,
            delete_mode: DeleteMode::default(),
            files,
            left_out: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ResolveError;

    #[test]
    fn exactly_the_five_working_states_are_active() {
        let active = [
            FileStatus::Resolving,
            FileStatus::WaitingForUser,
            FileStatus::Downloading,
            FileStatus::Verifying,
            FileStatus::Retrying { attempt: 2 },
        ];
        let idle = [
            FileStatus::Queued,
            FileStatus::Paused,
            FileStatus::Failed(FailReason::Io),
            FileStatus::Done,
        ];
        assert!(active.iter().all(FileStatus::is_active));
        assert!(idle.iter().all(|status| !status.is_active()));
    }

    #[test]
    fn ids_are_unique() {
        assert_ne!(FileId::new(), FileId::new());
        assert_ne!(GameId::new(), GameId::new());
    }

    #[test]
    fn from_error_covers_every_download_error() {
        let cases: Vec<(DownloadError, FailReason)> = vec![
            (DownloadError::FileRemoved, FailReason::FileRemoved),
            (
                DownloadError::ResolverUnavailable(ResolveError::BrowserNotFound),
                FailReason::ResolverUnavailable,
            ),
            (
                DownloadError::Resolve(ResolveError::BadRedirect),
                FailReason::ResolverUnavailable,
            ),
            (DownloadError::HttpStatus(403), FailReason::HttpStatus(403)),
            (DownloadError::Network("x".to_string()), FailReason::Network),
            (
                DownloadError::SizeMismatch {
                    expected: 1,
                    actual: 2,
                },
                FailReason::SizeMismatch,
            ),
            (
                DownloadError::Incomplete {
                    expected: 2,
                    actual: 1,
                },
                FailReason::Incomplete,
            ),
            (DownloadError::UnexpectedBody, FailReason::UnexpectedBody),
            (
                DownloadError::DestinationExists("a".into()),
                FailReason::DestinationExists,
            ),
            (
                DownloadError::Io(std::io::Error::other("x")),
                FailReason::Io,
            ),
            (
                DownloadError::RetriesExhausted {
                    attempts: 5,
                    last: Box::new(DownloadError::UnexpectedBody),
                },
                FailReason::RetriesExhausted,
            ),
            (
                DownloadError::UntrustedDomain {
                    host: "evil.example".to_string(),
                },
                FailReason::UntrustedDomain,
            ),
        ];
        for (error, expected) in cases {
            assert_eq!(FailReason::from_error(&error), expected, "{error}");
        }
    }

    #[test]
    fn untrusted_domain_reason_uses_its_snake_case_name_in_the_state_file() {
        let json = serde_json::to_string(&FailReason::UntrustedDomain).unwrap();
        assert_eq!(json, "\"untrusted_domain\"");
        let back: FailReason = serde_json::from_str(&json).unwrap();
        assert_eq!(back, FailReason::UntrustedDomain);
    }

    #[test]
    fn origin_uses_its_kind_tag_in_the_state_file_and_the_ui() {
        let pasted = serde_json::to_string(&Origin::Pasted).unwrap();
        assert_eq!(pasted, r#"{"kind":"pasted"}"#);
        let file = Origin::TextFile {
            name: "tlou.txt".into(),
        };
        let from_file = serde_json::to_string(&file).unwrap();
        assert_eq!(from_file, r#"{"kind":"text_file","name":"tlou.txt"}"#);

        assert_eq!(
            serde_json::from_str::<Origin>(&pasted).unwrap(),
            Origin::Pasted
        );
        assert_eq!(serde_json::from_str::<Origin>(&from_file).unwrap(), file);
    }

    #[test]
    fn page_origin_wire_shape_is_pinned() {
        let url = url::Url::parse("https://paste.fitgirl-repacks.site/?abc#key").unwrap();
        let page = Origin::Page { url };

        let json = serde_json::to_string(&page).unwrap();

        assert_eq!(
            json,
            r#"{"kind":"page","url":"https://paste.fitgirl-repacks.site/?abc#key"}"#
        );
        assert_eq!(serde_json::from_str::<Origin>(&json).unwrap(), page);
    }
}
