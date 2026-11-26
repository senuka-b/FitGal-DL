//! Finding the folder an installer just created.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use super::exe::normalise;

/// Slack before `since`, for coarse file-system timestamps.
const SLACK: Duration = Duration::from_secs(5);

/// Folders that Windows or its installers own; never a game.
const SYSTEM_FOLDERS: &[&str] = &[
    "common files",
    "windows defender",
    "windows defender advanced threat protection",
    "internet explorer",
    "windows mail",
    "windows media player",
    "windows nt",
    "windows photo viewer",
    "windows portable devices",
    "windows security",
    "windows sidebar",
    "windowsapps",
    "windowspowershell",
    "modifiablewindowsapps",
    "msbuild",
    "reference assemblies",
    "uninstall information",
    "dotnet",
    "microsoft.net",
    "microsoft update health tools",
];

/// Direct sub-folders of `roots` modified at or after `since - 5 s`, system
/// folders excluded. Sorted by path so the result is stable.
pub fn new_install_dirs(roots: &[PathBuf], since: SystemTime) -> Vec<PathBuf> {
    let threshold = since.checked_sub(SLACK).unwrap_or(SystemTime::UNIX_EPOCH);
    let mut out = Vec::new();
    for root in roots {
        let Ok(read) = fs::read_dir(root) else {
            continue;
        };
        for entry in read.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !kind.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if SYSTEM_FOLDERS.contains(&name.as_str()) {
                continue;
            }
            let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else {
                continue;
            };
            if modified >= threshold {
                out.push(entry.path());
            }
        }
    }
    out.sort();
    out
}

/// The best candidate: a folder whose name and the game's contain one another,
/// else the only candidate, else none (never a guess between several).
pub fn pick_install_folder(candidates: &[PathBuf], game_name: &str) -> Option<PathBuf> {
    let game = normalise(game_name);
    if !game.is_empty() {
        let hit = candidates.iter().find(|c| {
            let n = normalise(
                &c.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            );
            !n.is_empty() && (n.contains(&game) || game.contains(&n))
        });
        if let Some(c) = hit {
            return Some(c.clone());
        }
    }
    match candidates {
        [only] => Some(only.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn mk(root: &Path, name: &str) -> PathBuf {
        let p = root.join(name);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn only_recent_folders_and_no_system_folders() {
        let d = tempfile::tempdir().unwrap();
        let old = mk(d.path(), "Old Game");
        let new = mk(d.path(), "New Game");
        mk(d.path(), "Common Files");
        mk(d.path(), "Windows Defender");
        fs::write(d.path().join("file.txt"), "x").unwrap();
        let hour = Duration::from_secs(3600);
        let old_time = SystemTime::now() - hour;
        fs::File::open(&old)
            .unwrap()
            .set_modified(old_time)
            .unwrap();
        let since = SystemTime::now();
        let r = new_install_dirs(&[d.path().to_path_buf()], since);
        assert_eq!(r, vec![new]);
    }

    #[test]
    fn slack_of_five_seconds_is_allowed() {
        let d = tempfile::tempdir().unwrap();
        let a = mk(d.path(), "A");
        let b = mk(d.path(), "B");
        let since = SystemTime::now();
        fs::File::open(&a)
            .unwrap()
            .set_modified(since - Duration::from_secs(4))
            .unwrap();
        fs::File::open(&b)
            .unwrap()
            .set_modified(since - Duration::from_secs(10))
            .unwrap();
        assert_eq!(new_install_dirs(&[d.path().to_path_buf()], since), vec![a]);
    }

    #[test]
    fn since_before_epoch_is_saturating() {
        let d = tempfile::tempdir().unwrap();
        let a = mk(d.path(), "A");
        let r = new_install_dirs(&[d.path().to_path_buf()], SystemTime::UNIX_EPOCH);
        assert_eq!(r, vec![a]);
    }

    #[test]
    fn missing_root_is_skipped() {
        let d = tempfile::tempdir().unwrap();
        assert!(new_install_dirs(&[d.path().join("nope")], SystemTime::UNIX_EPOCH).is_empty());
    }

    #[test]
    fn name_match_is_chosen() {
        let c = vec![
            PathBuf::from("/x/Redwood Tools"),
            PathBuf::from("/x/Cyber Punk 2077"),
        ];
        assert_eq!(
            pick_install_folder(&c, "Cyberpunk 2077"),
            Some(PathBuf::from("/x/Cyber Punk 2077"))
        );
    }

    #[test]
    fn game_name_containing_folder_name_matches() {
        let c = vec![PathBuf::from("/x/Other"), PathBuf::from("/x/Hades")];
        assert_eq!(
            pick_install_folder(&c, "Hades II"),
            Some(PathBuf::from("/x/Hades"))
        );
    }

    #[test]
    fn two_unrelated_give_none_one_unrelated_is_chosen() {
        let two = vec![PathBuf::from("/x/Alpha"), PathBuf::from("/x/Beta")];
        assert_eq!(pick_install_folder(&two, "Gamma"), None);
        let one = vec![PathBuf::from("/x/Alpha")];
        assert_eq!(
            pick_install_folder(&one, "Gamma"),
            Some(PathBuf::from("/x/Alpha"))
        );
        assert_eq!(pick_install_folder(&[], "Gamma"), None);
    }
}
