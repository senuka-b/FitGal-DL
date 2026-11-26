//! Unpacking finished downloads: shared types, archive-set grouping and
//! detection of the system 7-Zip / unrar.

pub mod detect;
pub mod fake;
pub mod fs_ops;
pub mod output;
pub mod run;
pub mod sets;
pub mod tool;

use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use detect::{Tools, find_tools, find_tools_on_system};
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
