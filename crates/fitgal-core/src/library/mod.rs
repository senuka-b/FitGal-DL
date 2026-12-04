//! The library: what happens to a game after its files are unpacked. Checking
//! the repack's MD5 list, running its setup, remembering where it was
//! installed and what to start, counting play time, and the cover image.
//!
//! This file holds the plain data types shared by the other modules: what is
//! stored per game ([`LibraryEntry`], [`Install`]), what the UI is sent
//! ([`LibraryView`], [`LibraryEvent`]) and why a library action can fail
//! ([`LibraryError`]).

pub mod cover;
pub mod discover;
pub mod exe;
pub mod installdirs;
pub mod layout;
pub mod manager;
pub mod md5;
pub mod page_cover;
pub mod proton;
pub mod runner;
pub mod store;

pub use manager::{LibraryConfig, LibraryHandle, LibraryOptions, spawn_library};
pub use proton::{ProtonInstall, RunnerReport};

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::queue::GameId;

/// Moves `path` from under `from` to the same place under `to`.
///
/// Returns `None` when `path` is neither `from` nor inside it. The check is
/// component-wise ([`Path::strip_prefix`]), so `/a/Game2` is not under `/a/Game`.
pub fn rebase(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let relative: &Path = path.strip_prefix(from).ok()?;
    // `join("")` would add a trailing slash, so an equal path is returned as `to`.
    if relative.as_os_str().is_empty() {
        Some(to.to_path_buf())
    } else {
        Some(to.join(relative))
    }
}

/// Where a game stands between "files unpacked" and "installed".
///
/// Written to `library.json` and sent over IPC as `{"state":"ready","checked":true}`;
/// the variant names are part of the file format.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Install {
    /// Nothing known yet: the files have not been checked.
    #[default]
    NotChecked,
    /// The MD5 check is running. Never saved; saved as `NotChecked`.
    Verifying {
        /// Progress, 0 to 100.
        percent: u8,
    },
    /// The MD5 check found problems.
    VerifyFailed {
        /// How many files were bad.
        bad: u32,
        /// A short sentence naming the first few of them.
        message: String,
    },
    /// The game can be installed. `checked` is true when its MD5 list passed.
    Ready {
        /// Whether the checksums were verified.
        checked: bool,
    },
    /// `setup.exe` is running. Never saved; saved as `Ready { checked }`.
    SettingUp {
        /// Whether the checksums were verified before setup started.
        checked: bool,
    },
    /// Setup ended without success.
    SetupFailed {
        /// What went wrong, in plain words.
        message: String,
    },
    /// The game is installed.
    Installed,
}

impl Install {
    /// The state to write to disk: a check or a setup that was running when
    /// the app stopped is not running after a restart.
    pub fn for_saving(&self) -> Install {
        match self {
            Install::Verifying { .. } => Install::NotChecked,
            Install::SettingUp { checked } => Install::Ready { checked: *checked },
            other => other.clone(),
        }
    }
}

/// What `library.json` keeps for one game.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibraryEntry {
    /// Where the game stands.
    ///
    /// A state this build cannot read loads as `not_checked` (see [`lenient_install`]).
    #[serde(deserialize_with = "lenient_install")]
    pub install: Install,
    /// The folder the game was installed into, once known.
    pub install_folder: Option<PathBuf>,
    /// The program that starts the game.
    pub executable: Option<PathBuf>,
    /// False: found by scanning. True: picked by the user.
    pub executable_chosen: bool,
    /// File name of the cover inside `<data>/covers/`.
    pub cover: Option<String>,
    /// True once the user removed the cover: a cover found on disk is not taken again.
    #[serde(skip_serializing_if = "is_false")]
    pub cover_cleared: bool,
    /// Total play time in seconds.
    pub play_seconds: u64,
    /// When the game was last played, in Unix seconds.
    pub last_played: Option<u64>,
    /// How the game is started: runner, prefix, arguments, environment.
    ///
    /// Settings this build cannot read load as the defaults (see [`lenient_launch`]).
    #[serde(
        default,
        skip_serializing_if = "LaunchSettings::is_default",
        deserialize_with = "lenient_launch"
    )]
    pub launch: LaunchSettings,
}

/// For `skip_serializing_if`: keeps the default out of `library.json`.
fn is_false(value: &bool) -> bool {
    !*value
}

/// Reads an install state without ever failing the whole file: a state this
/// build does not know (for example one added by a later version) is logged
/// and loads as `not_checked`. A stored `verifying` or `setting_up` (never
/// written by this build) loads as its stable form, see [`Install::for_saving`].
fn lenient_install<'de, D>(deserializer: D) -> Result<Install, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value: Option<serde_json::Value> = Option::deserialize(deserializer)?;
    let Some(value) = value else {
        return Ok(Install::NotChecked);
    };
    match serde_json::from_value::<Install>(value) {
        Ok(install) => Ok(install.for_saving()),
        Err(_) => {
            tracing::warn!("unknown install state; loading the game as not checked");
            Ok(Install::NotChecked)
        }
    }
}

/// Which runner starts one game's Windows program.
///
/// Written to `library.json` as `{"kind":"auto"}`, `{"kind":"wine"}` or
/// `{"kind":"proton","folder":"..."}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RunnerPick {
    /// Use what the app-wide settings say.
    #[default]
    Auto,
    /// Use Wine, whatever the app-wide Proton setting is.
    Wine,
    /// Use this Proton folder (the one holding the `proton` script).
    Proton {
        /// The Proton folder.
        folder: PathBuf,
    },
}

/// One environment variable set for a game.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvVar {
    /// The variable name.
    pub name: String,
    /// The variable value.
    pub value: String,
}

/// Per-game launch settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LaunchSettings {
    /// Which runner starts the game.
    pub runner: RunnerPick,
    /// True: the game gets its own Wine/Proton prefix instead of the shared one.
    pub own_prefix: bool,
    /// Extra command-line arguments, as typed (see [`runner::split_args`]).
    pub args: String,
    /// Extra environment variables.
    pub env: Vec<EnvVar>,
}

impl LaunchSettings {
    /// True when nothing differs from the defaults (then it is not saved).
    pub fn is_default(&self) -> bool {
        *self == LaunchSettings::default()
    }
}

/// Reads launch settings without ever failing the whole file: settings this
/// build cannot read (an unknown runner kind, wrong types) are logged and
/// load as the defaults.
fn lenient_launch<'de, D>(deserializer: D) -> Result<LaunchSettings, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value: Option<serde_json::Value> = Option::deserialize(deserializer)?;
    let Some(value) = value else {
        return Ok(LaunchSettings::default());
    };
    match serde_json::from_value::<LaunchSettings>(value) {
        Ok(launch) => Ok(launch),
        Err(_) => {
            tracing::warn!("unreadable launch settings; loading the defaults");
            Ok(LaunchSettings::default())
        }
    }
}

/// What was found about a game's repack (the `setup.exe` and its checksum lists).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepackView {
    /// The file name of the setup program, as it is on disk.
    pub setup_name: String,
    /// How many `.md5` lists the repack has.
    pub checksum_files: u32,
}

/// A copy of one game's library state, safe to hand to a UI.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LibraryView {
    /// The game.
    pub game: GameId,
    /// Where the game stands.
    pub install: Install,
    /// The install folder, once known.
    pub install_folder: Option<PathBuf>,
    /// The program that starts the game.
    pub executable: Option<PathBuf>,
    /// False: found by scanning. True: picked by the user.
    pub executable_chosen: bool,
    /// Whether a cover image is set.
    pub has_cover: bool,
    /// Total play time in seconds.
    pub play_seconds: u64,
    /// When the game was last played, in Unix seconds.
    pub last_played: Option<u64>,
    /// True while the game's program runs.
    pub playing: bool,
    /// The repack found in the game's folder, if any.
    pub repack: Option<RepackView>,
    /// Likely programs to start, best first. Empty until the install folder is known.
    pub candidates: Vec<PathBuf>,
    /// Why the last Play (or similar action) did not work. Shown to the user, never saved.
    pub last_error: Option<String>,
    /// How the game is started.
    pub launch: LaunchSettings,
}

/// Something that happened in the library.
#[derive(Debug, Clone, PartialEq, Serialize)]
// Events are broadcast and cloned, never stored in bulk; boxing the view would
// change every consumer for no gain.
#[allow(clippy::large_enum_variant)]
pub enum LibraryEvent {
    /// A game's view changed (or appeared).
    Changed(LibraryView),
    /// A game's entry was forgotten.
    Removed(GameId),
    /// The MD5 check reached a new percent (coalesced, at most four a second).
    VerifyProgress {
        /// The game being checked.
        game: GameId,
        /// Progress, 0 to 100.
        percent: u8,
    },
}

/// Why a library action did not happen.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LibraryError {
    /// The game is not installed.
    #[error("the game is not installed")]
    NotInstalled,
    /// No program to start is known.
    #[error("no program to start is set for this game")]
    NoExecutable,
    /// A path was refused (missing, not the right kind, or outside where it may be).
    #[error("{0}")]
    InvalidPath(String),
    /// Nothing can run Windows programs here. The text says what to do.
    #[error("{0}")]
    NoRunner(String),
    /// A file-system error, as text.
    #[error("file system error: {0}")]
    Io(String),
    /// The library does not know this game.
    #[error("unknown game")]
    UnknownGame,
    /// The library task has stopped, so the request was not delivered.
    #[error("the library has stopped")]
    Stopped,
    /// The game is being moved to another folder, so this action is refused.
    #[error("the game's folder is being moved")]
    Moving,
    /// The game is checking, running setup or playing, so it cannot be moved now.
    #[error("the game is busy")]
    Busy,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebase_rewrites_inside_and_equal_paths() {
        let from = Path::new("/a/Game");
        let to = Path::new("/b/Game");
        assert_eq!(rebase(from, from, to), Some(PathBuf::from("/b/Game")));
        assert_eq!(
            rebase(Path::new("/a/Game/bin/game.exe"), from, to),
            Some(PathBuf::from("/b/Game/bin/game.exe"))
        );
    }

    #[test]
    fn rebase_keeps_outside_paths() {
        let from = Path::new("/a/Game");
        let to = Path::new("/b/Game");
        // A sibling that only shares a name prefix is not inside `from`.
        assert_eq!(rebase(Path::new("/a/Game2/game.exe"), from, to), None);
        assert_eq!(rebase(Path::new("/opt/proton"), from, to), None);
        assert_eq!(rebase(Path::new("/a"), from, to), None);
    }

    #[test]
    fn for_saving_maps_the_running_states() {
        assert_eq!(
            Install::Verifying { percent: 40 }.for_saving(),
            Install::NotChecked
        );
        assert_eq!(
            Install::SettingUp { checked: true }.for_saving(),
            Install::Ready { checked: true }
        );
        assert_eq!(
            Install::SettingUp { checked: false }.for_saving(),
            Install::Ready { checked: false }
        );
        assert_eq!(Install::Installed.for_saving(), Install::Installed);
    }

    #[test]
    fn install_is_tagged_by_state_in_snake_case() {
        let json: String = serde_json::to_string(&Install::Ready { checked: true }).unwrap();
        assert_eq!(json, r#"{"state":"ready","checked":true}"#);
        let json: String = serde_json::to_string(&Install::NotChecked).unwrap();
        assert_eq!(json, r#"{"state":"not_checked"}"#);
    }

    #[test]
    fn default_launch_is_not_written() {
        let json = serde_json::to_string(&LibraryEntry::default()).unwrap();
        assert!(!json.contains("launch"), "{json}");
    }

    #[test]
    fn entry_without_launch_loads_default() {
        let entry: LibraryEntry = serde_json::from_str(r#"{"play_seconds":5}"#).unwrap();
        assert_eq!(entry.launch, LaunchSettings::default());
        assert!(entry.launch.is_default());
    }

    #[test]
    fn unknown_runner_kind_loads_default_launch_and_keeps_the_rest() {
        let entry: LibraryEntry = serde_json::from_str(
            r#"{"play_seconds":5,"launch":{"runner":{"kind":"future_thing"}}}"#,
        )
        .unwrap();
        assert_eq!(entry.launch, LaunchSettings::default());
        assert_eq!(entry.play_seconds, 5);
        let entry: LibraryEntry =
            serde_json::from_str(r#"{"play_seconds":6,"launch":{"args":7}}"#).unwrap();
        assert_eq!(entry.launch, LaunchSettings::default());
        assert_eq!(entry.play_seconds, 6);
    }

    #[test]
    fn non_default_launch_round_trips() {
        let entry = LibraryEntry {
            launch: LaunchSettings {
                runner: RunnerPick::Proton {
                    folder: "/opt/proton".into(),
                },
                own_prefix: true,
                args: "-windowed".into(),
                env: vec![EnvVar {
                    name: "A".into(),
                    value: "b".into(),
                }],
            },
            ..Default::default()
        };
        let json = serde_json::to_string(&entry).unwrap();
        assert!(json.contains(r#""kind":"proton""#), "{json}");
        let back: LibraryEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(back, entry);
    }
}
