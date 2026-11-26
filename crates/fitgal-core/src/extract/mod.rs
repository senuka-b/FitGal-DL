//! Unpacking finished downloads: shared types, archive-set grouping,
//! detection of the system 7-Zip / unrar and the [`Extractor`] that runs them.

pub mod detect;
#[cfg(test)]
pub(crate) mod fake;
pub mod fs_ops;
pub mod output;
pub mod run;
pub mod sets;
pub mod tool;

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub use tool::ToolExtractor;

pub use detect::{Tools, find_tools, find_tools_on_system};
pub use run::{RunOutcome, RunRequest, TrackedFile, run_extraction};
pub use sets::{ArchiveKind, ArchiveSet, archive_sets};

/// Why an extraction failed. Saved as snake_case text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtractFailure {
    /// Neither 7-Zip nor unrar is installed (or none fits this archive).
    NoExtractor,
    /// The archive is encrypted and no password was given.
    NeedsPassword,
    /// A password was given but it did not fit.
    WrongPassword,
    /// A volume is absent, or has the wrong size on disk.
    MissingParts,
    /// The disk does not have room for the unpacked files.
    NotEnoughSpace,
    /// The archive data is damaged.
    Corrupt,
    /// A file-system error.
    Io,
    /// Anything else.
    Other,
}

/// Where unpacked files go.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtractTarget {
    /// Into an `extracted` folder inside the game folder.
    #[default]
    Subfolder,
    /// Straight into the game folder.
    InPlace,
}

/// When a game's archives are deleted, once its switch `delete_archives` is on.
/// Saved as snake_case text; ignored while the switch is off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeleteMode {
    /// Once, after every set unpacked and the output was published.
    #[default]
    AfterAll,
    /// Right after each set unpacks, before the next set starts. The output is
    /// then written straight into the target folder.
    AfterEachSet,
}

/// The extraction layer of a game, shown once its downloads are done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Extraction {
    /// Nothing has been unpacked.
    NotStarted,
    /// Running; never saved to disk.
    Extracting {
        /// Progress, 0 to 100.
        percent: u8,
    },
    /// The app stopped while extracting.
    Interrupted,
    /// Unpacked successfully.
    Done {
        /// Whether the archives were deleted afterwards.
        archives_removed: bool,
    },
    /// Failed, with the plain-words reason for the UI.
    Failed {
        /// Machine-readable reason.
        reason: ExtractFailure,
        /// Plain-words text for the UI and the "copy error" button.
        message: String,
    },
}

impl Extraction {
    /// The state to write to disk: `Extracting` becomes `Interrupted`.
    pub fn for_saving(&self) -> Extraction {
        match self {
            Extraction::Extracting { .. } => Extraction::Interrupted,
            other => other.clone(),
        }
    }
}

/// An archive password. Its `Debug` output never shows the text.
#[derive(Clone, PartialEq, Eq)]
pub struct Password(String);

impl Password {
    /// Wraps the password text.
    pub fn new(text: String) -> Password {
        Password(text)
    }

    /// The password text; use only where it is handed to the tool.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(..)")
    }
}

/// Which extraction program a [`ToolRef`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    /// 7-Zip (`7z`, `7zz`, ...).
    SevenZip,
    /// RARLAB's `unrar`.
    Unrar,
}

/// A detected extraction program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRef {
    /// Which program it is.
    pub kind: ToolKind,
    /// Where it lives.
    pub path: PathBuf,
}

/// A failed extraction: the machine-readable reason and the plain-words text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ExtractError {
    /// Machine-readable reason.
    pub reason: ExtractFailure,
    /// Plain-words text for the UI.
    pub message: String,
}

impl ExtractError {
    /// The error an [`Extractor::extract`] returns when its token was cancelled.
    pub fn cancelled() -> ExtractError {
        ExtractError {
            reason: ExtractFailure::Other,
            message: "cancelled".to_string(),
        }
    }
}

/// One archive set to unpack.
#[derive(Debug, Clone)]
pub struct ExtractJob {
    /// The program to run.
    pub tool: ToolRef,
    /// First volume of the set (or the archive itself).
    pub first_volume: PathBuf,
    /// Folder the files are unpacked into.
    pub output_dir: PathBuf,
    /// Password, if the user gave one.
    pub password: Option<Password>,
}

/// What a set's listing says about its contents.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetListing {
    /// Total unpacked size, when the listing says.
    pub unpacked_size: Option<u64>,
    /// The distinct top-level names the set unpacks to, when the listing says.
    /// `None` means unknown, and an unknown set may never be cleaned up by name.
    pub top_level: Option<Vec<String>>,
}

/// Runs extraction programs. Boxed futures keep it object-safe so the queue
/// can hold an `Arc<dyn Extractor>`; tests use a fake.
pub trait Extractor: Send + Sync {
    /// The programs found right now (detection runs on each call).
    fn tools(&self) -> Tools;

    /// What the listing of a set says (see [`SetListing`]).
    fn list_set<'a>(
        &'a self,
        tool: &'a ToolRef,
        first_volume: &'a Path,
        password: Option<&'a Password>,
    ) -> BoxFuture<'a, Result<SetListing, ExtractError>>;

    /// Unpacks one set, sending increasing percentages (0 to 100). When
    /// `cancel` fires the child is killed and the error says `cancelled`.
    fn extract(
        &self,
        job: ExtractJob,
        progress: mpsc::UnboundedSender<u8>,
        cancel: CancellationToken,
    ) -> BoxFuture<'_, Result<(), ExtractError>>;

    /// Bytes available to this user on the disk holding `path`.
    fn free_space(&self, path: &Path) -> io::Result<u64>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn for_saving_turns_extracting_into_interrupted() {
        assert_eq!(
            Extraction::Extracting { percent: 40 }.for_saving(),
            Extraction::Interrupted
        );
        let done = Extraction::Done {
            archives_removed: true,
        };
        assert_eq!(done.for_saving(), done);
        assert_eq!(Extraction::NotStarted.for_saving(), Extraction::NotStarted);
    }

    #[test]
    fn extraction_serializes_with_state_tag() {
        let failed = Extraction::Failed {
            reason: ExtractFailure::NeedsPassword,
            message: "x".into(),
        };
        let text = serde_json::to_string(&failed).unwrap();
        assert_eq!(
            text,
            r#"{"state":"failed","reason":"needs_password","message":"x"}"#
        );
        assert_eq!(serde_json::from_str::<Extraction>(&text).unwrap(), failed);
        assert_eq!(
            serde_json::to_string(&Extraction::Interrupted).unwrap(),
            r#"{"state":"interrupted"}"#
        );
    }

    #[test]
    fn password_debug_never_shows_the_text() {
        let p = Password::new("SECRET".into());
        assert_eq!(format!("{p:?}"), "Password(..)");
        assert_eq!(p.expose(), "SECRET");
    }
}
