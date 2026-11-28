//! Groups the pieces of a repack into the real files they belong to.
//!
//! A repack lists every archive piece as its own link, for example
//! `Game_--_fitgirl-repacks.site_--_.part01.rar`, `...part02.rar`. A person
//! thinks of those as one file called "Game", so [`group_files`] folds the
//! numbered pieces together and labels each group as main, optional or selective.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::links::{SITE_TAG, SITE_TAG_AT_START, release_name};

/// What role a file plays in a repack.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    /// The game itself (carries the site tag).
    Main,
    /// An optional extra such as a bonus or a language pack (`fg-optional-...`).
    Optional,
    /// A selective download chosen by the user (`fg-selective-...`).
    Selective,
    /// Anything else, such as a stray installer.
    Other,
}

/// One real file made of one or more archive pieces.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct FileGroup {
    /// Friendly name shown to the user.
    pub name: String,
    /// Role of the file in the repack.
    pub kind: FileKind,
    /// Indices into the input list, in piece order.
    pub members: Vec<usize>,
}

/// If `name` ends in `.partN.rar` (any case, `N` a positive number), returns
/// the text before `.part` and `N`.
///
/// Only ASCII is compared, and `str::get` refuses to cut inside a multi-byte
/// character, so names like `日本1.rar` are safe.
fn split_part(name: &str) -> Option<(&str, u64)> {
    let rar_start = name.len().checked_sub(".rar".len())?;
    if !name.get(rar_start..)?.eq_ignore_ascii_case(".rar") {
        return None;
    }
    let without_rar = &name[..rar_start];
    let before_digits = without_rar.trim_end_matches(|c: char| c.is_ascii_digit());
    let number: u64 = without_rar[before_digits.len()..]
        .parse()
        .ok()
        .filter(|n| *n > 0)?;
    let part_start = before_digits.len().checked_sub(".part".len())?;
    if !before_digits
        .get(part_start..)?
        .eq_ignore_ascii_case(".part")
    {
        return None;
    }
    Some((&before_digits[..part_start], number))
}

/// Names holding a path separator, or starting with `..`, are never merged with anything.
fn is_path_like(name: &str) -> bool {
    name.contains('/') || name.contains('\\') || name.starts_with("..")
}

/// True when the file name carries the site tag.
fn is_tagged(name: &str) -> bool {
    name.contains(SITE_TAG) || name.starts_with(SITE_TAG_AT_START)
}

/// Role of a file from its name: the site tag means main, then known prefixes.
fn kind_of(name: &str) -> FileKind {
    if is_tagged(name) {
        return FileKind::Main;
    }
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("fg-optional") {
        FileKind::Optional
    } else if lower.starts_with("fg-selective") {
        FileKind::Selective
    } else {
        FileKind::Other
    }
}

/// Friendly name: the release name for tagged files, else the stem. Whenever
/// no usable name exists the full file name is shown.
fn display_name(first_file: &str, stem: Option<&str>) -> String {
    let found = if is_tagged(first_file) {
        release_name(first_file)
    } else {
        stem.filter(|stem| !stem.is_empty()).map(str::to_string)
    };
    found.unwrap_or_else(|| first_file.to_string())
}

/// A group while it is being built: pieces are `(piece number, input index)`.
struct Building {
    name: String,
    kind: FileKind,
    pieces: Vec<(u64, usize)>,
}

/// Groups file names into real files, ordered by first appearance.
///
/// Pieces `X.part1.rar`, `X.part2.rar`, ... join one group (case-insensitive),
/// listed in piece order. Every other name stays in a group of its own.
pub fn group_files(names: &[&str]) -> Vec<FileGroup> {
    let mut building: Vec<Building> = Vec::new();
    // Lower-cased stem -> position in `building`.
    let mut by_stem: HashMap<String, usize> = HashMap::new();

    for (index, name) in names.iter().enumerate() {
        let part = if is_path_like(name) {
            None
        } else {
            split_part(name)
        };

        let Some((stem, number)) = part else {
            building.push(Building {
                name: display_name(name, None),
                kind: kind_of(name),
                pieces: vec![(0, index)],
            });
            continue;
        };

        let key = stem.to_lowercase();
        if let Some(&position) = by_stem.get(&key) {
            building[position].pieces.push((number, index));
        } else {
            by_stem.insert(key, building.len());
            building.push(Building {
                name: display_name(name, Some(stem)),
                kind: kind_of(name),
                pieces: vec![(number, index)],
            });
        }
    }

    building
        .into_iter()
        .map(|mut group| {
            group.pieces.sort_by_key(|(number, _)| *number);
            FileGroup {
                name: group.name,
                kind: group.kind,
                members: group.pieces.into_iter().map(|(_, index)| index).collect(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAG: &str = "_--_fitgirl-repacks.site_--_";

    fn names_of(groups: &[FileGroup]) -> Vec<&str> {
        groups.iter().map(|g| g.name.as_str()).collect()
    }

    #[test]
    fn tagged_parts_form_one_main_group() {
        let a = format!("Cyberpunk_2077_{TAG}.part01.rar");
        let b = format!("Cyberpunk_2077_{TAG}.part02.rar");
        let c = format!("Cyberpunk_2077_{TAG}.part03.rar");
        let groups = group_files(&[&a, &b, &c]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "Cyberpunk 2077");
        assert_eq!(groups[0].kind, FileKind::Main);
        assert_eq!(groups[0].members, vec![0, 1, 2]);
    }

    #[test]
    fn split_bin_groups_in_piece_order() {
        let groups = group_files(&[
            "fg-selective-english-vo.bin.part3.rar",
            "fg-selective-english-vo.bin.part1.rar",
            "fg-selective-english-vo.bin.part2.rar",
        ]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "fg-selective-english-vo.bin");
        assert_eq!(groups[0].kind, FileKind::Selective);
        assert_eq!(groups[0].members, vec![1, 2, 0]);
    }

    #[test]
    fn single_files_stay_alone() {
        let groups = group_files(&["fg-optional-credits.bin", "setup-FIXED.exe"]);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].kind, FileKind::Optional);
        assert_eq!(groups[1].kind, FileKind::Other);
        assert_eq!(
            names_of(&groups),
            ["fg-optional-credits.bin", "setup-FIXED.exe"]
        );
    }

    #[test]
    fn order_is_first_appearance() {
        let main1 = format!("Main_{TAG}.part01.rar");
        let main2 = format!("Main_{TAG}.part02.rar");
        let groups = group_files(&[
            "fg-optional-opt.bin",
            &main1,
            "fg-selective-sel.bin.part1.rar",
            &main2,
        ]);
        assert_eq!(
            names_of(&groups),
            ["fg-optional-opt.bin", "Main", "fg-selective-sel.bin"]
        );
        assert_eq!(groups[1].members, vec![1, 3]);
        let kinds: Vec<FileKind> = groups.iter().map(|g| g.kind).collect();
        assert_eq!(
            kinds,
            [FileKind::Optional, FileKind::Main, FileKind::Selective]
        );
    }

    #[test]
    fn part_suffix_is_case_insensitive() {
        let a = format!("G_{TAG}.PART1.RAR");
        let b = format!("G_{TAG}.part2.rar");
        let groups = group_files(&[&a, &b]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].members, vec![0, 1]);
    }

    #[test]
    fn bad_part_numbers_are_not_grouped() {
        let groups = group_files(&["g.part0.rar", "g.partx.rar", "g.part.rar"]);
        assert_eq!(groups.len(), 3);
        assert_eq!(
            names_of(&groups),
            ["g.part0.rar", "g.partx.rar", "g.part.rar"]
        );
    }

    #[test]
    fn path_like_names_never_merge() {
        let groups = group_files(&["a/b.part1.rar", "a/b.part2.rar"]);
        assert_eq!(groups.len(), 2);
        let groups = group_files(&["..b.part1.rar", "..b.part2.rar"]);
        assert_eq!(groups.len(), 2);
    }

    #[test]
    fn single_tagged_rar_is_main() {
        let name = format!("Phantom_Blade_Zero_CHANGED_SETUP_FILES_ONLY_{TAG}.rar");
        let groups = group_files(&[&name]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].kind, FileKind::Main);
        assert_eq!(
            groups[0].name,
            "Phantom Blade Zero CHANGED SETUP FILES ONLY"
        );
    }

    #[test]
    fn non_ascii_names_do_not_panic() {
        let groups = group_files(&["café2.rar", "日本1.rar", "日本.part1.rar", "日本.part2.rar"]);
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[2].name, "日本");
        assert_eq!(groups[2].members, vec![2, 3]);
        assert_eq!(groups[0].members, vec![0]);
        assert_eq!(groups[1].members, vec![1]);
    }

    #[test]
    fn tagged_name_without_a_release_is_still_main() {
        let name = format!("{TAG}.part01.rar");
        let groups = group_files(&[&name]);
        assert_eq!(groups[0].kind, FileKind::Main);
        assert_eq!(groups[0].name, name);
    }

    #[test]
    fn empty_stem_falls_back_to_the_file_name() {
        let groups = group_files(&[".part1.rar"]);
        assert_eq!(groups[0].name, ".part1.rar");
    }

    #[test]
    fn optional_pieces_group_and_prefix_ignores_case() {
        let groups = group_files(&[
            "fg-optional-x.bin.part2.rar",
            "fg-optional-x.bin.part1.rar",
            "FG-Optional-x.bin",
        ]);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].kind, FileKind::Optional);
        assert_eq!(groups[0].members, vec![1, 0]);
        assert_eq!(groups[1].kind, FileKind::Optional);
    }
}
