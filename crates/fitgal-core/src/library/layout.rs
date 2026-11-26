//! Finding a repack inside a game's folders.
//!
//! A repack root is a folder that holds a file named `setup.exe` (any case).
//! Its checksum lists live in a folder named `MD5` (any case) directly inside
//! the root. The search looks at each given folder and then at its direct
//! sub-folders, and the first match wins.

use std::fs::DirEntry;
use std::path::{Path, PathBuf};

/// A repack found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repack {
    /// The folder that holds `setup.exe`.
    pub root: PathBuf,
    /// The `setup.exe` file (with the case it has on disk).
    pub setup: PathBuf,
    /// The `MD5` folder inside the root, if there is one.
    pub md5_dir: Option<PathBuf>,
}

/// Looks for a repack in `search_dirs`, in order.
///
/// For each folder, the folder itself is tried first, then its direct
/// sub-folders in name order. Sub-folders that are symbolic links are not entered.
pub fn find_repack(search_dirs: &[PathBuf]) -> Option<Repack> {
    for dir in search_dirs {
        if let Some(repack) = repack_at(dir) {
            return Some(repack);
        }
        for child in sub_folders(dir) {
            if let Some(repack) = repack_at(&child) {
                return Some(repack);
            }
        }
    }
    None
}

/// The repack rooted exactly at `dir`, if `dir` holds a `setup.exe`.
fn repack_at(dir: &Path) -> Option<Repack> {
    let mut entries: Vec<DirEntry> = std::fs::read_dir(dir).ok()?.flatten().collect();
    entries.sort_by_key(DirEntry::file_name);

    let setup: PathBuf = entries
        .iter()
        .find(|entry| {
            entry.file_name().eq_ignore_ascii_case("setup.exe")
                && std::fs::metadata(entry.path()).is_ok_and(|meta| meta.is_file())
        })?
        .path();
    let md5_dir: Option<PathBuf> = entries
        .iter()
        .find(|entry| {
            entry.file_name().eq_ignore_ascii_case("md5")
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
        })
        .map(DirEntry::path);

    Some(Repack {
        root: dir.to_path_buf(),
        setup,
        md5_dir,
    })
}

/// The direct sub-folders of `dir` (not symbolic links), in name order.
fn sub_folders(dir: &Path) -> Vec<PathBuf> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = read
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect();
    folders.sort();
    folders
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }

    #[test]
    fn setup_in_the_root() {
        let dir = TempDir::new().unwrap();
        touch(&dir.path().join("setup.exe"));

        let repack = find_repack(&[dir.path().to_path_buf()]).unwrap();

        assert_eq!(repack.root, dir.path());
        assert_eq!(repack.setup, dir.path().join("setup.exe"));
        assert_eq!(repack.md5_dir, None);
    }

    #[test]
    fn setup_in_a_sub_folder() {
        let dir = TempDir::new().unwrap();
        touch(&dir.path().join("Game Repack/setup.exe"));

        let repack = find_repack(&[dir.path().to_path_buf()]).unwrap();

        assert_eq!(repack.root, dir.path().join("Game Repack"));
    }

    #[test]
    fn setup_name_ignores_case() {
        let dir = TempDir::new().unwrap();
        touch(&dir.path().join("SETUP.EXE"));

        let repack = find_repack(&[dir.path().to_path_buf()]).unwrap();

        assert_eq!(repack.setup, dir.path().join("SETUP.EXE"));
    }

    #[test]
    fn md5_folder_is_found_in_either_case() {
        for name in ["MD5", "md5", "Md5"] {
            let dir = TempDir::new().unwrap();
            touch(&dir.path().join("setup.exe"));
            touch(&dir.path().join(name).join("list.md5"));

            let repack = find_repack(&[dir.path().to_path_buf()]).unwrap();

            assert_eq!(repack.md5_dir, Some(dir.path().join(name)), "{name}");
        }
    }

    #[test]
    fn an_md5_file_is_not_an_md5_folder() {
        let dir = TempDir::new().unwrap();
        touch(&dir.path().join("setup.exe"));
        touch(&dir.path().join("md5"));

        assert_eq!(
            find_repack(&[dir.path().to_path_buf()]).unwrap().md5_dir,
            None
        );
    }

    #[test]
    fn no_setup_gives_none() {
        let dir = TempDir::new().unwrap();
        touch(&dir.path().join("game.exe"));
        touch(&dir.path().join("sub/readme.txt"));
        // Two levels down is too deep.
        touch(&dir.path().join("a/b/setup.exe"));

        assert_eq!(find_repack(&[dir.path().to_path_buf()]), None);
    }

    #[test]
    fn a_missing_folder_gives_none() {
        let dir = TempDir::new().unwrap();
        assert_eq!(find_repack(&[dir.path().join("nope")]), None);
    }

    #[test]
    fn the_first_folder_wins() {
        let first = TempDir::new().unwrap();
        let second = TempDir::new().unwrap();
        touch(&first.path().join("setup.exe"));
        touch(&second.path().join("setup.exe"));

        let repack =
            find_repack(&[first.path().to_path_buf(), second.path().to_path_buf()]).unwrap();

        assert_eq!(repack.root, first.path());
    }

    #[test]
    fn a_later_folder_is_used_when_the_first_has_none() {
        let first = TempDir::new().unwrap();
        let second = TempDir::new().unwrap();
        touch(&second.path().join("setup.exe"));

        let repack =
            find_repack(&[first.path().to_path_buf(), second.path().to_path_buf()]).unwrap();

        assert_eq!(repack.root, second.path());
    }

    #[test]
    fn the_folder_itself_beats_its_sub_folders() {
        let dir = TempDir::new().unwrap();
        touch(&dir.path().join("setup.exe"));
        touch(&dir.path().join("a/setup.exe"));

        assert_eq!(
            find_repack(&[dir.path().to_path_buf()]).unwrap().root,
            dir.path()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_sub_folder_is_not_entered() {
        let dir = TempDir::new().unwrap();
        let elsewhere = TempDir::new().unwrap();
        touch(&elsewhere.path().join("setup.exe"));
        std::os::unix::fs::symlink(elsewhere.path(), dir.path().join("linked")).unwrap();

        assert_eq!(find_repack(&[dir.path().to_path_buf()]), None);
    }
}
