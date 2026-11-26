//! Executable ranking: which `.exe` in an install folder is most likely the
//! game itself. Reads directory entries and sizes only; nothing is run.

use std::cmp::Reverse;
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_DEPTH: usize = 4;
const MAX_ENTRIES: usize = 5000;
const MAX_RESULTS: usize = 8;
const MIN_NAME_MATCH: usize = 4;

/// File names (lowercase) that start like an installer or helper.
const BLOCKED_PREFIXES: &[&str] = &[
    "unins",
    "setup",
    "vc_redist",
    "vcredist",
    "dxsetup",
    "dotnet",
    "ndp",
    "crashreport",
    "crashhandler",
    "unitycrashhandler",
    "ue4prereq",
    "oalinst",
    "physx",
    "directx",
    "installer",
    "launcher_helper",
    "notification_helper",
];

/// Folder names (lowercase) whose contents are never candidates.
const BLOCKED_DIRS: &[&str] = &[
    "redist",
    "_commonredist",
    "commonredist",
    "directx",
    "__installer",
    "prerequisites",
    "support",
];

struct Candidate {
    path: PathBuf,
    name_match: bool,
    size: u64,
    depth: usize,
    file_name: String,
}

/// Lowercase letters and digits only.
pub(crate) fn normalise(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn shares_prefix(a: &str, b: &str) -> bool {
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count() >= MIN_NAME_MATCH
}

fn is_blocked_dir(name: &str, parent: &str) -> bool {
    let lower = name.to_lowercase();
    BLOCKED_DIRS.contains(&lower.as_str()) || (lower == "extras" && parent == "engine")
}

fn is_exe(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
}

/// The executables of `folder`, best first, at most eight.
pub fn rank_executables(folder: &Path, game_name: &str) -> Vec<PathBuf> {
    let game = normalise(game_name);
    let mut found: Vec<Candidate> = Vec::new();
    let mut seen = 0usize;
    // Breadth first, so the entry cap cuts the deepest levels first.
    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    queue.push_back((folder.to_path_buf(), 0));

    'walk: while let Some((dir, depth)) = queue.pop_front() {
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        let dir_name = dir
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        for entry in read.flatten() {
            seen += 1;
            if seen > MAX_ENTRIES {
                break 'walk;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            let file_name = entry.file_name().to_string_lossy().into_owned();
            if kind.is_dir() {
                // Real directories only: a symlinked directory is never entered.
                if depth < MAX_DEPTH && !is_blocked_dir(&file_name, &dir_name) {
                    queue.push_back((path, depth + 1));
                }
                continue;
            }
            if !is_exe(&file_name) {
                continue;
            }
            let lower = file_name.to_lowercase();
            if BLOCKED_PREFIXES.iter().any(|p| lower.starts_with(p)) {
                continue;
            }
            // A symlink counts only when it points at a regular file.
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let stem = normalise(
                Path::new(&file_name)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(""),
            );
            found.push(Candidate {
                path,
                name_match: shares_prefix(&stem, &game),
                size: meta.len(),
                depth,
                file_name: lower,
            });
        }
    }

    found.sort_by(|a, b| {
        (
            Reverse(a.name_match),
            Reverse(a.size),
            a.depth,
            &a.file_name,
            &a.path,
        )
            .cmp(&(
                Reverse(b.name_match),
                Reverse(b.size),
                b.depth,
                &b.file_name,
                &b.path,
            ))
    });
    found.truncate(MAX_RESULTS);
    found.into_iter().map(|c| c.path).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, rel: &str, size: usize) -> PathBuf {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, vec![0u8; size]).unwrap();
        p
    }

    fn names(v: &[PathBuf]) -> Vec<String> {
        v.iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn blocklisted_names_are_dropped() {
        let d = tempfile::tempdir().unwrap();
        for n in [
            "unins000.exe",
            "Setup.exe",
            "vc_redist.x64.exe",
            "VCRedist.exe",
            "dxsetup.exe",
            "dotnetfx.exe",
            "ndp48.exe",
            "CrashReporter.exe",
            "UnityCrashHandler64.exe",
            "UE4PrereqSetup_x64.exe",
            "oalinst.exe",
            "PhysX.exe",
            "installer.exe",
            "launcher_helper.exe",
            "notification_helper.exe",
        ] {
            put(d.path(), n, 10);
        }
        put(d.path(), "game.exe", 1);
        assert_eq!(names(&rank_executables(d.path(), "x")), ["game.exe"]);
    }

    #[test]
    fn blocked_folders_are_skipped() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "redist/big.exe", 100);
        put(d.path(), "_CommonRedist/big2.exe", 100);
        put(d.path(), "Support/big3.exe", 100);
        put(d.path(), "Engine/Extras/big4.exe", 100);
        put(d.path(), "Engine/Binaries/ok.exe", 1);
        assert_eq!(names(&rank_executables(d.path(), "x")), ["ok.exe"]);
    }

    #[test]
    fn name_match_beats_size() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "huge.exe", 1000);
        put(d.path(), "Witcher3.exe", 1);
        let r = rank_executables(d.path(), "Witcher 3: Wild Hunt");
        assert_eq!(names(&r), ["Witcher3.exe", "huge.exe"]);
        let r = rank_executables(d.path(), "Unrelated");
        assert_eq!(names(&r), ["huge.exe", "Witcher3.exe"]);
    }

    #[test]
    fn larger_beats_smaller_and_shallow_beats_deep() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "a.exe", 10);
        put(d.path(), "b.exe", 20);
        put(d.path(), "sub/c.exe", 20);
        let r = rank_executables(d.path(), "zzzz");
        assert_eq!(names(&r), ["b.exe", "c.exe", "a.exe"]);
        assert_eq!(r[1], d.path().join("sub/c.exe"));
    }

    #[test]
    fn extension_is_case_insensitive_and_odd_names_kept() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "GAME.EXE", 5);
        put(d.path(), "My Game ü.exe", 4);
        put(d.path(), "notes.txt", 100);
        let r = rank_executables(d.path(), "zzzz");
        assert_eq!(names(&r), ["GAME.EXE", "My Game ü.exe"]);
    }

    #[test]
    fn at_most_eight_kept() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..12 {
            put(d.path(), &format!("g{i:02}.exe"), 10 + i);
        }
        let r = rank_executables(d.path(), "zzzz");
        assert_eq!(r.len(), 8);
        assert_eq!(names(&r)[0], "g11.exe");
    }

    #[test]
    fn depth_is_limited() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "a/b/c/d/ok.exe", 1);
        put(d.path(), "a/b/c/d/e/deep.exe", 1);
        assert_eq!(names(&rank_executables(d.path(), "x")), ["ok.exe"]);
    }

    #[cfg(unix)]
    #[test]
    fn directory_symlink_loop_terminates() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "game.exe", 1);
        std::os::unix::fs::symlink(d.path(), d.path().join("loop")).unwrap();
        assert_eq!(names(&rank_executables(d.path(), "x")), ["game.exe"]);
    }

    #[test]
    fn entry_cap_cuts_deeper_levels_first() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "shallow.exe", 1);
        let junk = d.path().join("junk");
        fs::create_dir(&junk).unwrap();
        for i in 0..=MAX_ENTRIES {
            fs::write(junk.join(format!("f{i}.txt")), "").unwrap();
        }
        // Listed after the junk folder was queued; reached only past the cap.
        put(d.path(), "junk/sub/deep.exe", 1);
        assert_eq!(names(&rank_executables(d.path(), "x")), ["shallow.exe"]);
    }

    #[test]
    fn equal_candidates_order_by_full_path() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "b/same.exe", 5);
        put(d.path(), "a/same.exe", 5);
        let r = rank_executables(d.path(), "zzzz");
        assert_eq!(
            r,
            [d.path().join("a/same.exe"), d.path().join("b/same.exe")]
        );
    }

    #[test]
    fn missing_folder_gives_empty() {
        let d = tempfile::tempdir().unwrap();
        assert!(rank_executables(&d.path().join("nope"), "x").is_empty());
    }
}
