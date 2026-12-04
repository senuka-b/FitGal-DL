//! The slow path of a move: walk, copy, verify, and the delete helpers.
//!
//! The walk never follows symlinks: a link is recreated as a link and its
//! target is left alone. Files are copied in 1 MiB chunks so a cancel is seen
//! quickly.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use tokio_util::sync::CancellationToken;

use super::{MoveFailure, Progress, folder_name, require_absolute};

/// Size of one copy chunk.
const CHUNK: usize = 1024 * 1024;

/// Maps an I/O error to a [`MoveFailure`]: a full disk gets its own variant.
pub(crate) fn io_failure(path: &Path, e: io::Error) -> MoveFailure {
    if e.kind() == io::ErrorKind::StorageFull {
        MoveFailure::NotEnoughSpace
    } else {
        MoveFailure::Io {
            path: path.to_path_buf(),
            kind: e.kind(),
        }
    }
}

/// A log-safe description of a failure: never a path.
fn failure_label(e: &MoveFailure) -> String {
    match e {
        MoveFailure::Cancelled => "cancelled".to_owned(),
        MoveFailure::Io { kind, .. } => format!("io error: {kind}"),
        MoveFailure::VerifyFailed { .. } => "verify failed".to_owned(),
        MoveFailure::Unsupported { .. } => "unsupported entry".to_owned(),
        MoveFailure::NotEnoughSpace => "not enough space".to_owned(),
    }
}

/// True when a failed `rename` should be retried as a copy: the folders are on
/// different drives, or the source is a mount point.
pub(crate) fn needs_copy(kind: io::ErrorKind) -> bool {
    matches!(
        kind,
        io::ErrorKind::CrossesDevices | io::ErrorKind::ResourceBusy
    )
}

/// Total size of the regular files under `root`. Symlinks are not followed.
pub fn tree_size(root: &Path) -> io::Result<u64> {
    let mut total: u64 = 0;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            total += tree_size(&entry.path())?;
        } else if kind.is_file() {
            total += entry.metadata()?.len();
        }
    }
    Ok(total)
}

/// Copies `from` to `to` and verifies it; on any failure removes what it made
/// under `to` (all of `to` when `created`, otherwise only its contents).
pub(crate) fn copy_with_cleanup(
    from: &Path,
    to: &Path,
    created: bool,
    cancel: &CancellationToken,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<(), MoveFailure> {
    let result: Result<(), MoveFailure> = copy_tree(from, to, cancel, on_progress);
    if let Err(e) = &result {
        tracing::warn!(folder = %folder_name(to), reason = %failure_label(e), "copy failed, removing the partial copy");
        if let Err(clean) = remove_partial(to, created) {
            tracing::warn!(folder = %folder_name(to), kind = %clean.kind(), "could not remove the partial copy");
        }
    }
    result
}

/// Running state of one copy.
struct Copier<'a> {
    cancel: &'a CancellationToken,
    on_progress: &'a mut dyn FnMut(Progress),
    bytes_done: u64,
    bytes_total: u64,
    dirs: Vec<PathBuf>,
    buf: Vec<u8>,
}

/// Copies the whole tree, verifies file sizes, then flushes everything to disk.
/// Leaves `from` untouched and cleans nothing up on failure (see [`copy_with_cleanup`]).
pub(crate) fn copy_tree(
    from: &Path,
    to: &Path,
    cancel: &CancellationToken,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<(), MoveFailure> {
    let bytes_total: u64 = tree_size(from).map_err(|e| io_failure(from, e))?;
    let mut copier = Copier {
        cancel,
        on_progress,
        bytes_done: 0,
        bytes_total,
        dirs: Vec::new(),
        buf: vec![0u8; CHUNK],
    };
    copier.copy_dir(from, to, true)?;
    verify_sizes(from, to)?;
    for dir in copier.dirs.iter().rev() {
        sync_dir(dir).map_err(|e| io_failure(dir, e))?;
    }
    if let Some(parent) = to.parent() {
        sync_dir(parent).map_err(|e| io_failure(parent, e))?;
    }
    copier.report();
    Ok(())
}

impl Copier<'_> {
    fn report(&mut self) {
        (self.on_progress)(Progress {
            bytes_done: self.bytes_done,
            bytes_total: self.bytes_total,
        });
    }

    fn check_cancel(&self) -> Result<(), MoveFailure> {
        if self.cancel.is_cancelled() {
            Err(MoveFailure::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Copies the contents of `src` into `dst`, creating `dst`.
    fn copy_dir(&mut self, src: &Path, dst: &Path, top: bool) -> Result<(), MoveFailure> {
        self.check_cancel()?;
        let made = if top {
            fs::create_dir_all(dst)
        } else {
            fs::create_dir(dst)
        };
        made.map_err(|e| io_failure(dst, e))?;
        self.dirs.push(dst.to_path_buf());

        for entry in fs::read_dir(src).map_err(|e| io_failure(src, e))? {
            let entry = entry.map_err(|e| io_failure(src, e))?;
            let path: PathBuf = entry.path();
            let target: PathBuf = dst.join(entry.file_name());
            let kind = entry.file_type().map_err(|e| io_failure(&path, e))?;
            if kind.is_dir() {
                self.copy_dir(&path, &target, false)?;
            } else if kind.is_file() {
                self.copy_file(&path, &target)?;
            } else if kind.is_symlink() {
                copy_symlink(&path, &target)?;
            } else {
                return Err(MoveFailure::Unsupported { path });
            }
        }
        Ok(())
    }

    /// Copies one regular file in chunks, keeping its permissions and mtime.
    fn copy_file(&mut self, src: &Path, dst: &Path) -> Result<(), MoveFailure> {
        let mut input: File = File::open(src).map_err(|e| io_failure(src, e))?;
        let meta: fs::Metadata = input.metadata().map_err(|e| io_failure(src, e))?;
        let mut output: File = File::create_new(dst).map_err(|e| io_failure(dst, e))?;
        loop {
            self.check_cancel()?;
            let n: usize = input.read(&mut self.buf).map_err(|e| io_failure(src, e))?;
            if n == 0 {
                break;
            }
            output
                .write_all(&self.buf[..n])
                .map_err(|e| io_failure(dst, e))?;
            self.bytes_done += n as u64;
            self.report();
        }
        output
            .set_permissions(meta.permissions())
            .map_err(|e| io_failure(dst, e))?;
        if let Ok(modified) = meta.modified() {
            output
                .set_modified(modified)
                .map_err(|e| io_failure(dst, e))?;
        }
        output.sync_all().map_err(|e| io_failure(dst, e))
    }
}

/// Recreates the symlink `src` at `dst` with the same target.
#[cfg(unix)]
fn copy_symlink(src: &Path, dst: &Path) -> Result<(), MoveFailure> {
    let target: PathBuf = fs::read_link(src).map_err(|e| io_failure(src, e))?;
    std::os::unix::fs::symlink(target, dst).map_err(|e| io_failure(dst, e))
}

/// Symlinks are not supported off Unix.
#[cfg(not(unix))]
fn copy_symlink(src: &Path, _dst: &Path) -> Result<(), MoveFailure> {
    Err(MoveFailure::Unsupported {
        path: src.to_path_buf(),
    })
}

/// Checks that every regular file under `from` exists under `to` with the same size.
pub(crate) fn verify_sizes(from: &Path, to: &Path) -> Result<(), MoveFailure> {
    for entry in fs::read_dir(from).map_err(|e| io_failure(from, e))? {
        let entry = entry.map_err(|e| io_failure(from, e))?;
        let path: PathBuf = entry.path();
        let target: PathBuf = to.join(entry.file_name());
        let kind = entry.file_type().map_err(|e| io_failure(&path, e))?;
        if kind.is_dir() {
            verify_sizes(&path, &target)?;
        } else if kind.is_file() {
            let want: u64 = entry.metadata().map_err(|e| io_failure(&path, e))?.len();
            match fs::symlink_metadata(&target) {
                Ok(m) if m.is_file() && m.len() == want => {}
                _ => return Err(MoveFailure::VerifyFailed { path }),
            }
        }
    }
    Ok(())
}

/// Flushes a directory's entries to disk. Windows cannot open a directory like a file.
fn sync_dir(dir: &Path) -> io::Result<()> {
    if cfg!(windows) {
        return Ok(());
    }
    File::open(dir)?.sync_all()
}

/// Deletes the old folder after a copy. When `from` is a mount point (its device
/// differs from its parent's) only the contents go and the empty directory stays.
pub fn remove_old(from: &Path) -> io::Result<()> {
    require_absolute(from)?;
    // `from` may be a symlink to the real data; delete the data, not the link.
    let real: PathBuf = fs::canonicalize(from)?;
    require_absolute(&real)?;
    if is_mount_point(&real)? {
        remove_contents(&real)
    } else {
        fs::remove_dir_all(&real)
    }
}

/// Removes what a failed copy left at `to`: all of it when the move `created`
/// it, otherwise only its contents (the folder was there before).
pub fn remove_partial(to: &Path, created: bool) -> io::Result<()> {
    require_absolute(to)?;
    let result: io::Result<()> = if created {
        fs::remove_dir_all(to)
    } else {
        remove_contents(to)
    };
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Deletes everything inside `dir`, keeping `dir`.
fn remove_contents(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn is_mount_point(dir: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let Some(parent) = dir.parent() else {
        return Ok(false);
    };
    Ok(fs::symlink_metadata(dir)?.dev() != fs::symlink_metadata(parent)?.dev())
}

#[cfg(not(unix))]
fn is_mount_point(_dir: &Path) -> io::Result<bool> {
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_tree(root: &Path) {
        fs::create_dir_all(root.join("extracted/x")).unwrap();
        fs::write(root.join("a.rar"), vec![1u8; 1000]).unwrap();
        fs::write(root.join("a.rar.part"), vec![2u8; 500]).unwrap();
        fs::write(root.join("extracted/x/y.bin"), vec![3u8; 2048]).unwrap();
        fs::write(root.join("notes.txt"), b"mine").unwrap();
    }

    #[test]
    fn copy_moves_everything_and_verifies() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("Game");
        make_tree(&from);
        let to = dir.path().join("out/Game");
        let mut last = None;

        copy_tree(&from, &to, &CancellationToken::new(), &mut |p| {
            last = Some(p)
        })
        .unwrap();

        assert_eq!(fs::read(to.join("a.rar")).unwrap(), vec![1u8; 1000]);
        assert_eq!(fs::read(to.join("a.rar.part")).unwrap(), vec![2u8; 500]);
        assert_eq!(
            fs::read(to.join("extracted/x/y.bin")).unwrap(),
            vec![3u8; 2048]
        );
        assert_eq!(fs::read(to.join("notes.txt")).unwrap(), b"mine");
        assert!(from.join("a.rar").exists());
        let total = tree_size(&from).unwrap();
        assert_eq!(total, 1000 + 500 + 2048 + 4);
        assert_eq!(
            last,
            Some(Progress {
                bytes_done: total,
                bytes_total: total
            })
        );
        assert_eq!(
            fs::metadata(from.join("a.rar"))
                .unwrap()
                .modified()
                .unwrap(),
            fs::metadata(to.join("a.rar")).unwrap().modified().unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn copy_keeps_symlinks_as_links() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("big"), b"data").unwrap();
        let from = dir.path().join("Game");
        fs::create_dir(&from).unwrap();
        std::os::unix::fs::symlink(&outside, from.join("link")).unwrap();
        let to = dir.path().join("copy");

        copy_tree(&from, &to, &CancellationToken::new(), &mut |_| {}).unwrap();

        let link = to.join("link");
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_link(&link).unwrap(), outside);
        assert_eq!(tree_size(&from).unwrap(), 0);
        assert_eq!(tree_size(&to).unwrap(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn copy_keeps_the_executable_bit() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("Game");
        fs::create_dir(&from).unwrap();
        fs::write(from.join("run.sh"), b"#!/bin/sh").unwrap();
        fs::set_permissions(from.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        let to = dir.path().join("copy");

        copy_tree(&from, &to, &CancellationToken::new(), &mut |_| {}).unwrap();

        let mode = fs::metadata(to.join("run.sh"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
    }

    #[test]
    fn rename_busy_falls_back_to_copy() {
        assert!(needs_copy(io::ErrorKind::CrossesDevices));
        assert!(needs_copy(io::ErrorKind::ResourceBusy));
        assert!(!needs_copy(io::ErrorKind::PermissionDenied));
    }

    fn big_tree(root: &Path) {
        fs::create_dir_all(root).unwrap();
        fs::write(root.join("big.bin"), vec![7u8; 3 * 1024 * 1024]).unwrap();
    }

    #[test]
    fn cancel_mid_copy_removes_the_partial_copy() {
        for pre_existing in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let from = dir.path().join("Game");
            big_tree(&from);
            let to = dir.path().join("out/Game");
            if pre_existing {
                fs::create_dir_all(&to).unwrap();
            }
            let cancel = CancellationToken::new();
            let trigger = cancel.clone();

            let result = copy_with_cleanup(&from, &to, !pre_existing, &cancel, &mut |p| {
                if p.bytes_done > 0 {
                    trigger.cancel();
                }
            });

            assert_eq!(result, Err(MoveFailure::Cancelled));
            if pre_existing {
                assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
            } else {
                assert!(!to.exists());
            }
            assert_eq!(
                fs::read(from.join("big.bin")).unwrap(),
                vec![7u8; 3 * 1024 * 1024]
            );
        }
    }

    #[test]
    fn size_mismatch_fails_verify() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("Game");
        make_tree(&from);
        let to = dir.path().join("copy");
        copy_tree(&from, &to, &CancellationToken::new(), &mut |_| {}).unwrap();
        verify_sizes(&from, &to).unwrap();

        fs::write(to.join("extracted/x/y.bin"), vec![3u8; 10]).unwrap();

        assert_eq!(
            verify_sizes(&from, &to),
            Err(MoveFailure::VerifyFailed {
                path: from.join("extracted/x/y.bin")
            })
        );
    }

    #[test]
    fn remove_old_deletes_the_tree() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("Game");
        make_tree(&from);
        remove_old(&from).unwrap();
        assert!(!from.exists());
    }

    #[cfg(unix)]
    #[test]
    fn remove_old_deletes_the_real_tree_behind_a_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        make_tree(&real);
        let link = dir.path().join("Game");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        remove_old(&link).unwrap();
        assert!(!real.exists());
    }

    #[test]
    fn remove_partial_handles_both_cases() {
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("Game");
        make_tree(&to);
        remove_partial(&to, false).unwrap();
        assert!(to.exists());
        assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
        remove_partial(&to, true).unwrap();
        assert!(!to.exists());
        remove_partial(&to, true).unwrap();
    }

    #[test]
    fn remove_helpers_refuse_relative_and_root_paths() {
        assert!(remove_old(Path::new("/")).is_err());
        assert!(remove_old(Path::new("rel")).is_err());
        assert!(remove_partial(Path::new("/"), true).is_err());
    }
}
