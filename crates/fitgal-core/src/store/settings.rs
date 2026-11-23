//! The settings file (`settings.json`). Today it holds only `max_concurrent`.

use std::io::ErrorKind;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{SCHEMA_VERSION, read_schema_version, refuse_newer, write_atomic};
use crate::error::StoreError;

/// The settings file's name inside the app-data folder.
pub const SETTINGS_FILE: &str = "settings.json";

/// The fewest downloads that may run at once.
pub const MIN_CONCURRENT: usize = 1;

/// The most downloads that may run at once.
pub const MAX_CONCURRENT: usize = 8;

/// How many downloads run at once when the user has not chosen.
pub const DEFAULT_CONCURRENT: usize = 3;

/// The user's settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// How many downloads may run at once, 1 to 8.
    pub max_concurrent: usize,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            max_concurrent: DEFAULT_CONCURRENT,
        }
    }
}

impl Settings {
    /// The same settings with every value forced into its allowed range.
    pub fn clamped(self) -> Settings {
        Settings {
            max_concurrent: self.max_concurrent.clamp(MIN_CONCURRENT, MAX_CONCURRENT),
        }
    }
}

/// The JSON shape of the file.
#[derive(Serialize, Deserialize)]
struct StoredSettings {
    schema_version: u32,
    #[serde(default = "default_concurrent")]
    max_concurrent: usize,
}

fn default_concurrent() -> usize {
    DEFAULT_CONCURRENT
}

/// Reads `<dir>/settings.json`.
///
/// A missing file gives the defaults. A file that is not valid settings JSON
/// is logged and also gives the defaults (it is overwritten at the next save).
/// A file from a newer version is refused with [`StoreError::NewerSchema`].
/// Values outside the allowed range are clamped.
pub fn load_settings(dir: &Path) -> Result<Settings, StoreError> {
    let bytes: Vec<u8> = match std::fs::read(dir.join(SETTINGS_FILE)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Settings::default()),
        Err(error) => return Err(error.into()),
    };
    if let Some(version) = read_schema_version(&bytes) {
        refuse_newer(version)?;
    }
    match serde_json::from_slice::<StoredSettings>(&bytes) {
        Ok(stored) => Ok(Settings {
            max_concurrent: stored.max_concurrent,
        }
        .clamped()),
        Err(error) => {
            tracing::warn!(%error, "settings file is not valid; using the defaults");
            Ok(Settings::default())
        }
    }
}

/// Writes `<dir>/settings.json` atomically, creating the folder if needed.
/// Values are clamped first, so the file never holds an out-of-range value.
pub fn save_settings(dir: &Path, settings: &Settings) -> Result<(), StoreError> {
    let settings: Settings = settings.clone().clamped();
    let stored = StoredSettings {
        schema_version: SCHEMA_VERSION,
        max_concurrent: settings.max_concurrent,
    };
    let bytes: Vec<u8> = serde_json::to_vec_pretty(&stored)?;
    std::fs::create_dir_all(dir)?;
    write_atomic(&dir.join(SETTINGS_FILE), &bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn saved_then_loaded(max_concurrent: usize) -> usize {
        let dir = TempDir::new().unwrap();
        save_settings(&dir.path().join("nested"), &Settings { max_concurrent }).unwrap();
        load_settings(&dir.path().join("nested"))
            .unwrap()
            .max_concurrent
    }

    #[test]
    fn settings_default_to_three_and_clamp_to_one_through_eight() {
        let dir = TempDir::new().unwrap();
        assert_eq!(load_settings(dir.path()).unwrap().max_concurrent, 3);

        assert_eq!(saved_then_loaded(5), 5);
        assert_eq!(saved_then_loaded(0), 1);
        assert_eq!(saved_then_loaded(99), 8);

        // A hand-edited file is clamped on load too.
        std::fs::write(
            dir.path().join(SETTINGS_FILE),
            br#"{ "schema_version": 1, "max_concurrent": 50 }"#,
        )
        .unwrap();
        assert_eq!(load_settings(dir.path()).unwrap().max_concurrent, 8);
    }

    #[test]
    fn newer_settings_schema_is_refused() {
        let dir = TempDir::new().unwrap();
        std::fs::write(
            dir.path().join(SETTINGS_FILE),
            br#"{ "schema_version": 2, "max_concurrent": 4 }"#,
        )
        .unwrap();

        let result = load_settings(dir.path());

        assert!(matches!(result, Err(StoreError::NewerSchema { found: 2 })));
    }

    #[test]
    fn unreadable_settings_fall_back_to_the_defaults() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join(SETTINGS_FILE), b"not json").unwrap();

        assert_eq!(load_settings(dir.path()).unwrap(), Settings::default());
    }
}
