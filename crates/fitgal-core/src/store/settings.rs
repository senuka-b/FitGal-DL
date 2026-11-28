//! The settings file (`settings.json`): every user setting from the requirements (§5.5).
//!
//! The app shell owns this file. The queue never reads or writes it; it only
//! receives its starting download limit through its configuration.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{SCHEMA_VERSION, read_schema_version, refuse_newer, write_atomic};
use crate::error::StoreError;
use crate::extract::ExtractTarget;
use crate::window::Schedule;

/// The settings file's name inside the app-data folder.
pub const SETTINGS_FILE: &str = "settings.json";

/// The fewest downloads that may run at once.
pub const MIN_CONCURRENT: usize = 1;

/// The most downloads that may run at once.
pub const MAX_CONCURRENT: usize = 8;

/// How many downloads run at once when the user has not chosen.
pub const DEFAULT_CONCURRENT: usize = 3;

/// The shortest wait for the browser's invisible check, in seconds.
pub const MIN_TOKEN_WAIT_SECS: u64 = 1;

/// The longest wait for the browser's invisible check, in seconds.
pub const MAX_TOKEN_WAIT_SECS: u64 = 120;

/// How long the invisible check is awaited when the user has not chosen, in seconds.
pub const DEFAULT_TOKEN_WAIT_SECS: u64 = 15;

/// The user's settings. A field missing from the file takes its default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// How many downloads may run at once, 1 to 8.
    pub max_concurrent: usize,
    /// Where new games' folders are suggested. `None` means the OS downloads folder.
    pub download_root: Option<PathBuf>,
    /// How long to wait for the invisible check before asking for a click, 1 to 120 seconds.
    pub token_wait_secs: u64,
    /// The browser to run. `None` means "find one".
    pub browser_path: Option<PathBuf>,
    /// Keep the browser window on-screen.
    pub show_browser: bool,
    /// Show a notification when a file needs a click.
    pub notifications: bool,
    /// The daily download window for scheduled games.
    pub schedule: Schedule,
    /// Unpack a game by itself once its last file is done.
    pub auto_extract: bool,
    /// Where unpacked files go.
    pub extract_target: ExtractTarget,
    /// Check a game's files against the repack's MD5 list once it is unpacked.
    pub verify_after_extract: bool,
    /// The Wine prefix folder (Linux). `None` means an app-owned prefix.
    pub wine_prefix: Option<PathBuf>,
    /// The Proton folder (Linux). `None` means Wine from the system.
    pub proton_path: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            max_concurrent: DEFAULT_CONCURRENT,
            download_root: None,
            token_wait_secs: DEFAULT_TOKEN_WAIT_SECS,
            browser_path: None,
            show_browser: false,
            notifications: true,
            schedule: Schedule::default(),
            auto_extract: true,
            extract_target: ExtractTarget::default(),
            verify_after_extract: true,
            wine_prefix: None,
            proton_path: None,
        }
    }
}

impl Settings {
    /// The same settings with every value forced into its allowed range.
    pub fn clamped(self) -> Settings {
        Settings {
            max_concurrent: self.max_concurrent.clamp(MIN_CONCURRENT, MAX_CONCURRENT),
            token_wait_secs: self
                .token_wait_secs
                .clamp(MIN_TOKEN_WAIT_SECS, MAX_TOKEN_WAIT_SECS),
            schedule: self.schedule.clamped(),
            ..self
        }
    }
}

/// The JSON shape of the file: the version, then every setting at the same level.
#[derive(Serialize, Deserialize)]
struct StoredSettings {
    schema_version: u32,
    #[serde(flatten)]
    settings: Settings,
}

/// Reads `<dir>/settings.json`.
///
/// A missing file gives the defaults, and so does a missing field. A file
/// that is not valid settings JSON (including a wrongly typed field) is
/// logged and gives the defaults for everything; it is overwritten at the
/// next save. A file from a newer version is refused with
/// [`StoreError::NewerSchema`]. Values outside the allowed range are clamped.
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
        Ok(stored) => Ok(stored.settings.clamped()),
        Err(error) => {
            tracing::warn!(%error, "settings file is not valid; using the defaults");
            Ok(Settings::default())
        }
    }
}

/// Writes `<dir>/settings.json` atomically, creating the folder if needed.
/// Values are clamped first, so the file never holds an out-of-range value.
pub fn save_settings(dir: &Path, settings: &Settings) -> Result<(), StoreError> {
    let stored = StoredSettings {
        schema_version: SCHEMA_VERSION,
        settings: settings.clone().clamped(),
    };
    let bytes: Vec<u8> = serde_json::to_vec_pretty(&stored)?;
    std::fs::create_dir_all(dir)?;
    write_atomic(&dir.join(SETTINGS_FILE), &bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::ExtractTarget;
    use tempfile::TempDir;

    fn write_file(dir: &TempDir, text: &str) {
        std::fs::write(dir.path().join(SETTINGS_FILE), text).unwrap();
    }

    #[test]
    fn defaults_match_the_requirements() {
        let settings = Settings::default();

        assert_eq!(settings.max_concurrent, 3);
        assert_eq!(settings.token_wait_secs, 15);
        assert!(settings.notifications);
        assert!(!settings.show_browser);
        assert_eq!(settings.download_root, None);
        assert_eq!(settings.browser_path, None);
    }

    #[test]
    fn defaults_include_extraction_options() {
        let settings = Settings::default();

        assert!(settings.auto_extract);
        assert_eq!(settings.extract_target, ExtractTarget::Subfolder);
    }

    #[test]
    fn old_settings_file_gets_extraction_defaults() {
        let dir = TempDir::new().unwrap();
        write_file(&dir, r#"{"schema_version":1,"max_concurrent":4}"#);

        let settings = load_settings(dir.path()).unwrap();

        assert_eq!(settings.max_concurrent, 4);
        assert!(settings.auto_extract);
        assert_eq!(settings.extract_target, ExtractTarget::Subfolder);
    }

    #[test]
    fn defaults_include_the_library_options() {
        let settings = Settings::default();

        assert!(settings.verify_after_extract);
        assert_eq!(settings.wine_prefix, None);
        assert_eq!(settings.proton_path, None);
    }

    #[test]
    fn a_file_without_the_library_fields_loads_with_their_defaults() {
        let dir = TempDir::new().unwrap();
        write_file(
            &dir,
            r#"{"schema_version":1,"max_concurrent":2,"auto_extract":false}"#,
        );

        let settings = load_settings(dir.path()).unwrap();

        assert_eq!(settings.max_concurrent, 2);
        assert!(!settings.auto_extract);
        assert!(settings.verify_after_extract);
        assert_eq!(settings.wine_prefix, None);
        assert_eq!(settings.proton_path, None);
    }

    #[test]
    fn library_options_round_trip_in_their_json_shape() {
        let dir = TempDir::new().unwrap();
        let settings = Settings {
            verify_after_extract: false,
            wine_prefix: Some(PathBuf::from("/pfx")),
            proton_path: Some(PathBuf::from("/proton")),
            ..Settings::default()
        };

        save_settings(dir.path(), &settings).unwrap();

        assert_eq!(load_settings(dir.path()).unwrap(), settings);
        let bytes = std::fs::read(dir.path().join(SETTINGS_FILE)).unwrap();
        let written: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(written["verify_after_extract"], false);
        assert_eq!(written["wine_prefix"], "/pfx");
        assert_eq!(written["proton_path"], "/proton");
    }

    #[test]
    fn extraction_options_round_trip_in_their_json_shape() {
        let dir = TempDir::new().unwrap();
        let settings = Settings {
            auto_extract: false,
            extract_target: ExtractTarget::InPlace,
            ..Settings::default()
        };

        save_settings(dir.path(), &settings).unwrap();

        assert_eq!(load_settings(dir.path()).unwrap(), settings);
        let bytes = std::fs::read(dir.path().join(SETTINGS_FILE)).unwrap();
        let written: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(written["auto_extract"], false);
        assert_eq!(written["extract_target"], "in_place");
    }

    #[test]
    fn a_missing_file_gives_the_defaults() {
        let dir = TempDir::new().unwrap();

        assert_eq!(load_settings(dir.path()).unwrap(), Settings::default());
    }

    #[test]
    fn a_file_from_the_previous_version_keeps_its_limit_and_gets_defaults() {
        let dir = TempDir::new().unwrap();
        write_file(&dir, r#"{"schema_version":1,"max_concurrent":5}"#);

        assert_eq!(
            load_settings(dir.path()).unwrap(),
            Settings {
                max_concurrent: 5,
                ..Settings::default()
            }
        );
    }

    #[test]
    fn every_field_round_trips() {
        let dir = TempDir::new().unwrap();
        let settings = Settings {
            max_concurrent: 4,
            download_root: Some(PathBuf::from("/dl")),
            token_wait_secs: 40,
            browser_path: Some(PathBuf::from("/usr/bin/chromium")),
            show_browser: true,
            notifications: false,
            schedule: Schedule {
                enabled: true,
                start_minute: 22 * 60,
                end_minute: 5 * 60,
                days: [true, true, true, true, true, false, false],
            },
            auto_extract: false,
            extract_target: ExtractTarget::InPlace,
            verify_after_extract: false,
            wine_prefix: Some(PathBuf::from("/pfx")),
            proton_path: Some(PathBuf::from("/proton")),
        };

        save_settings(&dir.path().join("nested"), &settings).unwrap();

        assert_eq!(load_settings(&dir.path().join("nested")).unwrap(), settings);
    }

    #[test]
    fn the_limit_is_clamped_on_load_and_save() {
        let dir = TempDir::new().unwrap();
        for (asked, expected) in [(0, 1), (5, 5), (99, 8)] {
            save_settings(
                dir.path(),
                &Settings {
                    max_concurrent: asked,
                    ..Settings::default()
                },
            )
            .unwrap();
            assert_eq!(load_settings(dir.path()).unwrap().max_concurrent, expected);
        }

        // A hand-edited file is clamped on load too.
        write_file(&dir, r#"{ "schema_version": 1, "max_concurrent": 50 }"#);
        assert_eq!(load_settings(dir.path()).unwrap().max_concurrent, 8);
    }

    #[test]
    fn token_wait_is_clamped_on_load_and_save() {
        let dir = TempDir::new().unwrap();
        for (asked, expected) in [(0, 1), (500, 120)] {
            save_settings(
                dir.path(),
                &Settings {
                    token_wait_secs: asked,
                    ..Settings::default()
                },
            )
            .unwrap();
            assert_eq!(load_settings(dir.path()).unwrap().token_wait_secs, expected);
        }

        write_file(&dir, r#"{ "schema_version": 1, "token_wait_secs": 0 }"#);
        assert_eq!(load_settings(dir.path()).unwrap().token_wait_secs, 1);
        write_file(&dir, r#"{ "schema_version": 1, "token_wait_secs": 500 }"#);
        assert_eq!(load_settings(dir.path()).unwrap().token_wait_secs, 120);
    }

    #[test]
    fn a_malformed_schedule_gives_the_defaults_for_everything_without_panicking() {
        // Current policy: like any wrongly typed field, a schedule that does
        // not fit (a short `days` list, a negative minute) makes the whole
        // file fall back to the defaults, which the next save overwrites.
        let dir = TempDir::new().unwrap();
        for schedule in [
            r#"{"enabled":true,"days":[true]}"#,
            r#"{"enabled":true,"start_minute":-5}"#,
        ] {
            write_file(
                &dir,
                &format!(r#"{{"schema_version":1,"max_concurrent":5,"schedule":{schedule}}}"#),
            );

            assert_eq!(load_settings(dir.path()).unwrap(), Settings::default());
        }
    }

    #[test]
    fn a_wrongly_typed_field_gives_the_defaults() {
        let dir = TempDir::new().unwrap();
        write_file(&dir, r#"{"schema_version":1,"notifications":"yes"}"#);

        assert_eq!(load_settings(dir.path()).unwrap(), Settings::default());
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
    fn the_file_is_the_flat_json_the_spec_documents() {
        let dir = TempDir::new().unwrap();
        let settings = Settings {
            max_concurrent: 3,
            download_root: None,
            token_wait_secs: 15,
            browser_path: None,
            show_browser: false,
            notifications: true,
            schedule: Schedule::default(),
            auto_extract: true,
            extract_target: ExtractTarget::Subfolder,
            verify_after_extract: true,
            wine_prefix: None,
            proton_path: None,
        };

        save_settings(dir.path(), &settings).unwrap();

        let bytes = std::fs::read(dir.path().join(SETTINGS_FILE)).unwrap();
        let written: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            written,
            serde_json::json!({
                "schema_version": 1,
                "max_concurrent": 3,
                "download_root": null,
                "token_wait_secs": 15,
                "browser_path": null,
                "show_browser": false,
                "notifications": true,
                "schedule": {
                    "enabled": false,
                    "start_minute": 0,
                    "end_minute": 300,
                    "days": [true, true, true, true, true, true, true]
                },
                "auto_extract": true,
                "extract_target": "subfolder",
                "verify_after_extract": true,
                "wine_prefix": null,
                "proton_path": null
            })
        );
    }

    #[test]
    fn unreadable_settings_fall_back_to_the_defaults() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join(SETTINGS_FILE), b"not json").unwrap();

        assert_eq!(load_settings(dir.path()).unwrap(), Settings::default());
    }

    #[test]
    fn a_file_without_a_schedule_loads_the_default_schedule() {
        let dir = TempDir::new().unwrap();
        write_file(&dir, r#"{"schema_version":1,"max_concurrent":4}"#);

        let settings = load_settings(dir.path()).unwrap();

        assert_eq!(settings.schedule, Schedule::default());
        assert!(!settings.schedule.enabled);
    }

    #[test]
    fn the_schedule_minutes_are_clamped_on_load_and_save() {
        let dir = TempDir::new().unwrap();
        write_file(
            &dir,
            r#"{"schema_version":1,"schedule":{"enabled":true,"start_minute":3000,"end_minute":1440}}"#,
        );
        let loaded = load_settings(dir.path()).unwrap();
        assert_eq!(loaded.schedule.start_minute, 1439);
        assert_eq!(loaded.schedule.end_minute, 1439);

        let wild = Settings {
            schedule: Schedule {
                start_minute: 9999,
                ..Schedule::default()
            },
            ..Settings::default()
        };
        save_settings(dir.path(), &wild).unwrap();
        assert_eq!(
            load_settings(dir.path()).unwrap().schedule.start_minute,
            1439
        );
    }
}
