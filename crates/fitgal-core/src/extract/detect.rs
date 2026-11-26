//! Finding 7-Zip and unrar. The file lookup is injected so tests can fake
//! both Linux and Windows layouts.

use std::path::{Path, PathBuf};

use super::sets::ArchiveKind;
use super::{ToolKind, ToolRef};

const SEVEN_ZIP_NAMES: [&str; 4] = ["7z", "7zz", "7za", "7zr"];
const WINDOWS_SEVEN_ZIP: [&str; 2] = [
    r"C:\Program Files\7-Zip\7z.exe",
    r"C:\Program Files (x86)\7-Zip\7z.exe",
];
const WINDOWS_UNRAR: &str = r"C:\Program Files\WinRAR\UnRAR.exe";

/// The extraction programs found on this machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tools {
    /// A 7-Zip executable.
    pub seven_zip: Option<PathBuf>,
    /// RARLAB's unrar (never `unrar-free`, which cannot read RAR5).
    pub unrar: Option<PathBuf>,
}

impl Tools {
    /// The tool for a set. `.rar` needs a full 7-Zip (`7z`/`7zz`, never the
    /// stripped-down `7za`/`7zr`) or else unrar; `.zip` needs anything but
    /// `7zr`; `.7z` takes any 7-Zip.
    pub fn for_set(&self, kind: ArchiveKind) -> Option<ToolRef> {
        let seven = self
            .seven_zip
            .as_ref()
            .filter(|path| seven_zip_reads(path, kind))
            .map(|path| ToolRef {
                kind: ToolKind::SevenZip,
                path: path.clone(),
            });
        match kind {
            ArchiveKind::Rar => seven.or_else(|| self.unrar_tool()),
            ArchiveKind::SevenZip | ArchiveKind::Zip => seven,
        }
    }

    /// unrar as the second try for a `.rar` set that `tool` (a 7-Zip) cannot
    /// open: some 7-Zip builds read RAR only with an extra package. `None`
    /// when the set is not RAR, `tool` is not 7-Zip or unrar is missing.
    pub fn unrar_fallback(&self, kind: ArchiveKind, tool: &ToolRef) -> Option<ToolRef> {
        if kind == ArchiveKind::Rar && tool.kind == ToolKind::SevenZip {
            self.unrar_tool()
        } else {
            None
        }
    }

    fn unrar_tool(&self) -> Option<ToolRef> {
        self.unrar.as_ref().map(|path| ToolRef {
            kind: ToolKind::Unrar,
            path: path.clone(),
        })
    }
}

/// Whether the 7-Zip at `path` can read archives of `kind`, going by its
/// name: `7za` is the standalone build (no RAR) and `7zr` the minimal one
/// (only `.7z`).
fn seven_zip_reads(path: &Path, kind: ArchiveKind) -> bool {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match kind {
        ArchiveKind::SevenZip => true,
        ArchiveKind::Zip => stem != "7zr",
        ArchiveKind::Rar => stem != "7zr" && stem != "7za",
    }
}

/// Looks for the tools in `path_dirs` (and the usual Windows folders when
/// `windows`), asking `is_file` whether a candidate exists.
pub fn find_tools(path_dirs: &[PathBuf], windows: bool, is_file: &dyn Fn(&Path) -> bool) -> Tools {
    let seven_names: Vec<String> = SEVEN_ZIP_NAMES
        .iter()
        .map(|n| {
            if windows {
                format!("{n}.exe")
            } else {
                (*n).to_string()
            }
        })
        .collect();
    let unrar_names: Vec<String> = if windows {
        vec!["UnRAR.exe".to_string()]
    } else {
        vec!["unrar".to_string()]
    };

    let mut seven_zip = first_on_path(path_dirs, &seven_names, is_file);
    let mut unrar = first_on_path(path_dirs, &unrar_names, is_file);
    if windows {
        seven_zip = seven_zip.or_else(|| first_existing(&WINDOWS_SEVEN_ZIP, is_file));
        unrar = unrar.or_else(|| first_existing(&[WINDOWS_UNRAR], is_file));
    }
    Tools { seven_zip, unrar }
}

/// Detection against the real `PATH` and file system.
pub fn find_tools_on_system() -> Tools {
    let dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    find_tools(&dirs, cfg!(windows), &|p| p.is_file())
}

/// Name priority first, then directory order.
fn first_on_path(
    dirs: &[PathBuf],
    names: &[String],
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    names
        .iter()
        .flat_map(|name| dirs.iter().map(move |dir| dir.join(name)))
        .find(|candidate| is_file(candidate))
}

fn first_existing(paths: &[&str], is_file: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    paths
        .iter()
        .map(PathBuf::from)
        .find(|candidate| is_file(candidate))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    fn existing(files: &'static [&'static str]) -> impl Fn(&Path) -> bool {
        move |p| files.iter().any(|f| Path::new(f) == p)
    }

    #[test]
    fn finds_7z_before_7zz_on_path_order() {
        let is_file = existing(&["/usr/bin/7zz", "/opt/bin/7z"]);
        let tools = find_tools(&dirs(&["/usr/bin", "/opt/bin"]), false, &is_file);
        assert_eq!(tools.seven_zip, Some(PathBuf::from("/opt/bin/7z")));
        assert_eq!(tools.unrar, None);
    }

    #[test]
    fn windows_looks_in_program_files_7zip() {
        let is_file = existing(&[
            r"C:\Program Files (x86)\7-Zip\7z.exe",
            r"C:\Program Files\WinRAR\UnRAR.exe",
        ]);
        let tools = find_tools(&[], true, &is_file);
        assert_eq!(
            tools.seven_zip,
            Some(PathBuf::from(r"C:\Program Files (x86)\7-Zip\7z.exe"))
        );
        assert_eq!(
            tools.unrar,
            Some(PathBuf::from(r"C:\Program Files\WinRAR\UnRAR.exe"))
        );
        let is_file = existing(&[
            r"C:\Program Files\7-Zip\7z.exe",
            r"C:\Program Files (x86)\7-Zip\7z.exe",
        ]);
        assert_eq!(
            find_tools(&[], true, &is_file).seven_zip,
            Some(PathBuf::from(r"C:\Program Files\7-Zip\7z.exe"))
        );
    }

    #[test]
    fn linux_never_looks_at_windows_folders() {
        let is_file = existing(&[
            r"C:\Program Files\7-Zip\7z.exe",
            r"C:\Program Files\WinRAR\UnRAR.exe",
        ]);
        assert_eq!(find_tools(&[], false, &is_file), Tools::default());
    }

    #[test]
    fn unrar_free_is_never_accepted() {
        let is_file = existing(&["/usr/bin/unrar-free"]);
        let tools = find_tools(&dirs(&["/usr/bin"]), false, &is_file);
        assert_eq!(tools.unrar, None);
    }

    #[test]
    fn rar_uses_unrar_when_no_7zip() {
        let tools = Tools {
            seven_zip: None,
            unrar: Some(PathBuf::from("/usr/bin/unrar")),
        };
        let tool = tools.for_set(ArchiveKind::Rar).unwrap();
        assert_eq!(tool.kind, ToolKind::Unrar);
        let both = Tools {
            seven_zip: Some(PathBuf::from("/usr/bin/7z")),
            ..tools
        };
        assert_eq!(
            both.for_set(ArchiveKind::Rar).unwrap().kind,
            ToolKind::SevenZip
        );
    }

    #[test]
    fn zip_needs_7zip() {
        let tools = Tools {
            seven_zip: None,
            unrar: Some(PathBuf::from("/usr/bin/unrar")),
        };
        assert_eq!(tools.for_set(ArchiveKind::Zip), None);
        assert_eq!(tools.for_set(ArchiveKind::SevenZip), None);
    }

    #[test]
    fn rar_never_goes_to_7za_or_7zr() {
        for name in ["/usr/bin/7za", "/usr/bin/7zr"] {
            let only_small = Tools {
                seven_zip: Some(PathBuf::from(name)),
                unrar: None,
            };
            assert_eq!(only_small.for_set(ArchiveKind::Rar), None, "{name}");
            let with_unrar = Tools {
                unrar: Some(PathBuf::from("/usr/bin/unrar")),
                ..only_small
            };
            assert_eq!(
                with_unrar.for_set(ArchiveKind::Rar).unwrap().kind,
                ToolKind::Unrar,
                "{name}"
            );
        }
        let full = Tools {
            seven_zip: Some(PathBuf::from("/usr/bin/7zz")),
            unrar: None,
        };
        assert_eq!(
            full.for_set(ArchiveKind::Rar).unwrap().kind,
            ToolKind::SevenZip
        );
    }

    #[test]
    fn zip_never_goes_to_7zr_but_7za_reads_it() {
        let small = |name: &str| Tools {
            seven_zip: Some(PathBuf::from(name)),
            unrar: None,
        };
        assert_eq!(small("/usr/bin/7zr").for_set(ArchiveKind::Zip), None);
        assert!(small("/usr/bin/7za").for_set(ArchiveKind::Zip).is_some());
        assert!(
            small("/usr/bin/7zr")
                .for_set(ArchiveKind::SevenZip)
                .is_some()
        );
    }

    #[test]
    fn unrar_is_the_fallback_only_for_a_rar_set_run_by_7zip() {
        let tools = Tools {
            seven_zip: Some(PathBuf::from("/usr/bin/7z")),
            unrar: Some(PathBuf::from("/usr/bin/unrar")),
        };
        let seven = tools.for_set(ArchiveKind::Rar).unwrap();
        let fallback = tools.unrar_fallback(ArchiveKind::Rar, &seven).unwrap();
        assert_eq!(fallback.kind, ToolKind::Unrar);
        assert_eq!(tools.unrar_fallback(ArchiveKind::Zip, &seven), None);
        assert_eq!(tools.unrar_fallback(ArchiveKind::Rar, &fallback), None);
        let no_unrar = Tools {
            unrar: None,
            ..tools
        };
        assert_eq!(no_unrar.unrar_fallback(ArchiveKind::Rar, &seven), None);
    }
}
