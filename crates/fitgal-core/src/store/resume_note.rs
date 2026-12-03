//! The resume note (`update-resume.json`): which files to start again after an update.
//!
//! Installing an update restarts the app. Files that were running or queued in
//! an unscheduled game are paused by the normal shutdown, so the updater writes
//! their ids here first. The next start reads the note once, deletes it, and
//! starts those files again (FR-71). A note older than [`MAX_AGE_SECS`] is
//! ignored, so a stale note never starts downloads long after the user quit.

use std::io::ErrorKind;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::write_atomic;
use crate::error::StoreError;
use crate::queue::FileId;

/// The note's file name inside the app-data folder.
pub const RESUME_FILE: &str = "update-resume.json";

/// How old a note may be, in seconds, and still be used.
pub const MAX_AGE_SECS: u64 = 3600;

/// What the note file holds.
#[derive(Serialize, Deserialize)]
struct ResumeNote {
    /// When the note was written, in seconds since the Unix epoch.
    written_at: u64,
    /// The files to start again.
    files: Vec<FileId>,
}

/// Writes the note into `dir`. With no files there is nothing to resume, so
/// nothing is written.
pub fn save_resume_note(dir: &Path, files: &[FileId], now_secs: u64) -> Result<(), StoreError> {
    if files.is_empty() {
        return Ok(());
    }
    let note = ResumeNote {
        written_at: now_secs,
        files: files.to_vec(),
    };
    let bytes: Vec<u8> = serde_json::to_vec(&note)?;
    write_atomic(&dir.join(RESUME_FILE), &bytes)?;
    Ok(())
}

/// Reads the note in `dir` and deletes it, so it is used at most once.
///
/// A missing, unreadable, corrupt or stale note gives an empty list.
pub fn take_resume_note(dir: &Path, now_secs: u64) -> Vec<FileId> {
    let path = dir.join(RESUME_FILE);
    let bytes: Vec<u8> = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            tracing::warn!(%error, "could not read the update resume note");
            remove_note(&path);
            return Vec::new();
        }
    };
    remove_note(&path);

    let note: ResumeNote = match serde_json::from_slice(&bytes) {
        Ok(note) => note,
        Err(error) => {
            tracing::warn!(%error, "ignoring a corrupt update resume note");
            return Vec::new();
        }
    };
    if now_secs.saturating_sub(note.written_at) > MAX_AGE_SECS {
        tracing::info!("ignoring a stale update resume note");
        return Vec::new();
    }
    note.files
}

/// Deletes the note. A failure is logged and otherwise ignored.
fn remove_note(path: &Path) {
    if let Err(error) = std::fs::remove_file(path)
        && error.kind() != ErrorKind::NotFound
    {
        tracing::warn!(%error, "could not delete the update resume note");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    const NOW: u64 = 1_000_000;

    #[test]
    fn save_then_take_returns_files_and_deletes_note() {
        let dir = TempDir::new().unwrap();
        let files = [FileId::new(), FileId::new()];

        save_resume_note(dir.path(), &files, NOW).unwrap();
        let taken = take_resume_note(dir.path(), NOW + 60);

        assert_eq!(taken, files);
        assert!(!dir.path().join(RESUME_FILE).exists());
    }

    #[test]
    fn take_ignores_stale_note_and_deletes_it() {
        let dir = TempDir::new().unwrap();
        save_resume_note(dir.path(), &[FileId::new()], NOW - MAX_AGE_SECS - 1).unwrap();

        assert!(take_resume_note(dir.path(), NOW).is_empty());
        assert!(!dir.path().join(RESUME_FILE).exists());
    }

    #[test]
    fn take_ignores_corrupt_note_and_deletes_it() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join(RESUME_FILE), b"{ not json").unwrap();

        assert!(take_resume_note(dir.path(), NOW).is_empty());
        assert!(!dir.path().join(RESUME_FILE).exists());
    }

    #[test]
    fn take_without_note_returns_empty() {
        let dir = TempDir::new().unwrap();

        assert!(take_resume_note(dir.path(), NOW).is_empty());
    }

    #[test]
    fn save_with_no_files_writes_nothing() {
        let dir = TempDir::new().unwrap();

        save_resume_note(dir.path(), &[], NOW).unwrap();

        assert!(!dir.path().join(RESUME_FILE).exists());
    }
}
