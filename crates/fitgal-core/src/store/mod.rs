//! Saving the queue to disk: where the files live and what they look like.
//!
//! - [`atomic`]: write a file so a crash leaves the old or the new content, never half.
//! - [`state_file`]: the games and files (`state.json`).
//! - [`settings`]: the user's settings (`settings.json`).
//! - [`resume_note`]: files to start again after an update (`update-resume.json`).
//!
//! The state and settings files start with a `schema_version`. A file with a *newer*
//! version is refused and never overwritten, so an older build cannot destroy
//! data it does not understand.

pub mod atomic;
pub mod settings;
pub mod resume_note;
pub mod state_file;

use std::path::PathBuf;

use serde::Deserialize;

pub use atomic::write_atomic;
pub use settings::{
    DEFAULT_CONCURRENT, DEFAULT_TOKEN_WAIT_SECS, MAX_CONCURRENT, MAX_TOKEN_WAIT_SECS,
    MIN_CONCURRENT, MIN_TOKEN_WAIT_SECS, SETTINGS_FILE, Settings, load_settings, save_settings,
};
pub use state_file::{STATE_FILE, encode_state, is_unreadable_link, load_state};

use crate::error::StoreError;

/// The file format version this build reads and writes.
pub const SCHEMA_VERSION: u32 = 1;

/// FitGal-DL's app-data folder: the OS's local data folder plus `FitGal-DL`
/// (`~/.local/share/FitGal-DL` on Linux, `%LOCALAPPDATA%\FitGal-DL` on Windows).
/// The browser profile lives in the same folder.
pub fn app_data_dir() -> Result<PathBuf, StoreError> {
    let base = directories::BaseDirs::new().ok_or(StoreError::NoAppDataDir)?;
    Ok(base.data_local_dir().join("FitGal-DL"))
}

/// Only the version field of a saved file. Reading just this first lets us
/// refuse a newer file before trying to understand the rest of it.
/// It is a `u64` so that an absurdly large version still reads as "newer"
/// instead of "corrupt".
#[derive(Deserialize)]
struct VersionProbe {
    schema_version: u64,
}

/// Reads `schema_version` from JSON text. `None` if the text is not JSON of
/// the expected outline (not an object, or no version).
fn read_schema_version(bytes: &[u8]) -> Option<u64> {
    serde_json::from_slice::<VersionProbe>(bytes)
        .ok()
        .map(|probe| probe.schema_version)
}

/// Fails with [`StoreError::NewerSchema`] if `version` is newer than ours.
/// A version too big for `u32` is reported as `u32::MAX`.
fn refuse_newer(version: u64) -> Result<(), StoreError> {
    if version > u64::from(SCHEMA_VERSION) {
        let found: u32 = u32::try_from(version).unwrap_or(u32::MAX);
        Err(StoreError::NewerSchema { found })
    } else {
        Ok(())
    }
}
