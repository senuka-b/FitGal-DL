//! Finding games that are already installed: which sub-folders of a folder
//! look like a game, what to call them, and which `.exe` starts them. Offline
//! and read-only: only directory entries and file sizes are looked at.

use std::fs;
use std::path::{Component, Path, PathBuf};

use super::exe::rank_executables;

/// At most this many sub-folders of a scanned folder are looked at.
const MAX_SUBFOLDERS: usize = 200;

/// How deep below the scanned folder an `.exe` may be for the folder itself
/// to count as a game.
const ROOT_EXE_DEPTH: usize = 2;

/// How many folders [`game_folder_for_exe`] walks up at most.
const MAX_WALK_UP: usize = 3;

/// Folder names (lowercase) that hold a game's programs but are not its folder.
const BIN_LIKE: &[&str] = &["bin", "binaries", "win64", "x64", "x86", "win32", "game"];

/// One game found by [`scan_folder`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The folder's name, cleaned (see [`clean_name`]).
    pub name: String,
    /// The game's folder.
    pub folder: PathBuf,
    /// Likely programs to start, best first (never empty).
    pub exes: Vec<PathBuf>,
}

/// Finds the games in `root`.
///
/// When `root` itself is a game (it holds a ranked `.exe` directly, or at most
/// two levels down through bin-like folders such as `bin/x64`) the result is
/// that one game. Otherwise each direct sub-folder with a ranked `.exe` is a
/// game; hidden and symlinked sub-folders are skipped and at most 200 are read.
/// The result is sorted by name, case-insensitively.
pub fn scan_folder(root: &Path) -> Vec<Candidate> {
    let root_name: String = clean_name(&folder_name(root));
    let root_exes: Vec<PathBuf> = rank_executables(root, &root_name);
    if root_exes.iter().any(|exe| is_root_game_exe(root, exe)) {
        return vec![Candidate {
            name: root_name,
            folder: root.to_path_buf(),
            exes: root_exes,
        }];
    }

    let Ok(read) = fs::read_dir(root) else {
        tracing::debug!("scan: cannot read {}", root.display());
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = read
        .flatten()
        // `DirEntry::file_type` does not follow symlinks: a symlinked folder is not a dir here.
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| entry.path())
        .collect();
    folders.sort();
    folders.truncate(MAX_SUBFOLDERS);

    let mut found: Vec<Candidate> = Vec::new();
    for folder in folders {
        let name: String = clean_name(&folder_name(&folder));
        let exes: Vec<PathBuf> = rank_executables(&folder, &name);
        if !exes.is_empty() {
            found.push(Candidate { name, folder, exes });
        }
    }
    found.sort_by(|a, b| {
        (a.name.to_lowercase(), &a.folder).cmp(&(b.name.to_lowercase(), &b.folder))
    });
    found
}

/// True when `exe` is directly in `root`, or at most [`ROOT_EXE_DEPTH`] levels
/// down with every level in between bin-like. A plain sub-folder holding a
/// program is another game in a folder of games, not part of this one.
fn is_root_game_exe(root: &Path, exe: &Path) -> bool {
    let Ok(relative) = exe.strip_prefix(root) else {
        return false;
    };
    let mut parts: Vec<Component<'_>> = relative.components().collect();
    parts.pop(); // the file name
    parts.len() <= ROOT_EXE_DEPTH
        && parts.iter().all(|part| match part {
            Component::Normal(name) => is_bin_like(&name.to_string_lossy()),
            _ => false,
        })
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn is_bin_like(name: &str) -> bool {
    let lower: String = name.to_lowercase();
    BIN_LIKE.contains(&lower.as_str())
}

/// A game name from a folder name: `_` and `.` become spaces, trailing
/// `[...]` tags (`[FitGirl Repack]`) and a trailing version (`v1.02`) are
/// dropped, and the result is trimmed. Parentheses stay (`Hades II (2025)`).
pub fn clean_name(folder_name: &str) -> String {
    let mut text: &str = folder_name.trim();
    while text.ends_with(']') {
        match text.rfind('[') {
            Some(open) => text = text[..open].trim_end(),
            None => break,
        }
    }
    let spaced: String = text.replace(['_', '.'], " ");
    let mut words: Vec<&str> = spaced.split_whitespace().collect();
    // Drop a trailing version: a `v<number>` word and the number words after it.
    if let Some(start) = words.iter().rposition(|word| is_version_start(word)) {
        let rest_is_numbers: bool = words[start + 1..]
            .iter()
            .all(|word| word.chars().all(|c| c.is_ascii_digit()));
        if start > 0 && rest_is_numbers {
            words.truncate(start);
        }
    }
    if words.is_empty() {
        return folder_name.trim().to_owned();
    }
    words.join(" ")
}

/// `v1`, `V12`: a `v` and digits only.
fn is_version_start(word: &str) -> bool {
    let mut chars = word.chars();
    matches!(chars.next(), Some('v' | 'V'))
        && !word[1..].is_empty()
        && chars.all(|c| c.is_ascii_digit())
}

/// The game's folder for an `.exe` the user picked: its parent, and when that
/// is bin-like (`bin`, `x64`, ...) the first ancestor that is not, walking up
/// at most three levels.
pub fn game_folder_for_exe(exe: &Path) -> PathBuf {
    let mut folder: PathBuf = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    for _ in 0..MAX_WALK_UP {
        if !is_bin_like(&folder_name(&folder)) {
            break;
        }
        match folder.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => folder = parent.to_path_buf(),
            _ => break,
        }
    }
    folder
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, rel: &str, size: usize) -> PathBuf {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, vec![0u8; size]).unwrap();
        path
    }

    fn names(found: &[Candidate]) -> Vec<&str> {
        found.iter().map(|c| c.name.as_str()).collect()
    }

    #[test]
    fn a_folder_with_an_exe_is_one_game() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("Hades_v1.2");
        let exe = put(&game, "bin/x64/Hades.exe", 10);
        let found = scan_folder(&game);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Hades");
        assert_eq!(found[0].folder, game);
        assert_eq!(found[0].exes, vec![exe]);
    }

    #[test]
    fn sub_folders_become_candidates_in_name_order() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "zeta/z.exe", 1);
        put(dir.path(), "Alpha_Game/a.exe", 1);
        put(dir.path(), "beta/bin/b.exe", 1);
        let found = scan_folder(dir.path());
        assert_eq!(names(&found), ["Alpha Game", "beta", "zeta"]);
        assert_eq!(found[0].folder, dir.path().join("Alpha_Game"));
        assert_eq!(found[1].exes, vec![dir.path().join("beta/bin/b.exe")]);
    }

    #[test]
    fn hidden_and_symlinked_folders_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), ".hidden/h.exe", 1);
        put(dir.path(), "real/r.exe", 1);
        #[cfg(unix)]
        {
            let elsewhere = tempfile::tempdir().unwrap();
            put(elsewhere.path(), "x.exe", 1);
            std::os::unix::fs::symlink(elsewhere.path(), dir.path().join("linked")).unwrap();
            assert_eq!(names(&scan_folder(dir.path())), ["real"]);
        }
        #[cfg(not(unix))]
        assert_eq!(names(&scan_folder(dir.path())), ["real"]);
    }

    #[test]
    fn folders_without_executables_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "docs/readme.txt", 1);
        put(dir.path(), "tools/setup.exe", 1);
        put(dir.path(), "Fun Game/g.exe", 1);
        assert_eq!(names(&scan_folder(dir.path())), ["Fun Game"]);
    }

    #[test]
    fn a_folder_of_games_is_not_one_game() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "One/one.exe", 1);
        put(dir.path(), "Two/two.exe", 1);
        assert_eq!(names(&scan_folder(dir.path())), ["One", "Two"]);
    }

    #[test]
    fn at_most_200_sub_folders_are_read() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..205 {
            put(dir.path(), &format!("g{i:03}/g.exe"), 1);
        }
        assert_eq!(scan_folder(dir.path()).len(), MAX_SUBFOLDERS);
    }

    #[test]
    fn clean_name_table() {
        for (input, want) in [
            ("Elden_Ring_v1.02 [FitGirl Repack]", "Elden Ring"),
            ("The.Witcher.3", "The Witcher 3"),
            ("Hades II (2025)", "Hades II (2025)"),
            ("  x  ", "x"),
            ("Game.v1.2.3", "Game"),
            ("v2", "v2"),
        ] {
            assert_eq!(clean_name(input), want, "input {input:?}");
        }
    }

    #[test]
    fn game_folder_for_exe_walks_out_of_bin_folders() {
        assert_eq!(
            game_folder_for_exe(Path::new("/g/Cyberpunk 2077/bin/x64/Cyberpunk2077.exe")),
            PathBuf::from("/g/Cyberpunk 2077")
        );
        assert_eq!(
            game_folder_for_exe(Path::new("/g/Hades/Hades.exe")),
            PathBuf::from("/g/Hades")
        );
        // At most three levels up.
        assert_eq!(
            game_folder_for_exe(Path::new("/g/bin/bin/bin/bin/a.exe")),
            PathBuf::from("/g/bin")
        );
    }
}
