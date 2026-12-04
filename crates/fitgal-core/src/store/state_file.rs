//! The state file (`state.json`): every game and file, as pretty JSON.
//!
//! The JSON shape is described by the `Stored*` structs below, kept apart from
//! the in-memory types in `queue/`, so the file format can stay stable while
//! the program's types change.
//!
//! Rules applied when saving and loading:
//!
//! - Active statuses are never written; they are saved as `paused`.
//! - Only the page link is written, never a direct URL or a cookie.
//! - Loading refuses a newer `schema_version`, moves an unreadable file aside,
//!   and repairs each file from what is on disk (see [`recover_from_disk`]).

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use url::Url;

use super::{SCHEMA_VERSION, read_schema_version, refuse_newer};
use crate::download::Destination;
use crate::error::StoreError;
use crate::extract::{DeleteMode, Extraction};
use crate::links::{ParsedLink, parse_link};
use crate::queue::state::status_after_restart;
use crate::queue::{FailReason, File, FileId, FileStatus, Game, GameId, Origin};
use crate::trust::check_page_trusted;

/// The state file's name inside the app-data folder.
pub const STATE_FILE: &str = "state.json";

/// Stands in for a saved link that no longer parses, so the file can still be
/// listed (as failed) and removed. It is never downloaded: the file is `Failed`.
const UNREADABLE_LINK: &str = "https://fuckingfast.co/unreadable#unreadable-link";

/// The whole file.
#[derive(Serialize, Deserialize)]
struct StoredState {
    schema_version: u32,
    games: Vec<StoredGame>,
}

/// One game. Unknown fields (for example a later `install_dir`) are ignored on load.
#[derive(Serialize, Deserialize)]
struct StoredGame {
    id: GameId,
    name: String,
    folder: PathBuf,
    created_at: u64,
    /// Absent when unknown; an origin kind this build does not know also
    /// loads as absent (see [`lenient_origin`]).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_origin"
    )]
    origin: Option<StoredOrigin>,
    /// True if the game only downloads in the schedule window. Absent in files
    /// saved before scheduling existed, and omitted when false.
    #[serde(default, skip_serializing_if = "is_false")]
    scheduled: bool,
    /// The unpacking layer. Absent in files saved before extraction existed and
    /// omitted when `not_started`; an unreadable value loads as `not_started`
    /// (see [`lenient_extraction`]).
    #[serde(
        default = "not_started",
        skip_serializing_if = "is_not_started",
        deserialize_with = "lenient_extraction"
    )]
    extraction: Extraction,
    /// True if the archives are deleted after a successful extraction. Absent
    /// in older files and omitted when false.
    #[serde(default, skip_serializing_if = "is_false")]
    delete_archives: bool,
    /// When the archives are deleted. Omitted for the default `after_all`; an
    /// unreadable value loads as `after_all` (see [`lenient_delete_mode`]).
    #[serde(
        default,
        skip_serializing_if = "is_default_mode",
        deserialize_with = "lenient_delete_mode"
    )]
    delete_mode: DeleteMode,
    /// Page links the user removed from the checklist, as link text, in
    /// checklist order. Absent in older files and omitted when empty; entries
    /// that no longer parse are dropped on load.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    left_out: Vec<String>,
    files: Vec<StoredFile>,
}

/// The saved origin: a lowercase `kind` tag, plus `name` for `text_file` and
/// `url` for `page`.
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum StoredOrigin {
    Pasted,
    TextFile { name: String },
    Page { url: String },
    Local,
}

impl From<&Origin> for StoredOrigin {
    fn from(origin: &Origin) -> StoredOrigin {
        match origin {
            Origin::Pasted => StoredOrigin::Pasted,
            Origin::TextFile { name } => StoredOrigin::TextFile { name: name.clone() },
            Origin::Page { url } => StoredOrigin::Page {
                url: url.as_str().to_owned(),
            },
            Origin::Local => StoredOrigin::Local,
        }
    }
}

impl StoredOrigin {
    /// The in-memory origin. A page URL was checked when it was loaded, so a
    /// failed parse here (which cannot happen) just yields no origin.
    fn into_origin(self) -> Option<Origin> {
        match self {
            StoredOrigin::Pasted => Some(Origin::Pasted),
            StoredOrigin::TextFile { name } => Some(Origin::TextFile { name }),
            StoredOrigin::Page { url } => Url::parse(&url).ok().map(|url| Origin::Page { url }),
            StoredOrigin::Local => Some(Origin::Local),
        }
    }
}

/// Reads a game's origin without ever failing the whole file: a value this
/// build cannot read (for example a kind added by a later version), or a page
/// URL that is not a trusted FitGirl page, is logged and loads as `None`, so
/// the game and its files are kept. A page URL can carry a secret (a paste
/// link's `#key`), so the log lines never include the URL or a parser error
/// that quotes it: only the host of an untrusted one.
fn lenient_origin<'de, D>(deserializer: D) -> Result<Option<StoredOrigin>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value: Option<serde_json::Value> = Option::deserialize(deserializer)?;
    let Some(value) = value else {
        return Ok(None);
    };
    match serde_json::from_value::<StoredOrigin>(value) {
        Ok(StoredOrigin::Page { url }) => match Url::parse(&url) {
            Ok(parsed) => match check_page_trusted(&parsed) {
                Ok(()) => Ok(Some(StoredOrigin::Page { url })),
                Err(untrusted) => {
                    tracing::warn!(host = %untrusted.host, "untrusted page origin; loading the game without it");
                    Ok(None)
                }
            },
            Err(_) => {
                tracing::warn!("unreadable page origin; loading the game without it");
                Ok(None)
            }
        },
        Ok(origin) => Ok(Some(origin)),
        Err(_) => {
            tracing::warn!("unknown game origin; loading the game without it");
            Ok(None)
        }
    }
}

/// The extraction state of a game that has none stored.
fn not_started() -> Extraction {
    Extraction::NotStarted
}

/// Serde helper: leave `not_started` out of the file.
fn is_not_started(extraction: &Extraction) -> bool {
    *extraction == Extraction::NotStarted
}

/// Reads a game's extraction state without ever failing the whole file: a
/// value this build cannot read (for example a state added by a later
/// version) is logged and loads as `not_started`, so the game and its files
/// are kept. A stored `extracting` (never written by this build) loads as
/// `interrupted`, since nothing is running after a restart.
fn lenient_extraction<'de, D>(deserializer: D) -> Result<Extraction, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value: Option<serde_json::Value> = Option::deserialize(deserializer)?;
    let Some(value) = value else {
        return Ok(Extraction::NotStarted);
    };
    match serde_json::from_value::<Extraction>(value) {
        Ok(extraction) => Ok(extraction.for_saving()),
        Err(_) => {
            tracing::warn!("unknown extraction state; loading the game as not started");
            Ok(Extraction::NotStarted)
        }
    }
}

/// Serde helper: leave the default `after_all` out of the file.
fn is_default_mode(mode: &DeleteMode) -> bool {
    *mode == DeleteMode::AfterAll
}

/// Reads a game's delete mode without ever failing the whole file: a value
/// this build cannot read is logged and loads as `after_all`, the mode that
/// deletes nothing until every set has unpacked.
fn lenient_delete_mode<'de, D>(deserializer: D) -> Result<DeleteMode, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value: Option<serde_json::Value> = Option::deserialize(deserializer)?;
    let Some(value) = value else {
        return Ok(DeleteMode::AfterAll);
    };
    match serde_json::from_value::<DeleteMode>(value) {
        Ok(mode) => Ok(mode),
        Err(_) => {
            tracing::warn!("unknown delete mode; loading the game as after_all");
            Ok(DeleteMode::AfterAll)
        }
    }
}

/// One file. `link` is the page link as text; the status is flattened in, so
/// the JSON reads `"status": "paused"` next to the other fields.
#[derive(Serialize, Deserialize)]
struct StoredFile {
    id: FileId,
    link: String,
    #[serde(flatten)]
    status: StoredStatus,
    bytes_done: u64,
    bytes_total: Option<u64>,
    attempts: u32,
    last_error: Option<String>,
    /// True after a link replace kept the bytes (see `File::link_replaced`).
    /// Absent in files saved before the flag existed and omitted when false.
    #[serde(default, skip_serializing_if = "is_false")]
    link_replaced: bool,
}

/// The saved status: a lowercase `status` tag, plus `reason` for `failed`.
///
/// The active variants exist only so that an older file that contains them
/// still loads; saving never produces them (see [`StoredStatus::for_saving`]).
///
/// `WaitingForSchedule` and the per-game `scheduled` flag are new: if the user
/// saves a scheduled game and then goes back to an older build, that build
/// cannot read the status, so it sets the state file aside (see
/// [`load_state`]) and starts empty. The files on disk are untouched.
#[derive(Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum StoredStatus {
    Queued,
    Resolving,
    WaitingForUser,
    Downloading,
    Verifying,
    Retrying { attempt: u32 },
    Paused,
    WaitingForSchedule,
    Failed { reason: FailReason },
    Done,
}

impl StoredStatus {
    /// The status to write: `Queued` as it is (it says what the user asked
    /// for), active statuses as `Paused`, or as `WaitingForSchedule` in a
    /// scheduled game (see [`status_after_restart`]).
    fn for_saving(status: &FileStatus, scheduled: bool) -> StoredStatus {
        if *status == FileStatus::Queued {
            return StoredStatus::Queued;
        }
        match status_after_restart(status, scheduled) {
            FileStatus::Failed(reason) => StoredStatus::Failed { reason },
            FileStatus::Done => StoredStatus::Done,
            FileStatus::WaitingForSchedule => StoredStatus::WaitingForSchedule,
            // `status_after_restart` leaves only `Paused` among the rest.
            _ => StoredStatus::Paused,
        }
    }

    /// The in-memory status, exactly as stored (before the restart rule).
    fn into_status(self) -> FileStatus {
        match self {
            StoredStatus::Queued => FileStatus::Queued,
            StoredStatus::Resolving => FileStatus::Resolving,
            StoredStatus::WaitingForUser => FileStatus::WaitingForUser,
            StoredStatus::Downloading => FileStatus::Downloading,
            StoredStatus::Verifying => FileStatus::Verifying,
            StoredStatus::Retrying { attempt } => FileStatus::Retrying { attempt },
            StoredStatus::Paused => FileStatus::Paused,
            StoredStatus::WaitingForSchedule => FileStatus::WaitingForSchedule,
            StoredStatus::Failed { reason } => FileStatus::Failed(reason),
            StoredStatus::Done => FileStatus::Done,
        }
    }
}

/// Serde helper: leave a `false` flag out of the file.
fn is_false(value: &bool) -> bool {
    !*value
}

/// The JSON text for `games`. Active files are written as `paused`.
pub fn encode_state(games: &[Game]) -> Result<Vec<u8>, StoreError> {
    let stored = StoredState {
        schema_version: SCHEMA_VERSION,
        games: games.iter().map(store_game).collect(),
    };
    Ok(serde_json::to_vec_pretty(&stored)?)
}

/// The stored form of one game.
fn store_game(game: &Game) -> StoredGame {
    StoredGame {
        id: game.id,
        name: game.name.clone(),
        folder: game.folder.clone(),
        created_at: game.created_at,
        origin: game.origin.as_ref().map(StoredOrigin::from),
        scheduled: game.scheduled,
        extraction: game.extraction.for_saving(),
        delete_archives: game.delete_archives,
        delete_mode: game.delete_mode,
        left_out: game
            .left_out
            .iter()
            .map(|link| link.url().to_string())
            .collect(),
        files: game
            .files
            .iter()
            .map(|file| store_file(file, game.scheduled))
            .collect(),
    }
}

/// The stored form of one file: the page link as text, active status as
/// `paused` (or `waiting_for_schedule` in a scheduled game).
fn store_file(file: &File, scheduled: bool) -> StoredFile {
    StoredFile {
        id: file.id,
        link: file.link.url().to_string(),
        status: StoredStatus::for_saving(&file.status, scheduled),
        bytes_done: file.bytes_done,
        bytes_total: file.bytes_total,
        attempts: file.attempts,
        last_error: file.last_error.clone(),
        link_replaced: file.link_replaced,
    }
}

/// Reads `<dir>/state.json` and repairs it for a fresh start.
///
/// - No file: an empty queue.
/// - Not valid state JSON: the file is renamed to `state.json.corrupt-<unix seconds>`,
///   an error is logged and the queue starts empty. The user's downloaded files are untouched.
/// - A `schema_version` newer than ours: [`StoreError::NewerSchema`], and the file is left as it is.
/// - Each file is repaired as described on [`restore_file`].
pub fn load_state(dir: &Path) -> Result<Vec<Game>, StoreError> {
    let path: PathBuf = dir.join(STATE_FILE);
    let bytes: Vec<u8> = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };

    let Some(version) = read_schema_version(&bytes) else {
        return start_empty_after_corruption(&path);
    };
    refuse_newer(version)?;
    let stored: StoredState = match serde_json::from_slice(&bytes) {
        Ok(stored) => stored,
        Err(error) => {
            tracing::error!(%error, "the state file does not have the expected shape");
            return start_empty_after_corruption(&path);
        }
    };
    let mut games: Vec<Game> = stored.games.into_iter().map(restore_game).collect();
    drop_left_out_that_are_files(&mut games);
    Ok(games)
}

/// Moves the unreadable state file out of the way and returns an empty queue.
fn start_empty_after_corruption(path: &Path) -> Result<Vec<Game>, StoreError> {
    let seconds: u64 = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();
    let mut aside_name = path.as_os_str().to_owned();
    aside_name.push(format!(".corrupt-{seconds}"));
    let aside: PathBuf = PathBuf::from(aside_name);

    std::fs::rename(path, &aside)?;
    tracing::error!(
        moved_to = %aside.display(),
        "the state file could not be read; it was moved aside and the queue starts empty"
    );
    Ok(Vec::new())
}

fn restore_game(stored: StoredGame) -> Game {
    let scheduled: bool = stored.scheduled;
    // Once the archives are deleted their files are meant to be gone: the disk
    // must not be used to repair them.
    let archives_removed: bool = matches!(
        stored.extraction,
        Extraction::Done {
            archives_removed: true
        }
    );
    let files: Vec<File> = stored
        .files
        .into_iter()
        .filter_map(|file| restore_file(file, &stored.folder, scheduled, archives_removed))
        .collect();
    // Neither the link text nor the parse error is logged: the link can carry
    // a paste key, and the error repeats the link's host.
    let left_out: Vec<ParsedLink> = stored
        .left_out
        .iter()
        .filter_map(|text| {
            let parsed = parse_link(text).ok();
            if parsed.is_none() {
                tracing::warn!("a left-out link no longer parses; it was dropped");
            }
            parsed
        })
        .collect();
    Game {
        id: stored.id,
        name: stored.name,
        folder: stored.folder,
        created_at: stored.created_at,
        origin: stored.origin.and_then(StoredOrigin::into_origin),
        scheduled,
        extraction: stored.extraction,
        delete_archives: stored.delete_archives,
        delete_mode: stored.delete_mode,
        files,
        left_out,
    }
}

/// Removes every left-out link whose file id is held by a file of any game
/// (including its own game): a link is either a file or left out, never both.
/// Runs once every game is restored. The link text is never logged.
fn drop_left_out_that_are_files(games: &mut [Game]) {
    let held: std::collections::HashSet<String> = games
        .iter()
        .flat_map(|game| game.files.iter())
        .map(|file| file.link.file_id().to_string())
        .collect();
    for game in games.iter_mut() {
        game.left_out.retain(|link| {
            let keep: bool = !held.contains(link.file_id());
            if !keep {
                tracing::warn!("a left-out link is already a file of a game; it was dropped");
            }
            keep
        });
    }
}

/// Turns a stored file into a live one:
///
/// - a link that no longer parses keeps the file in the list with a
///   placeholder link (see [`is_unreadable_link`]): `Done` stays `Done`,
///   anything else becomes `Failed(Io)`, and `last_error` holds the raw link
///   text so it is not lost (this should not happen: links were valid when saved);
/// - an active or queued status becomes `Paused` (FR-23), or
///   `WaitingForSchedule` in a scheduled game;
/// - the disk is consulted by [`recover_from_disk`].
///
/// Returns `None` only if even the placeholder link cannot be built, which
/// would be a bug; the file is then dropped with an error log.
fn restore_file(
    stored: StoredFile,
    folder: &Path,
    scheduled: bool,
    archives_removed: bool,
) -> Option<File> {
    let (link, parse_error): (ParsedLink, Option<String>) = match parse_link(&stored.link) {
        Ok(link) => (link, None),
        Err(error) => match parse_link(UNREADABLE_LINK) {
            Ok(placeholder) => (placeholder, Some(error.to_string())),
            Err(placeholder_error) => {
                tracing::error!(%placeholder_error, "dropping a file with an unreadable link");
                return None;
            }
        },
    };
    let mut file = File {
        id: stored.id,
        link,
        status: status_after_restart(&stored.status.into_status(), scheduled),
        bytes_done: stored.bytes_done,
        bytes_total: stored.bytes_total,
        attempts: stored.attempts,
        last_error: stored.last_error,
        link_replaced: stored.link_replaced,
    };
    match parse_error {
        Some(error) => {
            tracing::warn!(%error, "a saved link could not be read");
            if file.status != FileStatus::Done {
                file.status = FileStatus::Failed(FailReason::Io);
            }
            file.last_error = Some(format!("the saved link could not be read: {}", stored.link));
        }
        None if archives_removed => {}
        None => recover_from_disk(&mut file, folder),
    }
    Some(file)
}

/// True for the placeholder link given to a file whose saved link could not
/// be read. Such a file must never be started, retried or redownloaded.
pub fn is_unreadable_link(link: &ParsedLink) -> bool {
    link.url().as_str() == UNREADABLE_LINK
}

/// Crash recovery for a file that is not `Done` (requirements C8):
///
/// - If a `.part` file exists, it is the truth for resuming: `bytes_done` is its length.
/// - Otherwise, if the final file exists and its size equals `bytes_total`, the
///   download finished but the app died before saving: the file is `Done`.
fn recover_from_disk(file: &mut File, folder: &Path) {
    if file.status == FileStatus::Done {
        return;
    }
    let destination = Destination {
        folder: folder.to_path_buf(),
        filename: file.link.filename().to_string(),
        known_total: None,
        restart_on_size_change: false,
    };
    if let Some(part_length) = file_length(&destination.part_path()) {
        file.bytes_done = part_length;
        return;
    }
    let final_length: Option<u64> = file_length(&destination.final_path());
    if let Some(total) = file.bytes_total
        && final_length == Some(total)
    {
        file.status = FileStatus::Done;
        file.bytes_done = total;
        file.last_error = None;
    }
}

/// The size of a file, or `None` if it cannot be read (usually: it is not there).
fn file_length(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().map(|metadata| metadata.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::test_support::{file, game};
    use tempfile::TempDir;

    fn link(name: &str) -> ParsedLink {
        parse_link(&format!("https://fuckingfast.co/id{name}#{name}.rar")).unwrap()
    }

    /// One game in `folder` holding one file with the given status and sizes.
    fn game_with_file(
        folder: &Path,
        status: FileStatus,
        bytes_done: u64,
        bytes_total: Option<u64>,
    ) -> Game {
        let mut stored_file = file(status);
        stored_file.link = link("a");
        stored_file.bytes_done = bytes_done;
        stored_file.bytes_total = bytes_total;
        let mut stored_game = game(vec![stored_file]);
        stored_game.folder = folder.to_path_buf();
        stored_game
    }

    fn write_state(dir: &Path, games: &[Game]) {
        std::fs::write(dir.join(STATE_FILE), encode_state(games).unwrap()).unwrap();
    }

    fn only_file(games: &[Game]) -> &File {
        &games[0].files[0]
    }

    #[test]
    fn state_round_trips() {
        let dir = TempDir::new().unwrap();
        let mut first = game_with_file(
            &dir.path().join("one"),
            FileStatus::Failed(FailReason::HttpStatus(503)),
            10,
            Some(100),
        );
        first.files[0].attempts = 5;
        first.files[0].last_error = Some("gave up".to_string());
        let mut second = game_with_file(&dir.path().join("two"), FileStatus::Paused, 0, None);
        second.files.push({
            let mut done = file(FileStatus::Paused);
            done.link = link("b");
            done.bytes_done = 7;
            done
        });
        second.created_at = 1_795_000_000;
        let games = vec![first, second];
        write_state(dir.path(), &games);

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(loaded, games);
    }

    #[test]
    fn queued_is_saved_as_queued_and_loads_as_paused() {
        let dir = TempDir::new().unwrap();
        let games = vec![game_with_file(dir.path(), FileStatus::Queued, 0, None)];
        let text = String::from_utf8(encode_state(&games).unwrap()).unwrap();
        assert!(text.contains(r#""status": "queued""#), "{text}");
        write_state(dir.path(), &games);

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(only_file(&loaded).status, FileStatus::Paused);
    }

    #[test]
    fn active_status_is_saved_as_paused() {
        let dir = TempDir::new().unwrap();
        let active = [
            FileStatus::Resolving,
            FileStatus::WaitingForUser,
            FileStatus::Downloading,
            FileStatus::Verifying,
            FileStatus::Retrying { attempt: 3 },
        ];
        for status in active {
            let games = vec![game_with_file(dir.path(), status, 0, None)];
            let text = String::from_utf8(encode_state(&games).unwrap()).unwrap();

            assert!(text.contains(r#""status": "paused""#), "{status:?}: {text}");
        }
    }

    #[test]
    fn older_files_with_active_statuses_load_as_paused() {
        let dir = TempDir::new().unwrap();
        let json = format!(
            r#"{{ "schema_version": 1, "games": [{{
                "id": "{}", "name": "G", "folder": "{}", "created_at": 1,
                "files": [{{ "id": "{}", "link": "https://fuckingfast.co/abc#a.rar",
                    "status": "downloading", "bytes_done": 0, "bytes_total": null,
                    "attempts": 0, "last_error": null }}] }}] }}"#,
            uuid::Uuid::new_v4(),
            dir.path().display(),
            uuid::Uuid::new_v4(),
        );
        std::fs::write(dir.path().join(STATE_FILE), json).unwrap();

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(only_file(&loaded).status, FileStatus::Paused);
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let dir = TempDir::new().unwrap();
        let games = vec![game_with_file(dir.path(), FileStatus::Paused, 0, None)];
        let mut value: serde_json::Value =
            serde_json::from_slice(&encode_state(&games).unwrap()).unwrap();
        value["future_top_level"] = serde_json::json!(true);
        value["games"][0]["install_dir"] = serde_json::json!("/somewhere");
        value["games"][0]["files"][0]["executable"] = serde_json::json!("run.exe");
        std::fs::write(dir.path().join(STATE_FILE), value.to_string()).unwrap();

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(loaded, games);
    }

    #[test]
    fn newer_schema_is_refused_and_file_kept() {
        let dir = TempDir::new().unwrap();
        let text = r#"{ "schema_version": 99, "games": "a shape this build cannot read" }"#;
        std::fs::write(dir.path().join(STATE_FILE), text).unwrap();

        let result = load_state(dir.path());

        assert!(matches!(result, Err(StoreError::NewerSchema { found: 99 })));
        let after = std::fs::read_to_string(dir.path().join(STATE_FILE)).unwrap();
        assert_eq!(after, text);
    }

    #[test]
    fn corrupt_state_is_moved_aside_and_queue_starts_empty() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join(STATE_FILE), b"{ this is not json").unwrap();

        let loaded = load_state(dir.path()).unwrap();

        assert!(loaded.is_empty());
        assert!(!dir.path().join(STATE_FILE).exists());
        let aside: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("state.json.corrupt-"))
            .collect();
        assert_eq!(aside.len(), 1, "{aside:?}");
    }

    #[test]
    fn missing_state_gives_empty_queue() {
        let dir = TempDir::new().unwrap();

        assert!(load_state(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn final_file_with_matching_size_and_no_part_loads_as_done() {
        // The app died after renaming `.part` to the final name, before saving.
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("a.rar"), [0u8; 100]).unwrap();
        write_state(
            dir.path(),
            &[game_with_file(
                dir.path(),
                FileStatus::Downloading,
                60,
                Some(100),
            )],
        );

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(only_file(&loaded).status, FileStatus::Done);
        assert_eq!(only_file(&loaded).bytes_done, 100);
    }

    #[test]
    fn final_file_with_matching_size_and_a_part_stays_paused() {
        // Both files exist: the `.part` is the truth for resuming.
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("a.rar"), [0u8; 100]).unwrap();
        std::fs::write(dir.path().join("a.rar.part"), [0u8; 70]).unwrap();
        write_state(
            dir.path(),
            &[game_with_file(
                dir.path(),
                FileStatus::Downloading,
                10,
                Some(100),
            )],
        );

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(only_file(&loaded).status, FileStatus::Paused);
        assert_eq!(only_file(&loaded).bytes_done, 70);
    }

    #[test]
    fn final_file_with_another_size_stays_paused() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("a.rar"), [0u8; 40]).unwrap();
        write_state(
            dir.path(),
            &[game_with_file(
                dir.path(),
                FileStatus::Downloading,
                40,
                Some(100),
            )],
        );

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(only_file(&loaded).status, FileStatus::Paused);
    }

    #[test]
    fn part_length_becomes_bytes_done_on_load() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("a.rar.part"), [0u8; 70]).unwrap();
        write_state(
            dir.path(),
            &[game_with_file(
                dir.path(),
                FileStatus::Downloading,
                10,
                Some(100),
            )],
        );

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(only_file(&loaded).status, FileStatus::Paused);
        assert_eq!(only_file(&loaded).bytes_done, 70);
    }

    #[test]
    fn unparseable_link_loads_as_failed() {
        let dir = TempDir::new().unwrap();
        let games = vec![game_with_file(dir.path(), FileStatus::Paused, 0, None)];
        let mut value: serde_json::Value =
            serde_json::from_slice(&encode_state(&games).unwrap()).unwrap();
        value["games"][0]["files"][0]["link"] = serde_json::json!("not a link");
        std::fs::write(dir.path().join(STATE_FILE), value.to_string()).unwrap();

        let loaded = load_state(dir.path()).unwrap();

        let loaded_file = only_file(&loaded);
        assert_eq!(loaded_file.status, FileStatus::Failed(FailReason::Io));
        let message: &str = loaded_file.last_error.as_deref().unwrap();
        assert!(message.contains("saved link"), "{message}");
        assert!(
            message.contains("not a link"),
            "the raw text is kept: {message}"
        );
        assert_eq!(loaded_file.id, games[0].files[0].id);
    }

    #[test]
    fn unreadable_done_file_stays_done() {
        let dir = TempDir::new().unwrap();
        let games = vec![game_with_file(dir.path(), FileStatus::Done, 9, Some(9))];
        let mut value: serde_json::Value =
            serde_json::from_slice(&encode_state(&games).unwrap()).unwrap();
        value["games"][0]["files"][0]["link"] = serde_json::json!("not a link");
        std::fs::write(dir.path().join(STATE_FILE), value.to_string()).unwrap();

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(only_file(&loaded).status, FileStatus::Done);
        assert!(is_unreadable_link(&only_file(&loaded).link));
    }

    #[test]
    fn schema_version_beyond_u32_counts_as_newer() {
        let dir = TempDir::new().unwrap();
        let text = r#"{ "schema_version": 99999999999, "games": [] }"#;
        std::fs::write(dir.path().join(STATE_FILE), text).unwrap();

        let result = load_state(dir.path());

        assert!(matches!(
            result,
            Err(StoreError::NewerSchema { found: u32::MAX })
        ));
        assert!(dir.path().join(STATE_FILE).exists());
    }

    #[test]
    fn stored_json_has_no_direct_url_fields() {
        let dir = TempDir::new().unwrap();
        let mut games = vec![game_with_file(
            dir.path(),
            FileStatus::Downloading,
            5,
            Some(9),
        )];
        games[0].files[0].last_error = Some("network error: connection reset".to_string());
        let text = String::from_utf8(encode_state(&games).unwrap()).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();

        let mut urls: Vec<String> = Vec::new();
        let mut keys: Vec<String> = Vec::new();
        collect_urls_and_keys(&value, &mut urls, &mut keys);

        let page_link: String = games[0].files[0].link.url().to_string();
        assert_eq!(urls, vec![page_link.clone()]);
        assert!(
            !text.replace(&page_link, "").contains("http"),
            "no URL besides the page link may appear: {text}"
        );
        assert!(
            keys.iter()
                .all(|key| !key.contains("url") && !key.contains("cookie")),
            "{keys:?}"
        );
    }

    /// A hand-written v1 file with one game and one file; `extra` is spliced
    /// into the game object (for example an `"origin": …,` entry).
    fn write_game_json(dir: &Path, extra: &str) {
        let json = format!(
            r#"{{ "schema_version": 1, "games": [{{
                "id": "{}", "name": "G", "folder": "{}", "created_at": 1, {extra}
                "files": [{{ "id": "{}", "link": "https://fuckingfast.co/abc#a.rar",
                    "status": "paused", "bytes_done": 0, "bytes_total": null,
                    "attempts": 0, "last_error": null }}] }}] }}"#,
            uuid::Uuid::new_v4(),
            dir.display(),
            uuid::Uuid::new_v4(),
        );
        std::fs::write(dir.join(STATE_FILE), json).unwrap();
    }

    #[test]
    fn a_game_saved_before_origins_loads_without_one() {
        let dir = TempDir::new().unwrap();
        write_game_json(dir.path(), "");

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(loaded[0].origin, None);
        assert_eq!(loaded[0].files.len(), 1);
    }

    #[test]
    fn origins_round_trip() {
        let dir = TempDir::new().unwrap();
        let mut pasted = game_with_file(dir.path(), FileStatus::Paused, 0, None);
        pasted.origin = Some(Origin::Pasted);
        let mut from_file = game_with_file(dir.path(), FileStatus::Paused, 0, None);
        from_file.origin = Some(Origin::TextFile {
            name: "tlou.txt".into(),
        });
        let games = vec![pasted, from_file];
        write_state(dir.path(), &games);

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(loaded, games);
    }

    #[test]
    fn local_origin_round_trips_in_state_file() {
        let dir = TempDir::new().unwrap();
        let mut local = game_with_file(dir.path(), FileStatus::Paused, 0, None);
        local.files.clear();
        local.origin = Some(Origin::Local);
        let games = vec![local];
        write_state(dir.path(), &games);

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(loaded, games);
        let text = std::fs::read_to_string(dir.path().join("state.json")).unwrap();
        assert!(text.contains(r#""kind": "local""#) || text.contains(r#""kind":"local""#));
    }

    #[test]
    fn page_origin_round_trips_through_state_file() {
        let dir = TempDir::new().unwrap();
        let mut from_post = game_with_file(dir.path(), FileStatus::Paused, 0, None);
        from_post.origin = Some(Origin::Page {
            url: url::Url::parse("https://fitgirl-repacks.site/some-game/").unwrap(),
        });
        let mut from_paste = game_with_file(dir.path(), FileStatus::Paused, 0, None);
        from_paste.origin = Some(Origin::Page {
            url: url::Url::parse("https://paste.fitgirl-repacks.site/?abc#key").unwrap(),
        });
        let games = vec![from_post, from_paste];
        write_state(dir.path(), &games);

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(loaded, games);
    }

    #[test]
    fn untrusted_stored_page_url_loads_as_none_and_keeps_files() {
        for url in [
            "http://fitgirl-repacks.site/x/",
            "https://evil.example/x/",
            "https://fuckingfast.co/abc#a.rar",
            "not a url",
        ] {
            let dir = TempDir::new().unwrap();
            write_game_json(
                dir.path(),
                &format!(r#""origin": {{"kind": "page", "url": "{url}"}},"#),
            );

            let loaded = load_state(dir.path()).unwrap();

            assert_eq!(loaded.len(), 1, "{url}");
            assert_eq!(loaded[0].origin, None, "{url}");
            assert_eq!(loaded[0].files.len(), 1, "{url}");
        }
    }

    /// A `Write` that appends to a shared buffer, to capture log output.
    #[derive(Clone, Default)]
    struct LogBuffer(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for LogBuffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_bad_stored_page_url_is_never_logged() {
        let buffer = LogBuffer::default();
        let writer = buffer.clone();
        let dispatch = tracing::Dispatch::new(
            tracing_subscriber::fmt()
                .with_writer(move || writer.clone())
                .with_ansi(false)
                .finish(),
        );

        for url in [
            "https://exa mple.com/secret/path#SECRETKEY",
            "https://evil.example/secret/path#SECRETKEY",
            "http://fitgirl-repacks.site/secret/path#SECRETKEY",
        ] {
            let dir = TempDir::new().unwrap();
            write_game_json(
                dir.path(),
                &format!(r#""origin": {{"kind": "page", "url": "{url}"}},"#),
            );

            let loaded =
                tracing::dispatcher::with_default(&dispatch, || load_state(dir.path()).unwrap());

            assert_eq!(loaded[0].origin, None, "{url}");
        }

        let logs = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
        assert!(!logs.is_empty(), "the refusal should still be logged");
        assert!(!logs.contains("SECRETKEY"), "{logs}");
        assert!(!logs.contains("secret"), "{logs}");
    }

    #[test]
    fn an_unknown_origin_kind_loads_the_game_without_it() {
        let dir = TempDir::new().unwrap();
        write_game_json(
            dir.path(),
            r#""origin": {"kind": "from_the_future", "url": "https://fitgirl-repacks.site/x/"},"#,
        );

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].origin, None);
        assert_eq!(loaded[0].files.len(), 1);
        let aside: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".corrupt-"))
            .collect();
        assert!(aside.is_empty(), "the file must not be moved aside");
    }

    #[test]
    fn a_hand_written_origin_loads_as_the_matching_origin() {
        let cases = [
            (
                r#""origin": {"kind":"text_file","name":"tlou.txt"},"#,
                Origin::TextFile {
                    name: "tlou.txt".into(),
                },
            ),
            (r#""origin": {"kind":"pasted"},"#, Origin::Pasted),
        ];
        for (extra, expected) in cases {
            let dir = TempDir::new().unwrap();
            write_game_json(dir.path(), extra);

            let loaded = load_state(dir.path()).unwrap();

            assert_eq!(loaded[0].origin, Some(expected));
        }
    }

    #[test]
    fn a_missing_origin_is_not_written() {
        let dir = TempDir::new().unwrap();
        let games = vec![game_with_file(dir.path(), FileStatus::Paused, 0, None)];

        let text = String::from_utf8(encode_state(&games).unwrap()).unwrap();

        assert!(!text.contains("origin"), "{text}");
    }

    #[test]
    fn the_scheduled_flag_round_trips() {
        let dir = TempDir::new().unwrap();
        let mut scheduled = game_with_file(&dir.path().join("a"), FileStatus::Paused, 0, None);
        scheduled.scheduled = true;
        let mut plain = game_with_file(&dir.path().join("b"), FileStatus::Paused, 0, None);
        plain.files[0].link = link("b");
        write_state(dir.path(), &[scheduled, plain]);

        let loaded = load_state(dir.path()).unwrap();

        assert!(loaded[0].scheduled);
        assert!(!loaded[1].scheduled);
    }

    #[test]
    fn a_game_saved_before_scheduling_loads_as_unscheduled() {
        let dir = TempDir::new().unwrap();
        write_game_json(dir.path(), "");

        let loaded = load_state(dir.path()).unwrap();

        assert!(!loaded[0].scheduled);
    }

    #[test]
    fn an_unscheduled_game_does_not_write_the_flag() {
        let dir = TempDir::new().unwrap();
        let games = vec![game_with_file(dir.path(), FileStatus::Paused, 0, None)];

        let text = String::from_utf8(encode_state(&games).unwrap()).unwrap();

        assert!(!text.contains("scheduled"), "{text}");
    }

    #[test]
    fn a_waiting_file_is_saved_as_waiting_for_schedule_in_a_scheduled_game() {
        let dir = TempDir::new().unwrap();
        let mut game = game_with_file(dir.path(), FileStatus::WaitingForSchedule, 0, None);
        game.scheduled = true;

        let text = String::from_utf8(encode_state(&[game.clone()]).unwrap()).unwrap();
        assert!(
            text.contains(r#""status": "waiting_for_schedule""#),
            "{text}"
        );
        write_state(dir.path(), &[game]);

        let loaded = load_state(dir.path()).unwrap();
        assert_eq!(only_file(&loaded).status, FileStatus::WaitingForSchedule);
    }

    #[test]
    fn running_and_queued_files_of_a_scheduled_game_come_back_waiting_for_the_schedule() {
        let dir = TempDir::new().unwrap();
        let statuses = [
            FileStatus::Queued,
            FileStatus::Downloading,
            FileStatus::Resolving,
            FileStatus::WaitingForSchedule,
        ];
        for status in statuses {
            let mut game = game_with_file(dir.path(), status, 0, None);
            game.scheduled = true;
            write_state(dir.path(), &[game]);

            let loaded = load_state(dir.path()).unwrap();

            assert_eq!(
                only_file(&loaded).status,
                FileStatus::WaitingForSchedule,
                "{status:?}"
            );
        }
    }

    #[test]
    fn a_waiting_file_of_an_unscheduled_game_comes_back_paused() {
        let dir = TempDir::new().unwrap();
        let games = vec![game_with_file(
            dir.path(),
            FileStatus::WaitingForSchedule,
            0,
            None,
        )];
        write_state(dir.path(), &games);

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(only_file(&loaded).status, FileStatus::Paused);
    }

    #[test]
    fn a_hand_written_waiting_for_schedule_status_loads() {
        let dir = TempDir::new().unwrap();
        let json = format!(
            r#"{{ "schema_version": 1, "games": [{{
                "id": "{}", "name": "G", "folder": "{}", "created_at": 1, "scheduled": true,
                "files": [{{ "id": "{}", "link": "https://fuckingfast.co/abc#a.rar",
                    "status": "waiting_for_schedule", "bytes_done": 0, "bytes_total": null,
                    "attempts": 0, "last_error": null }}] }}] }}"#,
            uuid::Uuid::new_v4(),
            dir.path().display(),
            uuid::Uuid::new_v4(),
        );
        std::fs::write(dir.path().join(STATE_FILE), json).unwrap();

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(only_file(&loaded).status, FileStatus::WaitingForSchedule);
    }

    use crate::extract::ExtractFailure;

    /// The saved JSON of one game.
    fn saved_game_json(game: &Game) -> serde_json::Value {
        let value: serde_json::Value =
            serde_json::from_slice(&encode_state(std::slice::from_ref(game)).unwrap()).unwrap();
        value["games"][0].clone()
    }

    /// Writes one game's JSON, after `edit` changed the saved value, and loads it.
    fn load_edited(game: &Game, edit: impl FnOnce(&mut serde_json::Value)) -> Vec<Game> {
        let dir = TempDir::new().unwrap();
        let mut value: serde_json::Value =
            serde_json::from_slice(&encode_state(std::slice::from_ref(game)).unwrap()).unwrap();
        edit(&mut value["games"][0]);
        std::fs::write(
            dir.path().join(STATE_FILE),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        load_state(dir.path()).unwrap()
    }

    #[test]
    fn an_old_file_without_left_out_loads_it_empty() {
        let dir = TempDir::new().unwrap();
        write_game_json(dir.path(), "");

        let loaded = load_state(dir.path()).unwrap();

        assert!(loaded[0].left_out.is_empty());
    }

    #[test]
    fn an_empty_left_out_is_not_written() {
        let game = game_with_file(Path::new("/g"), FileStatus::Paused, 0, None);

        let value = saved_game_json(&game);

        assert!(value.get("left_out").is_none(), "{value}");
    }

    #[test]
    fn left_out_round_trips_in_order() {
        let mut game = game_with_file(Path::new("/g"), FileStatus::Paused, 0, None);
        game.left_out = vec![link("c"), link("a2"), link("b")];

        let value = saved_game_json(&game);
        assert_eq!(value["left_out"].as_array().unwrap().len(), 3);
        assert!(
            value["left_out"]
                .as_array()
                .unwrap()
                .iter()
                .all(|v| v.is_string())
        );

        let dir = TempDir::new().unwrap();
        write_state(dir.path(), std::slice::from_ref(&game));
        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(loaded[0].left_out, game.left_out);
    }

    #[test]
    fn a_left_out_entry_that_no_longer_parses_is_dropped_and_not_logged() {
        let buffer = LogBuffer::default();
        let writer = buffer.clone();
        let dispatch = tracing::Dispatch::new(
            tracing_subscriber::fmt()
                .with_writer(move || writer.clone())
                .with_ansi(false)
                .finish(),
        );
        let game = game_with_file(Path::new("/g"), FileStatus::Paused, 0, None);
        let valid = link("z");
        let valid_text = valid.url().to_string();

        let loaded = tracing::dispatcher::with_default(&dispatch, || {
            load_edited(&game, |value| {
                value["left_out"] = serde_json::json!(["https://example.com/x", valid_text]);
            })
        });

        assert_eq!(loaded[0].left_out, vec![valid]);
        let logs = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
        assert!(logs.contains("WARN"), "{logs}");
        assert!(!logs.contains("example.com"), "{logs}");
    }

    #[test]
    fn a_left_out_link_that_is_a_file_of_a_game_is_dropped_on_load() {
        let dir = TempDir::new().unwrap();
        let game_a = game_with_file(dir.path(), FileStatus::Paused, 0, None);
        let mut file_b = file(FileStatus::Paused);
        file_b.link = link("b");
        let mut game_b = game(vec![file_b]);
        game_b.folder = dir.path().join("b");
        // `a` is a file of game A, `b` a file of game B itself, `z` is free.
        game_b.left_out = vec![link("a"), link("b"), link("z")];
        write_state(dir.path(), &[game_a, game_b]);

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(loaded[1].left_out, vec![link("z")]);
    }

    #[test]
    fn an_old_file_without_extraction_loads_as_not_started() {
        let game = game_with_file(Path::new("/g"), FileStatus::Done, 9, Some(9));

        let loaded = load_edited(&game, |value| {
            let object = value.as_object_mut().unwrap();
            object.remove("extraction");
            object.remove("delete_archives");
        });

        assert_eq!(loaded[0].extraction, Extraction::NotStarted);
        assert!(!loaded[0].delete_archives);
        assert_eq!(loaded[0].files.len(), 1);
    }

    #[test]
    fn each_extraction_state_round_trips() {
        let dir = TempDir::new().unwrap();
        let states = [
            Extraction::NotStarted,
            Extraction::Interrupted,
            Extraction::Done {
                archives_removed: false,
            },
            Extraction::Done {
                archives_removed: true,
            },
            Extraction::Failed {
                reason: ExtractFailure::NeedsPassword,
                message: "m".to_string(),
            },
        ];
        for state in states {
            let mut game = game_with_file(dir.path(), FileStatus::Done, 9, Some(9));
            game.extraction = state.clone();
            let saved = saved_game_json(&game);
            if state == Extraction::NotStarted {
                assert!(saved.get("extraction").is_none(), "{saved}");
            }
            write_state(dir.path(), std::slice::from_ref(&game));

            let loaded = load_state(dir.path()).unwrap();

            assert_eq!(loaded, vec![game], "{state:?}");
        }
    }

    #[test]
    fn extraction_is_saved_as_a_tag() {
        let mut game = game_with_file(Path::new("/g"), FileStatus::Done, 9, Some(9));
        game.extraction = Extraction::Failed {
            reason: ExtractFailure::NeedsPassword,
            message: "m".to_string(),
        };

        let saved = saved_game_json(&game);

        assert_eq!(
            saved["extraction"],
            serde_json::json!({"state": "failed", "reason": "needs_password", "message": "m"})
        );
    }

    #[test]
    fn extracting_is_saved_as_interrupted() {
        let mut game = game_with_file(Path::new("/g"), FileStatus::Done, 9, Some(9));
        game.extraction = Extraction::Extracting { percent: 40 };

        let saved = saved_game_json(&game);

        assert_eq!(
            saved["extraction"],
            serde_json::json!({"state": "interrupted"})
        );
    }

    #[test]
    fn a_stored_extracting_loads_as_interrupted() {
        let game = game_with_file(Path::new("/g"), FileStatus::Done, 9, Some(9));

        let loaded = load_edited(&game, |value| {
            value["extraction"] = serde_json::json!({"state": "extracting", "percent": 40});
        });

        assert_eq!(loaded[0].extraction, Extraction::Interrupted);
    }

    #[test]
    fn an_unknown_extraction_value_loads_as_not_started() {
        let game = game_with_file(Path::new("/g"), FileStatus::Done, 9, Some(9));
        let bad_values = [
            serde_json::json!({"state": "from_the_future"}),
            serde_json::json!({"state": "failed", "reason": "new_reason", "message": "m"}),
            serde_json::json!({"state": "failed"}),
            serde_json::json!("done"),
            serde_json::json!(7),
            serde_json::Value::Null,
        ];
        for bad in bad_values {
            let loaded = load_edited(&game, |value| value["extraction"] = bad.clone());

            assert_eq!(loaded.len(), 1, "{bad}");
            assert_eq!(loaded[0].extraction, Extraction::NotStarted, "{bad}");
            assert_eq!(loaded[0].files.len(), 1, "{bad}");
        }
    }

    #[test]
    fn delete_archives_round_trips_and_is_omitted_when_false() {
        let dir = TempDir::new().unwrap();
        let mut game = game_with_file(dir.path(), FileStatus::Paused, 0, None);
        assert!(saved_game_json(&game).get("delete_archives").is_none());

        game.delete_archives = true;
        assert_eq!(saved_game_json(&game)["delete_archives"], true);
        write_state(dir.path(), std::slice::from_ref(&game));

        let loaded = load_state(dir.path()).unwrap();

        assert!(loaded[0].delete_archives);
    }

    #[test]
    fn delete_mode_round_trips_and_is_omitted_for_after_all() {
        let dir = TempDir::new().unwrap();
        let mut game = game_with_file(dir.path(), FileStatus::Paused, 0, None);
        assert!(saved_game_json(&game).get("delete_mode").is_none());

        game.delete_mode = DeleteMode::AfterEachSet;
        assert_eq!(saved_game_json(&game)["delete_mode"], "after_each_set");
        write_state(dir.path(), std::slice::from_ref(&game));

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(loaded[0].delete_mode, DeleteMode::AfterEachSet);
    }

    #[test]
    fn unknown_delete_mode_loads_as_after_all() {
        let mut game = game_with_file(Path::new("/g"), FileStatus::Done, 9, Some(9));
        game.delete_mode = DeleteMode::AfterEachSet;
        for bad in [
            serde_json::json!("after_the_flood"),
            serde_json::json!(7),
            serde_json::json!({"mode": "x"}),
            serde_json::Value::Null,
        ] {
            let loaded = load_edited(&game, |value| {
                value["delete_mode"] = bad.clone();
            });

            assert_eq!(loaded[0].delete_mode, DeleteMode::AfterAll, "{bad}");
            assert_eq!(loaded[0].files.len(), 1);
        }
    }

    #[test]
    fn archives_removed_games_keep_their_done_files_after_recovery() {
        // The archives are gone on purpose: neither the missing bytes nor a
        // stray `.part` may change the files of a cleaned-up game.
        let dir = TempDir::new().unwrap();
        let mut done = game_with_file(dir.path(), FileStatus::Done, 9, Some(9));
        done.files[0].last_error = Some("kept".to_string());
        done.extraction = Extraction::Done {
            archives_removed: true,
        };
        std::fs::write(dir.path().join("a.rar.part"), [0u8; 3]).unwrap();
        write_state(dir.path(), std::slice::from_ref(&done));

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(loaded, vec![done]);
    }

    #[test]
    fn a_normal_game_still_gets_disk_recovery() {
        // A game whose extraction is Done but whose archives were kept (and any
        // other game) is still repaired from the disk: a finished download that
        // was never recorded becomes Done, a `.part` sets `bytes_done`.
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("a.rar"), [0u8; 100]).unwrap();
        for extraction in [
            Extraction::NotStarted,
            Extraction::Done {
                archives_removed: false,
            },
        ] {
            let mut game = game_with_file(dir.path(), FileStatus::Downloading, 60, Some(100));
            game.extraction = extraction.clone();
            write_state(dir.path(), std::slice::from_ref(&game));

            let loaded = load_state(dir.path()).unwrap();

            assert_eq!(
                only_file(&loaded).status,
                FileStatus::Done,
                "{extraction:?}"
            );
            assert_eq!(only_file(&loaded).bytes_done, 100, "{extraction:?}");
        }
    }

    #[test]
    fn an_archives_removed_game_skips_recovery_but_a_normal_one_does_not() {
        // Same on-disk situation, only the extraction state differs.
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("a.rar"), [0u8; 100]).unwrap();
        let mut removed = game_with_file(dir.path(), FileStatus::Paused, 5, Some(100));
        removed.extraction = Extraction::Done {
            archives_removed: true,
        };
        let normal = game_with_file(dir.path(), FileStatus::Paused, 5, Some(100));
        write_state(dir.path(), &[removed, normal]);

        let loaded = load_state(dir.path()).unwrap();

        assert_eq!(only_file(&loaded[..1]).status, FileStatus::Paused);
        assert_eq!(only_file(&loaded[1..]).status, FileStatus::Done);
    }

    /// Gathers every string that starts with `http`, and every object key.
    fn collect_urls_and_keys(
        value: &serde_json::Value,
        urls: &mut Vec<String>,
        keys: &mut Vec<String>,
    ) {
        match value {
            serde_json::Value::String(text) if text.starts_with("http") => {
                urls.push(text.clone());
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    collect_urls_and_keys(item, urls, keys);
                }
            }
            serde_json::Value::Object(map) => {
                for (key, item) in map {
                    keys.push(key.clone());
                    collect_urls_and_keys(item, urls, keys);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn link_replaced_round_trips() {
        let dir = TempDir::new().unwrap();
        let mut games = vec![game_with_file(dir.path(), FileStatus::Paused, 4, Some(10))];
        games[0].files[0].link_replaced = true;
        write_state(dir.path(), &games);

        let loaded = load_state(dir.path()).unwrap();

        assert!(only_file(&loaded).link_replaced);
        assert_eq!(loaded, games);
    }

    #[test]
    fn link_replaced_is_omitted_when_false() {
        let dir = TempDir::new().unwrap();
        let games = vec![game_with_file(dir.path(), FileStatus::Paused, 4, Some(10))];

        let text = String::from_utf8(encode_state(&games).unwrap()).unwrap();

        assert!(!text.contains("link_replaced"), "{text}");
    }

    #[test]
    fn a_file_saved_before_the_flag_loads_with_it_false() {
        let dir = TempDir::new().unwrap();
        let json = format!(
            r#"{{ "schema_version": 1, "games": [{{
                "id": "{}", "name": "G", "folder": "{}", "created_at": 1,
                "files": [{{ "id": "{}", "link": "https://fuckingfast.co/abc#a.rar",
                    "status": "paused", "bytes_done": 4, "bytes_total": 10,
                    "attempts": 0, "last_error": null }}] }}] }}"#,
            uuid::Uuid::new_v4(),
            dir.path().display(),
            uuid::Uuid::new_v4(),
        );
        std::fs::write(dir.path().join(STATE_FILE), json).unwrap();

        let loaded = load_state(dir.path()).unwrap();

        assert!(!only_file(&loaded).link_replaced);
    }
}
