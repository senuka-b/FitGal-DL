//! Moving a game's whole folder to a new parent folder, on this or another drive.
//!
//! This module is plain file-system code and knows nothing about the queue.
//! The queue manager calls it from `spawn_blocking`.
//!
//! - [`target_for`], [`check_target`], [`same_device`] and [`tree_size`] help plan a move.
//! - [`move_tree`] does it: a cheap `rename` when possible, otherwise a verified copy.
//! - [`remove_old`] deletes the old copy after the new location is saved, and
//!   [`remove_partial`] cleans up after a failed or cancelled copy.
//! - [`note`] holds `move.json`, the crash-safety note.
//!
//! Logs name only the game's folder, never the full path.

mod copy;
pub mod note;

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use thiserror::Error;
use tokio_util::sync::CancellationToken;

pub use copy::{remove_old, remove_partial, tree_size};
pub use note::{MOVE_NOTE, MoveNote, NotePhase, take_note, write_note};

/// How far a move has got, in bytes of regular files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Bytes copied so far.
    pub bytes_done: u64,
    /// Bytes to copy in total.
    pub bytes_total: u64,
}

/// Why a move did not happen. The old folder is untouched in every case.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MoveFailure {
    /// The user cancelled.
    #[error("the move was cancelled")]
    Cancelled,
    /// A file operation failed.
    #[error("a file operation failed ({kind}) at {}", path.display())]
    Io {
        /// The file or folder involved.
        path: PathBuf,
        /// What went wrong.
        kind: io::ErrorKind,
    },
    /// A copied file does not have the size of the original.
    #[error("the copy of {} does not match the original", path.display())]
    VerifyFailed {
        /// The original file whose copy is wrong.
        path: PathBuf,
    },
    /// The folder holds something that is neither a file, a folder nor a link.
    #[error("{} is not a regular file, folder or link and cannot be moved", path.display())]
    Unsupported {
        /// The odd entry.
        path: PathBuf,
    },
    /// The target drive is full.
    #[error("there is not enough free space at the new location")]
    NotEnoughSpace,
}

/// How [`move_tree`] got the folder to its new place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveMethod {
    /// One cheap `rename`. The old folder is already gone.
    Renamed,
    /// Copied and verified. The old folder still exists; call [`remove_old`] later.
    Copied,
}

/// The result of [`check_target`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetCheck {
    /// The target can be used.
    Ok {
        /// The target folder already exists and is empty.
        exists_empty: bool,
    },
    /// The target is the folder that is being moved.
    SameFolder,
    /// The target lies inside the folder that is being moved.
    InsideItself,
    /// Something is already at the target.
    NotEmpty,
}

/// The folder a game lands in: `parent` plus the last part of `current`.
/// `None` when `current` has no last part (for example `/`).
pub fn target_for(current: &Path, parent: &Path) -> Option<PathBuf> {
    Some(parent.join(current.file_name()?))
}

/// Decides whether `from` may move to `to`. `to` need not exist: it is compared
/// through its nearest existing ancestor.
pub fn check_target(from: &Path, to: &Path) -> io::Result<TargetCheck> {
    require_absolute(from)?;
    require_absolute(to)?;
    let from_real: PathBuf = fs::canonicalize(from)?;
    let to_real: PathBuf = resolve_lenient(to)?;

    if to_real == from_real {
        return Ok(TargetCheck::SameFolder);
    }
    if to_real.starts_with(&from_real) {
        return Ok(TargetCheck::InsideItself);
    }
    match fs::symlink_metadata(to) {
        Ok(meta) if meta.is_dir() => {
            let empty: bool = fs::read_dir(to)?.next().is_none();
            if empty {
                Ok(TargetCheck::Ok { exists_empty: true })
            } else {
                Ok(TargetCheck::NotEmpty)
            }
        }
        Ok(_) => Ok(TargetCheck::NotEmpty),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(TargetCheck::Ok {
            exists_empty: false,
        }),
        Err(e) => Err(e),
    }
}

/// True when `from` and the place `to` would be created share a drive, so a
/// move is a `rename`. Compares `from` with `to`'s nearest existing ancestor.
pub fn same_device(from: &Path, to: &Path) -> io::Result<bool> {
    let anchor: &Path = nearest_existing(to)?;
    same_device_impl(from, anchor)
}

#[cfg(unix)]
fn same_device_impl(from: &Path, anchor: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    Ok(fs::metadata(from)?.dev() == fs::metadata(anchor)?.dev())
}

#[cfg(not(unix))]
fn same_device_impl(from: &Path, anchor: &Path) -> io::Result<bool> {
    let prefix = |p: &Path| -> io::Result<Option<std::ffi::OsString>> {
        Ok(fs::canonicalize(p)?
            .components()
            .next()
            .and_then(|c| match c {
                Component::Prefix(prefix) => Some(prefix.as_os_str().to_owned()),
                _ => None,
            }))
    };
    Ok(prefix(from)? == prefix(anchor)?)
}

/// Moves `from` to `to` and reports progress. Creates `to`'s parent.
///
/// Tries `rename` first; when that fails because the folders are on different
/// drives (or `from` is a mount point) it copies and verifies instead. A failed
/// or cancelled copy removes what it made under `to` and leaves `from` alone.
/// After [`MoveMethod::Copied`] the old folder still exists.
pub fn move_tree(
    from: &Path,
    to: &Path,
    cancel: &CancellationToken,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<MoveMethod, MoveFailure> {
    require_absolute(from).map_err(|e| copy::io_failure(from, e))?;
    require_absolute(to).map_err(|e| copy::io_failure(to, e))?;
    let from_real: PathBuf = fs::canonicalize(from).map_err(|e| copy::io_failure(from, e))?;
    let parent: &Path = to
        .parent()
        .ok_or_else(|| copy::io_failure(to, io::ErrorKind::InvalidInput.into()))?;

    let to_existed: bool = fs::symlink_metadata(to).is_ok();
    fs::create_dir_all(parent).map_err(|e| copy::io_failure(parent, e))?;

    // Windows cannot rename onto an existing folder, so it goes straight to copying.
    if cfg!(unix) || !to_existed {
        match fs::rename(&from_real, to) {
            Ok(()) => {
                tracing::info!(folder = %folder_name(to), "moved folder by rename");
                return Ok(MoveMethod::Renamed);
            }
            Err(e) if copy::needs_copy(e.kind()) => {
                tracing::info!(folder = %folder_name(to), kind = %e.kind(), "rename not possible, copying");
            }
            Err(e) => return Err(copy::io_failure(to, e)),
        }
    }

    copy::copy_with_cleanup(&from_real, to, !to_existed, cancel, on_progress)?;
    tracing::info!(folder = %folder_name(to), "moved folder by copy");
    Ok(MoveMethod::Copied)
}

/// Fails unless `path` is absolute and not the file-system root.
pub(crate) fn require_absolute(path: &Path) -> io::Result<()> {
    if !path.is_absolute() || path.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path must be absolute and not a root",
        ));
    }
    Ok(())
}

/// The last part of `path`, for log lines.
pub(crate) fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The longest existing prefix of `path` (possibly `path` itself).
fn nearest_existing(path: &Path) -> io::Result<&Path> {
    path.ancestors()
        .find(|p| fs::symlink_metadata(p).is_ok())
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
}

/// Canonical form of `path` even when its tail does not exist yet: the nearest
/// existing ancestor canonicalised, plus the remaining parts.
fn resolve_lenient(path: &Path) -> io::Result<PathBuf> {
    let anchor: &Path = nearest_existing(path)?;
    let mut resolved: PathBuf = fs::canonicalize(anchor)?;
    if let Ok(rest) = path.strip_prefix(anchor) {
        for part in rest.components() {
            if let Component::Normal(name) = part {
                resolved.push(name);
            }
        }
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn target_takes_the_current_folder_name() {
        assert_eq!(
            target_for(&p("/a/Game X"), &p("/mnt/d")),
            Some(p("/mnt/d/Game X"))
        );
        assert_eq!(target_for(&p("/"), &p("/mnt/d")), None);
    }

    #[test]
    fn check_target_refuses_same_inside_and_non_empty() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("Game");
        fs::create_dir(&from).unwrap();
        let other = dir.path().join("other");
        fs::create_dir(&other).unwrap();

        let same = target_for(&from, dir.path()).unwrap();
        assert_eq!(check_target(&from, &same).unwrap(), TargetCheck::SameFolder);

        let inside = target_for(&from, &from).unwrap();
        assert_eq!(
            check_target(&from, &inside).unwrap(),
            TargetCheck::InsideItself
        );

        let missing = target_for(&from, &other).unwrap();
        assert_eq!(
            check_target(&from, &missing).unwrap(),
            TargetCheck::Ok {
                exists_empty: false
            }
        );

        fs::create_dir(&missing).unwrap();
        assert_eq!(
            check_target(&from, &missing).unwrap(),
            TargetCheck::Ok { exists_empty: true }
        );

        fs::write(missing.join("f"), b"x").unwrap();
        assert_eq!(
            check_target(&from, &missing).unwrap(),
            TargetCheck::NotEmpty
        );
    }

    #[test]
    fn check_target_rejects_relative_paths() {
        let dir = tempfile::tempdir().unwrap();
        assert!(check_target(dir.path(), Path::new("rel/x")).is_err());
    }

    #[test]
    fn same_device_sees_a_missing_target_through_its_ancestor() {
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("not/yet/there");
        assert!(same_device(dir.path(), &to).unwrap());
    }

    fn make_tree(root: &Path) {
        fs::create_dir_all(root.join("extracted/x")).unwrap();
        fs::write(root.join("a.rar"), vec![1u8; 1000]).unwrap();
        fs::write(root.join("a.rar.part"), vec![2u8; 500]).unwrap();
        fs::write(root.join("extracted/x/y.bin"), vec![3u8; 2048]).unwrap();
        fs::write(root.join("notes.txt"), b"mine").unwrap();
    }

    #[test]
    fn rename_moves_everything_on_one_drive() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("Game");
        make_tree(&from);
        let to = dir.path().join("new/parent/Game");
        let mut calls = 0;

        let method = move_tree(&from, &to, &CancellationToken::new(), &mut |_| calls += 1).unwrap();

        assert_eq!(method, MoveMethod::Renamed);
        assert!(!from.exists());
        assert_eq!(fs::read(to.join("a.rar")).unwrap(), vec![1u8; 1000]);
        assert_eq!(fs::read(to.join("a.rar.part")).unwrap(), vec![2u8; 500]);
        assert_eq!(
            fs::read(to.join("extracted/x/y.bin")).unwrap(),
            vec![3u8; 2048]
        );
        assert_eq!(fs::read(to.join("notes.txt")).unwrap(), b"mine");
    }

    #[cfg(unix)]
    #[test]
    fn moves_through_a_symlinked_source() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        make_tree(&real);
        let link = dir.path().join("Game");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let to = dir.path().join("dest/Game");

        move_tree(&link, &to, &CancellationToken::new(), &mut |_| {}).unwrap();

        assert!(!fs::symlink_metadata(&to).unwrap().file_type().is_symlink());
        assert_eq!(fs::read(to.join("a.rar")).unwrap(), vec![1u8; 1000]);
        assert!(!real.exists());
    }

    #[test]
    fn move_tree_refuses_relative_paths() {
        let r = move_tree(
            Path::new("rel"),
            Path::new("/tmp/x"),
            &CancellationToken::new(),
            &mut |_| {},
        );
        assert!(matches!(r, Err(MoveFailure::Io { .. })));
    }
}
