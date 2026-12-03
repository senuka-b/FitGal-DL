//! Gives the programs the app starts the user's own environment, not the
//! AppImage's.
//!
//! An AppImage starts the app with variables that point inside its mounted
//! image (`APPDIR`): `LD_LIBRARY_PATH` lists the image's bundled libraries,
//! `GIO_MODULE_DIR` its GLib modules, `PYTHONHOME` a Python that is not there,
//! and so on. The app needs them; the programs it starts (the browser, 7-Zip,
//! unrar, Wine, Proton) do not. A browser that inherits them loads the image's
//! old libraries instead of its own and dies before it opens a window.
//!
//! Outside an AppImage `APPDIR` is not set and nothing changes.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// One change that turns this process's environment back into the user's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvChange {
    /// Give the variable this value.
    Set(OsString, OsString),
    /// Remove the variable.
    Remove(OsString),
}

/// The changes a child process needs so it sees the user's environment.
/// Empty outside an AppImage.
pub fn host_env_changes() -> Vec<EnvChange> {
    match std::env::var_os("APPDIR") {
        Some(appdir) if !appdir.is_empty() => changes_for(std::env::vars_os(), Path::new(&appdir)),
        _ => Vec::new(),
    }
}

/// Applies [`host_env_changes`] to a command before it is started. A tokio
/// command passes `command.as_std_mut()`. Variables the caller sets afterwards
/// still win.
pub fn use_host_env(command: &mut std::process::Command) {
    for change in host_env_changes() {
        match change {
            EnvChange::Set(key, value) => command.env(key, value),
            EnvChange::Remove(key) => command.env_remove(key),
        };
    }
}

/// The changes for `vars` when the image is mounted at `appdir`.
///
/// A variable is touched only if one of its entries lies inside the image.
/// Those entries go and the user's own entries stay, in order; a variable
/// left with nothing is removed. Empty entries (from a trailing `:`) go too,
/// since an empty search-path entry means "the current folder".
fn changes_for(vars: impl Iterator<Item = (OsString, OsString)>, appdir: &Path) -> Vec<EnvChange> {
    let mut changes: Vec<EnvChange> = Vec::new();
    for (key, value) in vars {
        let entries: Vec<PathBuf> = std::env::split_paths(&value).collect();
        if !entries.iter().any(|entry| entry.starts_with(appdir)) {
            continue;
        }
        let kept: Vec<PathBuf> = entries
            .into_iter()
            .filter(|entry| !entry.as_os_str().is_empty() && !entry.starts_with(appdir))
            .collect();
        let change: EnvChange = match std::env::join_paths(kept) {
            Ok(joined) if !joined.is_empty() => EnvChange::Set(key, joined),
            _ => EnvChange::Remove(key),
        };
        changes.push(change);
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    const APPDIR: &str = "/tmp/.mount_FitGal";

    fn vars(pairs: &[(&str, &str)]) -> impl Iterator<Item = (OsString, OsString)> {
        pairs
            .iter()
            .map(|(key, value)| (OsString::from(key), OsString::from(value)))
            .collect::<Vec<_>>()
            .into_iter()
    }

    fn changes(pairs: &[(&str, &str)]) -> Vec<EnvChange> {
        changes_for(vars(pairs), Path::new(APPDIR))
    }

    fn set(key: &str, value: &str) -> EnvChange {
        EnvChange::Set(key.into(), value.into())
    }

    fn remove(key: &str) -> EnvChange {
        EnvChange::Remove(key.into())
    }

    #[test]
    fn a_library_path_made_only_of_image_folders_is_removed() {
        let value = format!("{APPDIR}/usr/lib/:{APPDIR}/usr/lib64/:{APPDIR}/lib/:");
        assert_eq!(
            changes(&[("LD_LIBRARY_PATH", &value)]),
            vec![remove("LD_LIBRARY_PATH")]
        );
    }

    #[test]
    fn a_search_path_keeps_the_users_own_folders_in_order() {
        let value = format!("{APPDIR}/usr/bin/:{APPDIR}/bin/:/usr/local/bin:/usr/bin");
        assert_eq!(
            changes(&[("PATH", &value)]),
            vec![set("PATH", "/usr/local/bin:/usr/bin")]
        );
    }

    #[test]
    fn a_single_file_inside_the_image_is_removed() {
        let value = format!("{APPDIR}//usr/lib/gdk-pixbuf-2.0/2.10.0/loaders.cache");
        assert_eq!(
            changes(&[("GDK_PIXBUF_MODULE_FILE", &value)]),
            vec![remove("GDK_PIXBUF_MODULE_FILE")]
        );
    }

    #[test]
    fn variables_that_do_not_point_into_the_image_are_left_alone() {
        assert_eq!(
            changes(&[("HOME", "/home/me"), ("GTK_THEME", "Adwaita:dark")]),
            Vec::new()
        );
    }

    #[test]
    fn a_folder_that_only_shares_the_images_name_prefix_is_kept() {
        let value = format!("{APPDIR}/usr/share:{APPDIR}Other/share:/usr/share");
        assert_eq!(
            changes(&[("XDG_DATA_DIRS", &value)]),
            vec![set(
                "XDG_DATA_DIRS",
                &format!("{APPDIR}Other/share:/usr/share")
            )]
        );
    }
}
