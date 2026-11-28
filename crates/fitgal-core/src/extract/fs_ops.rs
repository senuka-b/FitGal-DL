//! The file operations of an extraction run, and the only code that deletes.
//!
//! Every path handled here is a direct child of the game folder, and every
//! deletion goes through [`child_of`], which refuses a relative or root game
//! folder and any name that is empty, `.`, `..`, absolute or holds a separator.
//! A symlink is removed as a link and never followed.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use super::ExtractTarget;

/// Name of the folder a subfolder run unpacks into before it is published.
pub const STAGING_DIR: &str = "extracted.partial";
/// Name of the published output folder.
pub const OUTPUT_DIR: &str = "extracted";

/// The top-level entry names of a folder at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot(HashSet<OsString>);

/// An `InvalidInput` error with `message`.
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.to_owned())
}

/// Refuses a game folder that is relative, a filesystem root or holds `..`.
fn check_folder(folder: &Path) -> io::Result<()> {
    if !folder.is_absolute() {
        return Err(invalid("game folder must be absolute"));
    }
    if folder.parent().is_none() {
        return Err(invalid("game folder must not be a filesystem root"));
    }
    if folder
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(invalid("game folder must not contain `..`"));
    }
    Ok(())
}

/// The single name check: `folder` joined with `name`, which must be one plain
/// path component (no separator, `.`, `..`, root or NUL), so the result is
/// always a direct child of `folder` and never `folder` itself.
fn child_of(folder: &Path, name: &OsStr) -> io::Result<PathBuf> {
    check_folder(folder)?;
    let text = name.to_string_lossy();
    if text.contains(['/', '\\', '\0']) {
        return Err(invalid("entry name must not hold a separator"));
    }
    let mut parts = Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(only)), None) if only == name => Ok(folder.join(name)),
        _ => Err(invalid("entry name must be a single plain name")),
    }
}

/// Removes one direct child of the game folder: a file, a symlink (as a link,
/// never followed) or, when `allow_dir`, a directory tree. A missing child is
/// `Ok`; returns whether something was removed.
fn remove_child(folder: &Path, name: &OsStr, allow_dir: bool) -> io::Result<bool> {
    let path = child_of(folder, name)?;
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err),
    };
    let result = if meta.file_type().is_dir() {
        if !allow_dir {
            return Err(invalid("refusing to remove a directory"));
        }
        fs::remove_dir_all(&path)
    } else {
        // Files and symlinks; a Windows directory symlink needs `remove_dir`.
        fs::remove_file(&path).or_else(|err| {
            if meta.file_type().is_symlink() {
                fs::remove_dir(&path)
            } else {
                Err(err)
            }
        })
    };
    match result {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

/// Records the top-level entry names of `folder`.
pub fn snapshot(folder: &Path) -> io::Result<Snapshot> {
    check_folder(folder)?;
    let mut names = HashSet::new();
    for entry in fs::read_dir(folder)? {
        names.insert(entry?.file_name());
    }
    Ok(Snapshot(names))
}

/// Where a run unpacks to: the staging folder, or the game folder itself.
pub fn output_dir(folder: &Path, target: ExtractTarget) -> PathBuf {
    match target {
        ExtractTarget::Subfolder => folder.join(STAGING_DIR),
        ExtractTarget::InPlace => folder.to_path_buf(),
    }
}

/// The folder an after-each-set run unpacks into directly, with no staging:
/// the game folder itself, or `extracted` inside it, created when missing and
/// never replaced. Nothing is deleted here; a name that exists but is not a
/// directory is an error.
pub fn prepare_direct_output(folder: &Path, target: ExtractTarget) -> io::Result<PathBuf> {
    match target {
        ExtractTarget::InPlace => {
            check_folder(folder)?;
            Ok(folder.to_path_buf())
        }
        ExtractTarget::Subfolder => {
            let output = child_of(folder, OsStr::new(OUTPUT_DIR))?;
            match fs::symlink_metadata(&output) {
                Ok(meta) if meta.file_type().is_dir() => {}
                Ok(_) => return Err(invalid("output folder name is taken by a file")),
                Err(err) if err.kind() == io::ErrorKind::NotFound => fs::create_dir(&output)?,
                Err(err) => return Err(err),
            }
            Ok(output)
        }
    }
}

/// Removes a stale staging folder and creates an empty one.
pub fn prepare_staging(folder: &Path) -> io::Result<PathBuf> {
    remove_child(folder, OsStr::new(STAGING_DIR), true)?;
    let staging = child_of(folder, OsStr::new(STAGING_DIR))?;
    fs::create_dir(&staging)?;
    Ok(staging)
}

/// Replaces the published output with the staging folder. Fails without
/// touching the old output when the staging folder is not a real directory.
pub fn publish_staging(folder: &Path) -> io::Result<()> {
    let staging = child_of(folder, OsStr::new(STAGING_DIR))?;
    let output = child_of(folder, OsStr::new(OUTPUT_DIR))?;
    if !fs::symlink_metadata(&staging)?.file_type().is_dir() {
        return Err(invalid("staging folder is not a directory"));
    }
    remove_child(folder, OsStr::new(OUTPUT_DIR), true)?;
    fs::rename(staging, output)
}

/// Removes the staging folder if it exists.
pub fn discard_staging(folder: &Path) -> io::Result<()> {
    remove_child(folder, OsStr::new(STAGING_DIR), true).map(drop)
}

/// Which new top-level entries a cleanup may remove.
#[derive(Debug, Clone, Copy)]
pub enum Scope<'a> {
    /// Every new entry: the folder is one the app made for the run.
    Everything,
    /// Only new entries with one of these names: the folder is shared (the
    /// game folder itself) and the names are what the archive unpacks to, so
    /// a file another program put there meanwhile survives.
    Only(&'a [String]),
}

/// Removes the top-level entries that appeared after `before`, except the
/// tracked names in `keep`, and, when `scope` is `Only`, nothing that is not
/// one of those names.
pub fn discard_new_entries(
    folder: &Path,
    before: &Snapshot,
    keep: &[String],
    scope: Scope<'_>,
) -> io::Result<()> {
    check_folder(folder)?;
    for name in keep {
        child_of(folder, OsStr::new(name))?;
    }
    let in_scope = |name: &OsStr| match scope {
        Scope::Everything => true,
        Scope::Only(names) => names.iter().any(|n| OsStr::new(n) == name),
    };
    let mut doomed = Vec::new();
    for entry in fs::read_dir(folder)? {
        let name = entry?.file_name();
        if !before.0.contains(&name)
            && !keep.iter().any(|k| OsStr::new(k) == name)
            && in_scope(&name)
        {
            doomed.push(name);
        }
    }
    for name in &doomed {
        remove_child(folder, name, true)?;
    }
    Ok(())
}

/// Removes the named archive files (never directories); returns how many
/// existed. Every name is vetted before the first removal, so one bad name
/// deletes nothing.
pub fn delete_archives(folder: &Path, names: &[String]) -> io::Result<usize> {
    for name in names {
        child_of(folder, OsStr::new(name))?;
    }
    let mut removed = 0;
    for name in names {
        if remove_child(folder, OsStr::new(name), false)? {
            removed += 1;
        }
    }
    Ok(removed)
}

/// Removes the published output folder and the staging folder.
pub fn remove_output_dir(folder: &Path) -> io::Result<()> {
    remove_child(folder, OsStr::new(OUTPUT_DIR), true)?;
    remove_child(folder, OsStr::new(STAGING_DIR), true)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::ErrorKind;
    use tempfile::TempDir;

    fn touch(dir: &Path, name: &str) {
        fs::write(dir.join(name), b"x").unwrap();
    }

    #[test]
    fn output_dir_follows_the_target() {
        let f = Path::new("/g");
        assert_eq!(
            output_dir(f, ExtractTarget::Subfolder),
            Path::new("/g/extracted.partial")
        );
        assert_eq!(output_dir(f, ExtractTarget::InPlace), Path::new("/g"));
    }

    #[test]
    fn prepare_staging_replaces_a_stale_folder() {
        let tmp = TempDir::new().unwrap();
        let stale = tmp.path().join(STAGING_DIR);
        fs::create_dir(&stale).unwrap();
        touch(&stale, "old.bin");
        let made = prepare_staging(tmp.path()).unwrap();
        assert_eq!(made, stale);
        assert!(made.is_dir());
        assert!(!made.join("old.bin").exists());
    }

    #[test]
    fn publish_staging_replaces_the_old_output_only_after_the_rename_source_exists() {
        let tmp = TempDir::new().unwrap();
        let out = tmp.path().join(OUTPUT_DIR);
        fs::create_dir(&out).unwrap();
        touch(&out, "old.bin");
        assert!(publish_staging(tmp.path()).is_err());
        assert!(out.join("old.bin").exists());

        let staging = prepare_staging(tmp.path()).unwrap();
        touch(&staging, "new.bin");
        publish_staging(tmp.path()).unwrap();
        assert!(out.join("new.bin").exists());
        assert!(!out.join("old.bin").exists());
        assert!(!staging.exists());
    }

    #[test]
    fn discard_staging_ignores_a_missing_folder() {
        let tmp = TempDir::new().unwrap();
        discard_staging(tmp.path()).unwrap();
        let staging = prepare_staging(tmp.path()).unwrap();
        discard_staging(tmp.path()).unwrap();
        assert!(!staging.exists());
    }

    #[test]
    fn discard_new_entries_removes_only_what_appeared_after_the_snapshot() {
        let tmp = TempDir::new().unwrap();
        touch(tmp.path(), "before.txt");
        let snap = snapshot(tmp.path()).unwrap();
        touch(tmp.path(), "new.txt");
        fs::create_dir(tmp.path().join("newdir")).unwrap();
        touch(&tmp.path().join("newdir"), "inner.txt");
        discard_new_entries(tmp.path(), &snap, &[], Scope::Everything).unwrap();
        assert!(tmp.path().join("before.txt").exists());
        assert!(!tmp.path().join("new.txt").exists());
        assert!(!tmp.path().join("newdir").exists());
    }

    #[test]
    fn discard_new_entries_keeps_tracked_archive_names() {
        let tmp = TempDir::new().unwrap();
        let snap = snapshot(tmp.path()).unwrap();
        touch(tmp.path(), "a.7z.001");
        touch(tmp.path(), "junk.bin");
        discard_new_entries(
            tmp.path(),
            &snap,
            &["a.7z.001".to_owned()],
            Scope::Everything,
        )
        .unwrap();
        assert!(tmp.path().join("a.7z.001").exists());
        assert!(!tmp.path().join("junk.bin").exists());
    }

    #[test]
    fn discard_new_entries_in_a_shared_folder_removes_only_archive_names() {
        let tmp = TempDir::new().unwrap();
        let snap = snapshot(tmp.path()).unwrap();
        touch(tmp.path(), "setup.exe");
        fs::create_dir(tmp.path().join("Game")).unwrap();
        touch(&tmp.path().join("Game"), "a.bin");
        touch(tmp.path(), "browser-download.crdownload");
        let names = ["setup.exe".to_owned(), "Game".to_owned()];
        discard_new_entries(tmp.path(), &snap, &[], Scope::Only(&names)).unwrap();
        assert!(!tmp.path().join("setup.exe").exists());
        assert!(!tmp.path().join("Game").exists());
        assert!(tmp.path().join("browser-download.crdownload").exists());

        discard_new_entries(tmp.path(), &snap, &[], Scope::Only(&[])).unwrap();
        assert!(tmp.path().join("browser-download.crdownload").exists());
    }

    #[test]
    fn delete_archives_refuses_path_separators_and_deletes_nothing() {
        let tmp = TempDir::new().unwrap();
        touch(tmp.path(), "a.7z.001");
        let err =
            delete_archives(tmp.path(), &["a.7z.001".to_owned(), "../x".to_owned()]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidInput);
        assert!(tmp.path().join("a.7z.001").exists());
        let err = delete_archives(tmp.path(), &["sub/x".to_owned()]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidInput);
        let err = delete_archives(tmp.path(), &["sub\\x".to_owned()]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidInput);
    }

    #[test]
    fn delete_archives_refuses_dot_dot_and_absolute_names() {
        let tmp = TempDir::new().unwrap();
        touch(tmp.path(), "a.7z.001");
        for bad in ["..", ".", "", "/etc/passwd", "a\0b"] {
            let err =
                delete_archives(tmp.path(), &["a.7z.001".to_owned(), bad.to_owned()]).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidInput, "name {bad:?}");
            assert!(tmp.path().join("a.7z.001").exists());
        }
        let outside = TempDir::new().unwrap();
        touch(outside.path(), "victim");
        let abs = outside.path().join("victim").to_string_lossy().into_owned();
        assert!(delete_archives(tmp.path(), &[abs]).is_err());
        assert!(outside.path().join("victim").exists());
    }

    #[test]
    fn prepare_direct_output_creates_extracted_but_never_replaces_it() {
        let tmp = TempDir::new().unwrap();
        let made = prepare_direct_output(tmp.path(), ExtractTarget::Subfolder).unwrap();
        assert_eq!(made, tmp.path().join(OUTPUT_DIR));
        touch(&made, "kept.bin");
        let again = prepare_direct_output(tmp.path(), ExtractTarget::Subfolder).unwrap();
        assert_eq!(again, made);
        assert!(made.join("kept.bin").exists());
        assert_eq!(
            prepare_direct_output(tmp.path(), ExtractTarget::InPlace).unwrap(),
            tmp.path()
        );
    }

    #[test]
    fn prepare_direct_output_refuses_a_file_called_extracted() {
        let tmp = TempDir::new().unwrap();
        touch(tmp.path(), OUTPUT_DIR);
        let err = prepare_direct_output(tmp.path(), ExtractTarget::Subfolder).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidInput);
        assert!(tmp.path().join(OUTPUT_DIR).is_file());
    }

    #[cfg(unix)]
    #[test]
    fn delete_archives_removes_a_symlink_without_touching_its_target() {
        let tmp = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        touch(outside.path(), "target.bin");
        std::os::unix::fs::symlink(outside.path().join("target.bin"), tmp.path().join("l.7z"))
            .unwrap();
        assert_eq!(
            delete_archives(tmp.path(), &["l.7z".to_owned()]).unwrap(),
            1
        );
        assert!(tmp.path().join("l.7z").symlink_metadata().is_err());
        assert!(outside.path().join("target.bin").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_output_folder_is_unlinked_not_followed() {
        let tmp = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        touch(outside.path(), "keep.bin");
        std::os::unix::fs::symlink(outside.path(), tmp.path().join(OUTPUT_DIR)).unwrap();
        std::os::unix::fs::symlink(outside.path(), tmp.path().join(STAGING_DIR)).unwrap();
        remove_output_dir(tmp.path()).unwrap();
        assert!(tmp.path().join(OUTPUT_DIR).symlink_metadata().is_err());
        assert!(tmp.path().join(STAGING_DIR).symlink_metadata().is_err());
        assert!(outside.path().join("keep.bin").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_staging_folder_is_not_published() {
        let tmp = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        std::os::unix::fs::symlink(outside.path(), tmp.path().join(STAGING_DIR)).unwrap();
        assert!(publish_staging(tmp.path()).is_err());
        assert!(outside.path().exists());
    }

    #[test]
    fn delete_archives_counts_only_files_that_existed() {
        let tmp = TempDir::new().unwrap();
        touch(tmp.path(), "a.7z.001");
        let n =
            delete_archives(tmp.path(), &["a.7z.001".to_owned(), "a.7z.002".to_owned()]).unwrap();
        assert_eq!(n, 1);
        assert!(!tmp.path().join("a.7z.001").exists());
    }

    #[test]
    fn refuses_a_relative_or_root_folder() {
        let rel = Path::new("relative/dir");
        let root = Path::new("/");
        for f in [rel, root] {
            assert_eq!(
                delete_archives(f, &["a".to_owned()]).unwrap_err().kind(),
                ErrorKind::InvalidInput
            );
            assert_eq!(
                prepare_staging(f).unwrap_err().kind(),
                ErrorKind::InvalidInput
            );
            assert_eq!(
                publish_staging(f).unwrap_err().kind(),
                ErrorKind::InvalidInput
            );
            assert_eq!(
                discard_staging(f).unwrap_err().kind(),
                ErrorKind::InvalidInput
            );
            assert_eq!(
                remove_output_dir(f).unwrap_err().kind(),
                ErrorKind::InvalidInput
            );
        }
        let dotdot = Path::new("/tmp/x/../y");
        assert_eq!(
            discard_staging(dotdot).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
    }

    #[test]
    fn remove_output_dir_removes_both_extracted_and_staging() {
        let tmp = TempDir::new().unwrap();
        for d in [OUTPUT_DIR, STAGING_DIR] {
            let p = tmp.path().join(d);
            fs::create_dir(&p).unwrap();
            touch(&p, "f.bin");
        }
        touch(tmp.path(), "a.7z.001");
        remove_output_dir(tmp.path()).unwrap();
        assert!(!tmp.path().join(OUTPUT_DIR).exists());
        assert!(!tmp.path().join(STAGING_DIR).exists());
        assert!(tmp.path().join("a.7z.001").exists());
        remove_output_dir(tmp.path()).unwrap();
    }

    #[test]
    fn never_deletes_the_game_folder_itself() {
        let tmp = TempDir::new().unwrap();
        touch(tmp.path(), "a.7z.001");
        for bad in [".", "..", ""] {
            assert!(delete_archives(tmp.path(), &[bad.to_owned()]).is_err());
        }
        let snap = snapshot(tmp.path()).unwrap();
        assert!(
            discard_new_entries(tmp.path(), &snap, &["..".to_owned()], Scope::Everything).is_err()
        );
        assert!(tmp.path().is_dir());
        assert!(tmp.path().join("a.7z.001").exists());
    }
}
