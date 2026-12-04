//! `move.json`: a short-lived note that lets the next start clean up after a crash.
//!
//! It is written before a move starts and deleted once it has been handled.
//! It is not part of `state.json`.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::queue::GameId;
use crate::store::write_atomic;

/// File name of the note inside the app data folder.
pub const MOVE_NOTE: &str = "move.json";

/// How far the move had got when the note was last written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotePhase {
    /// Copying; the game still lives at `from`.
    Copying,
    /// The new folder was saved; the old one may still need deleting.
    Saved,
}

/// What a crash-recovering start needs to know about an unfinished move.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveNote {
    /// The game being moved.
    pub game: GameId,
    /// The old folder.
    pub from: PathBuf,
    /// The new folder.
    pub to: PathBuf,
    /// The move created `to` (it did not exist before).
    pub to_created: bool,
    /// How far the move got.
    pub phase: NotePhase,
    /// When the note was written, in Unix seconds.
    pub created_at: u64,
}

/// Writes the note into `dir` atomically.
pub fn write_note(dir: &Path, note: &MoveNote) -> io::Result<()> {
    let bytes: Vec<u8> = serde_json::to_vec(note).map_err(io::Error::other)?;
    write_atomic(&dir.join(MOVE_NOTE), &bytes)
}

/// Reads the note in `dir` and always deletes it. `None` when there is none or
/// it cannot be read (that case is logged).
pub fn take_note(dir: &Path) -> Option<MoveNote> {
    let path: PathBuf = dir.join(MOVE_NOTE);
    let bytes: Vec<u8> = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            tracing::warn!(kind = %e.kind(), "could not read the move note");
            let _ = std::fs::remove_file(&path);
            return None;
        }
    };
    if let Err(e) = std::fs::remove_file(&path) {
        tracing::warn!(kind = %e.kind(), "could not delete the move note");
    }
    match serde_json::from_slice(&bytes) {
        Ok(note) => Some(note),
        Err(e) => {
            tracing::warn!(error = %e, "the move note is unreadable and was dropped");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> MoveNote {
        MoveNote {
            game: GameId::new(),
            from: PathBuf::from("/a/Game"),
            to: PathBuf::from("/b/Game"),
            to_created: true,
            phase: NotePhase::Copying,
            created_at: 1_700_000_000,
        }
    }

    #[test]
    fn note_round_trips_and_is_deleted_when_taken() {
        let dir = tempfile::tempdir().unwrap();
        let note = sample();
        write_note(dir.path(), &note).unwrap();
        let text = std::fs::read_to_string(dir.path().join(MOVE_NOTE)).unwrap();
        assert!(text.contains("\"phase\":\"copying\""));

        assert_eq!(take_note(dir.path()), Some(note));
        assert!(!dir.path().join(MOVE_NOTE).exists());
        assert_eq!(take_note(dir.path()), None);
    }

    #[test]
    fn garbage_note_is_ignored_and_deleted() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(MOVE_NOTE), b"{not json").unwrap();
        assert_eq!(take_note(dir.path()), None);
        assert!(!dir.path().join(MOVE_NOTE).exists());
    }
}
