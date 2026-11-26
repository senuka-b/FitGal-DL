//! Grouping a game's file names into archive sets (multi-volume or single).
//! Pure: it looks at names only, case-insensitively.

use std::collections::BTreeMap;

/// The archive format of a set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    /// RAR, in any volume style.
    Rar,
    /// 7z, single or `.7z.001` volumes.
    SevenZip,
    /// A zip file.
    Zip,
}

/// One archive, possibly in several volumes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveSet {
    /// The format.
    pub kind: ArchiveKind,
    /// Name of the lowest present volume; the file the tool is pointed at.
    pub first: String,
    /// The volumes that are present, in volume order.
    pub files: Vec<String>,
    /// Volume numbers absent from `1..=max`.
    pub missing: Vec<u32>,
}

/// How volumes of one set are named; part of the grouping key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Style {
    RarParts,
    RarOld,
    SevenVolumes,
    SevenSingle,
    ZipSingle,
}

impl Style {
    fn kind(self) -> ArchiveKind {
        match self {
            Style::RarParts | Style::RarOld => ArchiveKind::Rar,
            Style::SevenVolumes | Style::SevenSingle => ArchiveKind::SevenZip,
            Style::ZipSingle => ArchiveKind::Zip,
        }
    }
}

/// Splits file names into archive sets, sorted by `first` (case-insensitive).
/// Non-archives and names with path separators or a leading `..` are ignored.
pub fn archive_sets(filenames: &[String]) -> Vec<ArchiveSet> {
    let mut groups: BTreeMap<(Style, String), Vec<(u32, &str)>> = BTreeMap::new();
    for name in filenames {
        if let Some((style, stem, volume)) = classify(name) {
            groups
                .entry((style, stem))
                .or_default()
                .push((volume, name));
        }
    }
    let mut sets: Vec<ArchiveSet> = groups
        .into_iter()
        .filter_map(|((style, _), volumes)| build_set(style, volumes))
        .collect();
    sets.sort_by_key(|set| set.first.to_lowercase());
    sets
}

fn build_set(style: Style, mut volumes: Vec<(u32, &str)>) -> Option<ArchiveSet> {
    volumes.sort();
    let max = volumes.last()?.0;
    let first = volumes.first()?.1.to_string();
    let missing = (1..=max)
        .filter(|n| !volumes.iter().any(|(v, _)| v == n))
        .collect();
    Some(ArchiveSet {
        kind: style.kind(),
        first,
        files: volumes.iter().map(|(_, n)| (*n).to_string()).collect(),
        missing,
    })
}

/// Returns (style, lowercase stem, volume number) for an archive file name.
fn classify(name: &str) -> Option<(Style, String, u32)> {
    if name.contains('/') || name.contains('\\') || name.starts_with("..") {
        return None;
    }
    let lower = name.to_lowercase();
    if let Some(stem) = lower.strip_suffix(".zip") {
        return Some((Style::ZipSingle, stem.to_string(), 1));
    }
    if let Some(stem) = lower.strip_suffix(".7z") {
        return Some((Style::SevenSingle, stem.to_string(), 1));
    }
    if let Some((stem, ext)) = lower.rsplit_once('.')
        && let Some(found) = classify_numbered(stem, ext)
    {
        return Some(found);
    }
    None
}

fn classify_numbered(stem: &str, ext: &str) -> Option<(Style, String, u32)> {
    if ext == "rar" {
        if let Some((base, digits)) = stem.rsplit_once(".part") {
            let n = number(digits)?;
            return (n >= 1).then(|| (Style::RarParts, base.to_string(), n));
        }
        return Some((Style::RarOld, stem.to_string(), 1));
    }
    if let Some(digits) = ext.strip_prefix('r')
        && digits.len() >= 2
    {
        // `.r00` is the second volume after the `.rar` itself.
        return Some((Style::RarOld, stem.to_string(), number(digits)? + 2));
    }
    if let Some(base) = stem.strip_suffix(".7z") {
        let n = number(ext)?;
        return (n >= 1).then(|| (Style::SevenVolumes, base.to_string(), n));
    }
    None
}

/// Parses all-digit text; `None` for empty, non-digit or overflowing text.
fn number(digits: &str) -> Option<u32> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn groups_part_rar_volumes() {
        let sets = archive_sets(&names(&["g.part02.rar", "g.part01.rar", "g.part03.rar"]));
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].kind, ArchiveKind::Rar);
        assert_eq!(sets[0].first, "g.part01.rar");
        assert_eq!(
            sets[0].files,
            names(&["g.part01.rar", "g.part02.rar", "g.part03.rar"])
        );
        assert!(sets[0].missing.is_empty());
    }

    #[test]
    fn reports_missing_middle_volume() {
        let sets = archive_sets(&names(&["g.part01.rar", "g.part03.rar"]));
        assert_eq!(sets[0].missing, vec![2]);
        assert_eq!(sets[0].files.len(), 2);
    }

    #[test]
    fn reports_missing_first_volume() {
        let sets = archive_sets(&names(&["g.part02.rar", "g.part03.rar"]));
        assert_eq!(sets[0].missing, vec![1]);
        assert_eq!(sets[0].first, "g.part02.rar");
    }

    #[test]
    fn handles_unpadded_and_three_digit_part_numbers() {
        let a = archive_sets(&names(&["g.part1.rar", "g.part2.rar", "g.part10.rar"]));
        assert_eq!(a[0].first, "g.part1.rar");
        assert_eq!(a[0].files.last().unwrap(), "g.part10.rar");
        assert_eq!(a[0].missing, vec![3, 4, 5, 6, 7, 8, 9]);
        let b = archive_sets(&names(&["g.part001.rar", "g.part002.rar"]));
        assert_eq!(b[0].first, "g.part001.rar");
        assert!(b[0].missing.is_empty());
    }

    #[test]
    fn groups_old_style_rar_and_r00() {
        let sets = archive_sets(&names(&["g.r01", "g.rar", "g.r00"]));
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].kind, ArchiveKind::Rar);
        assert_eq!(sets[0].first, "g.rar");
        assert_eq!(sets[0].files, names(&["g.rar", "g.r00", "g.r01"]));
        assert!(sets[0].missing.is_empty());
        let gap = archive_sets(&names(&["g.rar", "g.r01"]));
        assert_eq!(gap[0].missing, vec![2]);
    }

    #[test]
    fn groups_7z_numbered_volumes() {
        let sets = archive_sets(&names(&["g.7z.002", "g.7z.001"]));
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].kind, ArchiveKind::SevenZip);
        assert_eq!(sets[0].first, "g.7z.001");
        assert_eq!(sets[0].files, names(&["g.7z.001", "g.7z.002"]));
    }

    #[test]
    fn lone_zip_7z_and_rar_are_single_sets() {
        let sets = archive_sets(&names(&["a.zip", "b.7z", "c.rar"]));
        assert_eq!(sets.len(), 3);
        assert_eq!(sets[0].kind, ArchiveKind::Zip);
        assert_eq!(sets[1].kind, ArchiveKind::SevenZip);
        assert_eq!(sets[2].kind, ArchiveKind::Rar);
        assert!(
            sets.iter()
                .all(|s| s.files.len() == 1 && s.missing.is_empty())
        );
    }

    #[test]
    fn ignores_non_archives_and_optional_bins() {
        let sets = archive_sets(&names(&[
            "setup.exe",
            "fg-optional-music.bin",
            "readme.txt",
            "data.r",
        ]));
        assert!(sets.is_empty());
    }

    #[test]
    fn ignores_names_with_path_separators() {
        let sets = archive_sets(&names(&["../evil.zip", "a/b.zip", r"a\b.7z", "..x.rar"]));
        assert!(sets.is_empty());
    }

    #[test]
    fn matches_case_insensitively() {
        let sets = archive_sets(&names(&["G.PART1.RAR", "g.Part2.rar", "H.ZIP"]));
        assert_eq!(sets.len(), 2);
        assert_eq!(sets[0].first, "G.PART1.RAR");
        assert_eq!(sets[0].files.len(), 2);
        assert_eq!(sets[1].kind, ArchiveKind::Zip);
    }

    #[test]
    fn two_sets_in_one_game_sort_by_first_name() {
        let sets = archive_sets(&names(&[
            "b.part1.rar",
            "a.part2.rar",
            "a.part1.rar",
            "b.part2.rar",
        ]));
        assert_eq!(sets[0].first, "a.part1.rar");
        assert_eq!(sets[1].first, "b.part1.rar");
    }
}
