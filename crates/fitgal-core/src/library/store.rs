//! The library file (`library.json`): one [`LibraryEntry`] per game.
//!
//! Shape: `{ "schema_version": 1, "games": { "<game id>": { ... } } }`.
//!
//! - A missing file is an empty library.
//! - A file that cannot be read is renamed `library.json.bad`, an error is
//!   logged, and the library starts empty.
//! - A `schema_version` newer than ours is refused and the file is left alone.
//! - Saving writes `Install::for_saving`, so a running check or setup is never stored.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::LibraryEntry;
use crate::error::StoreError;
use crate::queue::GameId;
use crate::store::write_atomic;

/// The library file's name inside the app-data folder.
pub const LIBRARY_FILE: &str = "library.json";

/// The version of `library.json`'s layout, counted on its own: it does not
/// follow the shared state-file version.
const LIBRARY_SCHEMA_VERSION: u32 = 1;

/// The whole file.
#[derive(Serialize, Deserialize)]
struct StoredLibrary {
    schema_version: u32,
    games: HashMap<GameId, LibraryEntry>,
}

/// Reads `<dir>/library.json`.
///
/// See the module notes for what happens to a missing, unreadable or newer file.
pub fn load_library(dir: &Path) -> Result<HashMap<GameId, LibraryEntry>, StoreError> {
    let path: PathBuf = dir.join(LIBRARY_FILE);
    let bytes: Vec<u8> = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(error) => return Err(error.into()),
    };

    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return start_empty_after_corruption(&path);
    };
    let Some(version) = value
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
    else {
        return start_empty_after_corruption(&path);
    };
    if version > u64::from(LIBRARY_SCHEMA_VERSION) {
        let found: u32 = u32::try_from(version).unwrap_or(u32::MAX);
        return Err(StoreError::NewerSchema { found });
    }
    match serde_json::from_value::<StoredLibrary>(value) {
        Ok(stored) => Ok(stored.games),
        Err(error) => {
            tracing::error!(%error, "the library file does not have the expected shape");
            start_empty_after_corruption(&path)
        }
    }
}

/// Moves the unreadable file to `library.json.bad` and returns an empty library.
fn start_empty_after_corruption(path: &Path) -> Result<HashMap<GameId, LibraryEntry>, StoreError> {
    let mut aside_name: OsString = path.as_os_str().to_owned();
    aside_name.push(".bad");
    let aside: PathBuf = PathBuf::from(aside_name);

    // Windows cannot rename over an existing file; an older `.bad` is not worth keeping.
    let _ = std::fs::remove_file(&aside);
    std::fs::rename(path, &aside)?;
    tracing::error!(
        moved_to = %aside.display(),
        "the library file could not be read; it was moved aside and the library starts empty"
    );
    Ok(HashMap::new())
}

/// Writes `<dir>/library.json` atomically. Blocking: call it from
/// `spawn_blocking` when running inside async code.
pub fn save_library(dir: &Path, games: &HashMap<GameId, LibraryEntry>) -> Result<(), StoreError> {
    let stored = StoredLibrary {
        schema_version: LIBRARY_SCHEMA_VERSION,
        games: games
            .iter()
            .map(|(id, entry)| {
                let mut saved: LibraryEntry = entry.clone();
                saved.install = entry.install.for_saving();
                (*id, saved)
            })
            .collect(),
    };
    let bytes: Vec<u8> = serde_json::to_vec_pretty(&stored)?;
    write_atomic(&dir.join(LIBRARY_FILE), &bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{EnvVar, Install, LaunchSettings, RunnerPick};
    use tempfile::TempDir;

    fn entry_with(install: Install) -> LibraryEntry {
        LibraryEntry {
            install,
            install_folder: Some(PathBuf::from("/games/Some Game")),
            executable: Some(PathBuf::from("/games/Some Game/game.exe")),
            executable_chosen: true,
            cover: Some("abc.png".to_owned()),
            cover_cleared: true,
            play_seconds: 3720,
            last_played: Some(1_700_000_000),
            launch: LaunchSettings {
                runner: RunnerPick::Wine,
                own_prefix: true,
                args: "-windowed".to_owned(),
                env: vec![EnvVar {
                    name: "DXVK_HUD".to_owned(),
                    value: "fps".to_owned(),
                }],
            },
        }
    }

    #[test]
    fn missing_file_is_an_empty_library() {
        let dir = TempDir::new().unwrap();
        assert!(load_library(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn round_trip_keeps_every_field() {
        let dir = TempDir::new().unwrap();
        let id = GameId::new();
        let mut games = HashMap::new();
        games.insert(id, entry_with(Install::Installed));

        save_library(dir.path(), &games).unwrap();
        let loaded = load_library(dir.path()).unwrap();

        assert_eq!(loaded, games);
    }

    #[test]
    fn every_install_state_loads_as_its_saved_form() {
        let states: Vec<Install> = vec![
            Install::NotChecked,
            Install::Verifying { percent: 55 },
            Install::VerifyFailed {
                bad: 2,
                message: "a differs".to_owned(),
            },
            Install::Ready { checked: true },
            Install::SettingUp { checked: false },
            Install::SetupFailed {
                message: "Setup closed with code 1.".to_owned(),
            },
            Install::Installed,
        ];
        for state in states {
            let dir = TempDir::new().unwrap();
            let id = GameId::new();
            let mut games = HashMap::new();
            games.insert(id, entry_with(state.clone()));

            save_library(dir.path(), &games).unwrap();
            let loaded = load_library(dir.path()).unwrap();

            assert_eq!(loaded[&id].install, state.for_saving(), "state {state:?}");
        }
    }

    #[test]
    fn running_states_are_never_written() {
        let dir = TempDir::new().unwrap();
        let mut games = HashMap::new();
        games.insert(GameId::new(), entry_with(Install::Verifying { percent: 5 }));
        games.insert(
            GameId::new(),
            entry_with(Install::SettingUp { checked: true }),
        );

        save_library(dir.path(), &games).unwrap();
        let text: String = std::fs::read_to_string(dir.path().join(LIBRARY_FILE)).unwrap();

        assert!(!text.contains("verifying"));
        assert!(!text.contains("setting_up"));
    }

    #[test]
    fn unknown_state_loads_as_not_checked() {
        let dir = TempDir::new().unwrap();
        let id = GameId::new();
        let text: String = format!(
            r#"{{"schema_version":1,"games":{{"{}":{{"install":{{"state":"teleporting"}},"play_seconds":9}}}}}}"#,
            serde_json::to_value(id).unwrap().as_str().unwrap()
        );
        std::fs::write(dir.path().join(LIBRARY_FILE), text).unwrap();

        let loaded = load_library(dir.path()).unwrap();

        assert_eq!(loaded[&id].install, Install::NotChecked);
        assert_eq!(loaded[&id].play_seconds, 9, "the rest of the entry is kept");
    }

    #[test]
    fn corrupt_file_is_set_aside_and_gives_an_empty_library() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join(LIBRARY_FILE), b"{ not json").unwrap();

        let loaded = load_library(dir.path()).unwrap();

        assert!(loaded.is_empty());
        assert!(!dir.path().join(LIBRARY_FILE).exists());
        assert_eq!(
            std::fs::read(dir.path().join("library.json.bad")).unwrap(),
            b"{ not json"
        );
    }

    #[test]
    fn wrong_shape_is_set_aside_too() {
        let dir = TempDir::new().unwrap();
        std::fs::write(
            dir.path().join(LIBRARY_FILE),
            br#"{"schema_version":1,"games":[1,2]}"#,
        )
        .unwrap();

        assert!(load_library(dir.path()).unwrap().is_empty());
        assert!(dir.path().join("library.json.bad").exists());
    }

    #[test]
    fn newer_schema_is_refused_and_left_alone() {
        let dir = TempDir::new().unwrap();
        std::fs::write(
            dir.path().join(LIBRARY_FILE),
            br#"{"schema_version":99,"games":{}}"#,
        )
        .unwrap();

        let result = load_library(dir.path());

        assert!(matches!(result, Err(StoreError::NewerSchema { found: 99 })));
        assert!(dir.path().join(LIBRARY_FILE).exists());
    }
}
