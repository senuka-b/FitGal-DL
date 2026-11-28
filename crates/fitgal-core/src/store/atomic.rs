//! Writing a file so that a crash never leaves it half-written.
//!
//! The new content goes to `<name>.tmp` next to the target, is flushed to the
//! disk, and then `rename` swaps it in. Rename is atomic: a reader (or the
//! next start after a crash) sees either the old file or the new one.

use std::ffi::OsString;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Replaces `path` with `bytes`, atomically. Blocking: call it from
/// `spawn_blocking` when running inside async code.
///
/// A leftover `<name>.tmp` from an earlier crash is overwritten.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp_path: PathBuf = tmp_path_for(path);
    let result: std::io::Result<()> = write_tmp_and_swap(path, &tmp_path, bytes);
    if result.is_err() {
        // Best effort: a leftover tmp file is harmless, so a failure here is ignored.
        let _ = std::fs::remove_file(&tmp_path);
    }
    result
}

/// Writes `bytes` to the tmp file, flushes it, renames it over `path`, then
/// flushes the folder.
fn write_tmp_and_swap(path: &Path, tmp_path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp: File = File::create(tmp_path)?;
    tmp.write_all(bytes)?;
    tmp.sync_all()?;
    drop(tmp);

    std::fs::rename(tmp_path, path)?;
    sync_folder(path)
}

/// `<name>.tmp` in the same folder (the same folder, so `rename` cannot cross file systems).
fn tmp_path_for(path: &Path) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_owned();
    name.push(".tmp");
    PathBuf::from(name)
}

/// Flushes the folder entry, so the rename itself survives a power cut.
#[cfg(unix)]
fn sync_folder(path: &Path) -> std::io::Result<()> {
    let folder: &Path = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    File::open(folder)?.sync_all()
}

/// Windows cannot open a folder like a file; `rename` already replaces the target there.
#[cfg(not(unix))]
fn sync_folder(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn write_atomic_replaces_old_content() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("state.json");
        std::fs::write(&path, b"old content that is longer").unwrap();

        write_atomic(&path, b"new").unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert!(
            !tmp_path_for(&path).exists(),
            "the tmp file was renamed away"
        );
    }

    #[test]
    fn write_atomic_ignores_a_stale_tmp_file() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("state.json");
        std::fs::write(&path, b"old").unwrap();
        std::fs::write(tmp_path_for(&path), b"half-written garbage from a crash").unwrap();

        write_atomic(&path, b"new").unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), b"new");
    }

    #[test]
    fn write_atomic_creates_a_missing_target() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("settings.json");

        write_atomic(&path, b"{}").unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), b"{}");
    }
}
