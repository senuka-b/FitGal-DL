//! Finding the runners on this machine: Proton installs (Steam's own and
//! custom ones such as GE-Proton) and Wine on `PATH`.
//!
//! The scan reads known folders with `std::fs` only. A folder that cannot be
//! read is skipped. It runs on demand (when a settings screen opens), never at
//! start-up.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// Where a Proton install was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtonSource {
    /// Steam's own `steamapps/common/Proton*`.
    Steam,
    /// A `compatibilitytools.d/*` entry (GE-Proton and similar).
    Custom,
}

/// One Proton install: the folder that holds the `proton` script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProtonInstall {
    /// The folder's name, for display.
    pub name: String,
    /// The folder holding the `proton` script.
    pub folder: PathBuf,
    /// Where it was found.
    pub source: ProtonSource,
}

/// What can run Windows programs here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunnerReport {
    /// Wine on `PATH`, if any.
    pub wine: Option<PathBuf>,
    /// Proton installs, newest first.
    pub protons: Vec<ProtonInstall>,
}

/// Steam folders under the home folder.
const ROOTS: [&str; 4] = [
    ".steam/steam",
    ".steam/root",
    ".local/share/Steam",
    ".var/app/com.valvesoftware.Steam/.local/share/Steam",
];

/// Machine-wide custom-tool folders (distro-packaged Proton), independent of home.
const SYSTEM_TOOL_DIRS: [&str; 2] = [
    "/usr/share/steam/compatibilitytools.d",
    "/usr/local/share/steam/compatibilitytools.d",
];

/// Finds Wine (through `lookup`) and the Proton installs under `home`.
pub fn detect_runners(
    home: Option<&Path>,
    lookup: &dyn Fn(&str) -> Option<PathBuf>,
) -> RunnerReport {
    let system: Vec<PathBuf> = SYSTEM_TOOL_DIRS.iter().map(PathBuf::from).collect();
    detect_runners_in(home, lookup, &system)
}

/// [`detect_runners`] with the machine-wide custom-tool folders given.
pub fn detect_runners_in(
    home: Option<&Path>,
    lookup: &dyn Fn(&str) -> Option<PathBuf>,
    system_dirs: &[PathBuf],
) -> RunnerReport {
    let wine: Option<PathBuf> = lookup("wine64").or_else(|| lookup("wine"));
    let mut protons: Vec<ProtonInstall> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    if let Some(home) = home {
        let mut roots: Vec<PathBuf> = Vec::new();
        for relative in ROOTS {
            add_root(&mut roots, home.join(relative));
        }
        // Libraries listed by a root's own list are scanned after the roots.
        let listed: Vec<PathBuf> = roots
            .iter()
            .filter_map(|root| {
                std::fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf")).ok()
            })
            .flat_map(|text| library_paths(&text))
            .collect();
        for library in listed {
            add_root(&mut roots, library);
        }
        for root in &roots {
            scan_dir(
                &root.join("steamapps").join("common"),
                ProtonSource::Steam,
                true,
                &mut seen,
                &mut protons,
            );
            scan_dir(
                &root.join("compatibilitytools.d"),
                ProtonSource::Custom,
                false,
                &mut seen,
                &mut protons,
            );
        }
    }
    for dir in system_dirs {
        scan_dir(dir, ProtonSource::Custom, false, &mut seen, &mut protons);
    }
    protons.sort_by(|a, b| natural_cmp(&b.name, &a.name));
    RunnerReport { wine, protons }
}

/// Adds a root once, judged by canonical path; a root that cannot be resolved is dropped.
fn add_root(roots: &mut Vec<PathBuf>, root: PathBuf) {
    let Ok(canonical) = root.canonicalize() else {
        return;
    };
    if !roots.contains(&canonical) {
        roots.push(canonical);
    }
}

/// Adds every folder of `dir` that holds a `proton` file (and, when
/// `need_proton_name`, whose name starts with `Proton` in any case).
fn scan_dir(
    dir: &Path,
    source: ProtonSource,
    need_proton_name: bool,
    seen: &mut HashSet<PathBuf>,
    out: &mut Vec<ProtonInstall>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let folder: PathBuf = entry.path();
        let name: String = entry.file_name().to_string_lossy().into_owned();
        if need_proton_name && !name.to_lowercase().starts_with("proton") {
            continue;
        }
        if !folder.join("proton").is_file() {
            continue;
        }
        let Ok(canonical) = folder.canonicalize() else {
            continue;
        };
        if seen.insert(canonical) {
            out.push(ProtonInstall {
                name,
                folder,
                source,
            });
        }
    }
}

/// Every `"path"` value of a `libraryfolders.vdf`, with `\\` read as `\`.
pub fn library_paths(vdf_text: &str) -> Vec<PathBuf> {
    vdf_text
        .lines()
        .filter_map(|line| {
            let mut parts = quoted_strings(line.trim());
            let key: String = parts.next()?;
            let value: String = parts.next()?;
            (key == "path" && !value.is_empty()).then(|| PathBuf::from(value))
        })
        .collect()
}

/// The quoted strings of one line, unescaping `\\` and `\"`.
fn quoted_strings(line: &str) -> impl Iterator<Item = String> + '_ {
    let mut chars = line.chars();
    std::iter::from_fn(move || {
        // Skip to the opening quote.
        chars.find(|c| *c == '"')?;
        let mut text = String::new();
        loop {
            match chars.next()? {
                '"' => return Some(text),
                '\\' => match chars.next()? {
                    'n' => text.push('\n'),
                    't' => text.push('\t'),
                    other => text.push(other),
                },
                other => text.push(other),
            }
        }
    })
}

/// Compares two names, reading runs of digits as numbers (`9` < `10`).
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut left = a.chars().peekable();
    let mut right = b.chars().peekable();
    loop {
        match (left.peek().copied(), right.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(l), Some(r)) if l.is_ascii_digit() && r.is_ascii_digit() => {
                let l_run: String = take_digits(&mut left);
                let r_run: String = take_digits(&mut right);
                let l_trim: &str = l_run.trim_start_matches('0');
                let r_trim: &str = r_run.trim_start_matches('0');
                let order = l_trim
                    .len()
                    .cmp(&r_trim.len())
                    .then_with(|| l_trim.cmp(r_trim));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(l), Some(r)) => {
                if l != r {
                    return l.cmp(&r);
                }
                left.next();
                right.next();
            }
        }
    }
}

/// Takes the run of ASCII digits at the front.
fn take_digits(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut run = String::new();
    while let Some(c) = chars.next_if(char::is_ascii_digit) {
        run.push(c);
    }
    run
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn make_proton(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("proton"), b"#!/usr/bin/env python3").unwrap();
    }

    fn no_wine(_: &str) -> Option<PathBuf> {
        None
    }

    #[test]
    fn library_paths_reads_every_path_line() {
        let text = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"/home/me/.local/share/Steam\"\n\t\t\"label\"\t\t\"\"\n\t\t\"totalsize\"\t\t\"0\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"/mnt/games/SteamLibrary\"\n\t}\n\t\"2\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t}\n}\n";
        assert_eq!(
            library_paths(text),
            vec![
                PathBuf::from("/home/me/.local/share/Steam"),
                PathBuf::from("/mnt/games/SteamLibrary"),
                PathBuf::from("D:\\SteamLibrary"),
            ]
        );
    }

    #[test]
    fn natural_cmp_reads_digit_runs_as_numbers() {
        assert_eq!(
            natural_cmp("GE-Proton9-20", "GE-Proton9-3"),
            Ordering::Greater
        );
        assert_eq!(natural_cmp("Proton 9.0", "Proton 10.0"), Ordering::Less);
        assert_eq!(natural_cmp("Proton 9.0", "Proton 9.0"), Ordering::Equal);
        assert_eq!(natural_cmp("Proton 9", "Proton 9.1"), Ordering::Less);
    }

    #[test]
    fn detect_finds_steam_custom_and_listed_libraries_newest_first() {
        let home = TempDir::new().unwrap();
        let steam = home.path().join(".steam/steam");
        let common = steam.join("steamapps/common");
        make_proton(&common.join("Proton 9.0"));
        make_proton(&common.join("Proton - Experimental"));
        make_proton(&common.join("Other Game"));
        std::fs::create_dir_all(common.join("Proton Broken")).unwrap();
        let custom = home
            .path()
            .join(".local/share/Steam/compatibilitytools.d/GE-Proton9-20");
        make_proton(&custom);
        let flatpak = home.path().join(
            ".var/app/com.valvesoftware.Steam/.local/share/Steam/compatibilitytools.d/GE-Proton8-5",
        );
        make_proton(&flatpak);

        let library = home.path().join("library");
        make_proton(&library.join("steamapps/common/Proton 8.0"));
        std::fs::write(
            steam.join("steamapps/libraryfolders.vdf"),
            format!(
                "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
                library.display()
            ),
        )
        .unwrap();

        let report = detect_runners_in(Some(home.path()), &no_wine, &[]);
        let found: Vec<(&str, ProtonSource)> = report
            .protons
            .iter()
            .map(|p| (p.name.as_str(), p.source))
            .collect();
        assert_eq!(
            found,
            vec![
                ("Proton 9.0", ProtonSource::Steam),
                ("Proton 8.0", ProtonSource::Steam),
                ("Proton - Experimental", ProtonSource::Steam),
                ("GE-Proton9-20", ProtonSource::Custom),
                ("GE-Proton8-5", ProtonSource::Custom),
            ]
        );
        assert!(report.protons[3].folder.ends_with("GE-Proton9-20"));
        assert!(report.protons[4].folder.ends_with("GE-Proton8-5"));
        assert_eq!(report.wine, None);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_root_lists_each_install_once() {
        let home = TempDir::new().unwrap();
        make_proton(&home.path().join(".steam/steam/steamapps/common/Proton 9.0"));
        std::os::unix::fs::symlink(
            home.path().join(".steam/steam"),
            home.path().join(".steam/root"),
        )
        .unwrap();
        let report = detect_runners_in(Some(home.path()), &no_wine, &[]);
        assert_eq!(report.protons.len(), 1);
    }

    #[test]
    fn no_home_gives_only_wine() {
        let lookup = |name: &str| (name == "wine").then(|| PathBuf::from("/usr/bin/wine"));
        let report = detect_runners_in(None, &lookup, &[]);
        assert_eq!(report.wine, Some(PathBuf::from("/usr/bin/wine")));
        assert!(report.protons.is_empty());
    }

    #[test]
    fn wine64_wins_over_wine() {
        let lookup = |name: &str| Some(PathBuf::from(format!("/usr/bin/{name}")));
        let report = detect_runners_in(None, &lookup, &[]);
        assert_eq!(report.wine, Some(PathBuf::from("/usr/bin/wine64")));
    }

    #[test]
    fn missing_roots_are_skipped_silently() {
        let home = TempDir::new().unwrap();
        let report = detect_runners_in(Some(home.path()), &no_wine, &[]);
        assert!(report.protons.is_empty());
    }

    #[test]
    fn system_tool_folders_are_scanned_without_a_home() {
        let system = TempDir::new().unwrap();
        make_proton(&system.path().join("proton-cachyos"));
        std::fs::create_dir_all(system.path().join("not-proton")).unwrap();
        let other = TempDir::new().unwrap();
        make_proton(&other.path().join("GE-Proton9-1"));
        let dirs = [system.path().to_path_buf(), other.path().to_path_buf()];
        let report = detect_runners_in(None, &no_wine, &dirs);
        let found: Vec<(&str, ProtonSource)> = report
            .protons
            .iter()
            .map(|p| (p.name.as_str(), p.source))
            .collect();
        assert_eq!(
            found,
            vec![
                ("proton-cachyos", ProtonSource::Custom),
                ("GE-Proton9-1", ProtonSource::Custom),
            ]
        );
    }
}
