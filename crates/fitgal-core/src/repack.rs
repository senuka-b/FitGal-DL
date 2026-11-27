//! Groups the pieces of a repack into the real files they belong to.
//!
//! A repack lists every archive piece as its own link, for example
//! `Game_--_fitgirl-repacks.site_--_.part01.rar`, `...part02.rar`. A person
//! thinks of those as one file called "Game", so [`group_files`] folds the
//! numbered pieces together and labels each group as main, optional or selective.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::links::release_name;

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
/// the text before it and `N`.
fn split_part(name: &str) -> Option<(&str, u64)> {
    let lower = name.to_ascii_lowercase();
    let without_rar = lower.strip_suffix(".rar")?;
    let digits_start = without_rar.rfind(|c: char| !c.is_ascii_digit())? + 1;
    let digits = &without_rar[digits_start..];
    let stem_lower = without_rar[..digits_start].strip_suffix(".part")?;
    let number: u64 = digits.parse().ok().filter(|n| *n > 0)?;
    // Lower-casing ASCII keeps byte lengths, so the same cut fits the original.
    Some((&name[..stem_lower.len()], number))
}

/// Names holding a path separator are never merged with anything.
fn is_path_like(name: &str) -> bool {
    name.contains('/') || name.contains('\\')
}

/// Role of a file from its name: the site tag means main, then known prefixes.
fn kind_of(name: &str) -> FileKind {
    if release_name(name).is_some() {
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

/// Groups file names into real files, ordered by first appearance.
///
/// Pieces `X.part1.rar`, `X.part2.rar`, ... join one group (case-insensitive),
/// listed in piece order. Every other name stays in a group of its own.
pub fn group_files(names: &[&str]) -> Vec<FileGroup> {
    let mut groups: Vec<FileGroup> = Vec::new();
    // Lower-cased stem -> position in `groups`.
    let mut by_stem: HashMap<String, usize> = HashMap::new();
    // Piece numbers per group, parallel to `groups`, used to sort members.
    let mut piece_numbers: Vec<Vec<u64>> = Vec::new();

    for (index, name) in names.iter().enumerate() {
        let part = if is_path_like(name) {
            None
        } else {
            split_part(name)
        };

        let Some((stem, number)) = part else {
            let display = release_name(name).unwrap_or_else(|| (*name).to_string());
            groups.push(FileGroup {
                name: display,
                kind: kind_of(name),
                members: vec![index],
            });
            piece_numbers.push(vec![0]);
            continue;
        };

        let key = stem.to_ascii_lowercase();
        if let Some(&position) = by_stem.get(&key) {
            groups[position].members.push(index);
            piece_numbers[position].push(number);
        } else {
            by_stem.insert(key, groups.len());
            let display = release_name(name).unwrap_or_else(|| stem.to_string());
            groups.push(FileGroup {
                name: display,
                kind: kind_of(name),
                members: vec![index],
            });
            piece_numbers.push(vec![number]);
        }
    }

    for (group, numbers) in groups.iter_mut().zip(&piece_numbers) {
        let mut pieces: Vec<(u64, usize)> = numbers
            .iter()
            .copied()
            .zip(group.members.iter().copied())
            .collect();
        pieces.sort_by_key(|(number, _)| *number);
        group.members = pieces.into_iter().map(|(_, index)| index).collect();
    }
    groups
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
}
