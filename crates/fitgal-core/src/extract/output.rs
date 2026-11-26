//! Reading what 7-Zip and unrar print: progress percentages, the unpacked
//! size from a listing, and the failure behind a non-zero exit.

use super::{ExtractFailure, ToolKind};

/// The first `NN%` (1 to 3 digits, at most 100) of the last progress redraw
/// in a chunk of tool output. Redraws are separated by `\r`, `\n` or `\b`;
/// only the first percentage of a redraw counts, because the file name that
/// follows it may hold a `%` of its own (`100% Orange Juice/x`).
pub fn parse_percent(chunk: &str) -> Option<u8> {
    chunk
        .split(['\r', '\n', '\u{8}'])
        .filter_map(first_percent)
        .next_back()
}

/// The first `NN%` in one redraw.
fn first_percent(segment: &str) -> Option<u8> {
    let bytes = segment.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b != b'%' {
            continue;
        }
        let mut start = i;
        while start > 0 && bytes[start - 1].is_ascii_digit() {
            start -= 1;
        }
        let digits = &segment[start..i];
        if digits.is_empty() || digits.len() > 3 {
            continue;
        }
        if let Ok(n) = digits.parse::<u16>()
            && n <= 100
        {
            return Some(n as u8);
        }
    }
    None
}

/// The distinct top-level names the entries of a `7z l -slt` listing unpack
/// to: the first path component of every `Path = ...` line after the last
/// line made only of dashes (the lines before it describe the archive
/// itself). `None` when the listing has no entries section or no entry.
pub fn parse_top_level_names(listing: &str) -> Option<Vec<String>> {
    let lines: Vec<&str> = listing.lines().collect();
    let divider = lines.iter().rposition(|l| {
        let t = l.trim();
        t.len() >= 10 && t.bytes().all(|b| b == b'-')
    })?;
    let mut names: Vec<String> = Vec::new();
    for line in &lines[divider + 1..] {
        let Some(path) = line.strip_prefix("Path = ") else {
            continue;
        };
        // 7-Zip lists with the separator of the OS it runs on; a backslash is
        // an ordinary file-name character elsewhere.
        let first = if cfg!(windows) {
            path.split(['/', '\\']).find(|part| !part.is_empty())
        } else {
            path.split('/').find(|part| !part.is_empty())
        }
        .unwrap_or("");
        if matches!(first, "" | "." | "..") {
            continue;
        }
        if !names.iter().any(|n| n == first) {
            names.push(first.to_string());
        }
    }
    (!names.is_empty()).then_some(names)
}

/// The total unpacked size from a `7z l -slt` listing: the sum of the
/// `Size = N` lines after the first line made only of dashes. `None` when
/// the listing has no entries section.
pub fn parse_unpacked_size(listing: &str) -> Option<u64> {
    let mut lines = listing.lines();
    let found = lines.any(|l| {
        let t = l.trim();
        t.len() >= 10 && t.bytes().all(|b| b == b'-')
    });
    if !found {
        return None;
    }
    let mut total = 0u64;
    for line in lines {
        if let Some(rest) = line.strip_prefix("Size = ") {
            total = total.saturating_add(rest.trim().parse::<u64>().unwrap_or(0));
        }
    }
    Some(total)
}

/// Decides whether a finished run failed. `None` means success.
pub fn classify(
    tool: ToolKind,
    exit_code: Option<i32>,
    output: &str,
    password_given: bool,
) -> Option<ExtractFailure> {
    let text = output.to_lowercase();
    let has = |needle: &str| text.contains(needle);
    let corrupt_text = has("crc failed") || has("data error") || has("headers error");

    match (tool, exit_code) {
        (_, Some(0)) => return None,
        (ToolKind::SevenZip, Some(1)) => {
            return corrupt_text.then_some(ExtractFailure::Corrupt);
        }
        _ => {}
    }

    let password_failure = if password_given {
        ExtractFailure::WrongPassword
    } else {
        ExtractFailure::NeedsPassword
    };

    if has("wrong password") || has("can not open encrypted archive") {
        return Some(password_failure);
    }
    if has("enter password") && exit_code == Some(255) {
        return Some(ExtractFailure::NeedsPassword);
    }
    if has("unexpected end of archive") || has("missing volume") || has("cannot find volume") {
        return Some(ExtractFailure::MissingParts);
    }
    if corrupt_text || has("is not archive") {
        return Some(ExtractFailure::Corrupt);
    }
    if has("there is not enough space") || has("no space left") || has("error_disk_full") {
        return Some(ExtractFailure::NotEnoughSpace);
    }
    if tool == ToolKind::Unrar {
        match exit_code {
            Some(3) => return Some(ExtractFailure::Corrupt),
            Some(5) => return Some(ExtractFailure::NotEnoughSpace),
            Some(11) => return Some(password_failure),
            _ => {}
        }
    }
    Some(ExtractFailure::Other)
}

/// A plain-words message for a failure. For `Other`, `Corrupt` and `Io` the
/// last lines of the tool output (`detail`) are appended.
pub fn failure_message(reason: ExtractFailure, detail: &str) -> String {
    let base = match reason {
        ExtractFailure::NoExtractor => {
            "No program to unpack this archive was found. Install 7-Zip."
        }
        ExtractFailure::NeedsPassword => "The archive is password protected. Enter the password.",
        ExtractFailure::WrongPassword => "The password did not fit. Try again.",
        ExtractFailure::MissingParts => "A part of the archive is missing or incomplete.",
        ExtractFailure::NotEnoughSpace => "There is not enough free space on the disk.",
        ExtractFailure::Corrupt => "The archive is damaged.",
        ExtractFailure::Io => "A file could not be read or written.",
        ExtractFailure::Other => "Unpacking failed.",
    };
    let wants_detail = matches!(
        reason,
        ExtractFailure::Other | ExtractFailure::Corrupt | ExtractFailure::Io
    );
    if wants_detail && !detail.trim().is_empty() {
        format!("{base} {}", detail.trim())
    } else {
        base.to_string()
    }
}

/// The last `count` non-empty lines of `output`, joined with newlines.
/// Carriage-return redraws count as line breaks.
pub fn last_lines(output: &str, count: usize) -> String {
    let lines: Vec<&str> = output
        .split(['\n', '\r'])
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let start = lines.len().saturating_sub(count);
    lines[start..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_cases() {
        assert_eq!(parse_percent("  0% 1 Open"), Some(0));
        assert_eq!(parse_percent("\r 42% 3 - src/a.bin"), Some(42));
        assert_eq!(parse_percent(" 5%\r 17%\r 99%"), Some(99));
        assert_eq!(parse_percent("Everything is Ok"), None);
        assert_eq!(parse_percent("150%"), None);
        // A `%` in a file name never replaces the real percentage.
        assert_eq!(parse_percent("\r 42% 3 - 100% Orange Juice/x"), Some(42));
        assert_eq!(
            parse_percent("\r  5% 1 - a\r 17% 2 - 99% Game/b.bin"),
            Some(17)
        );
        assert_eq!(parse_percent("\r 30% 1 - dir/100% x\n"), Some(30));
        assert_eq!(parse_percent("- 100% Orange Juice/x"), Some(100));
    }

    const LISTING: &str = "\
7-Zip 24.08 : Copyright (c) 1999-2024 Igor Pavlov

Listing archive: a.7z.001

--
Path = a.7z.001
Type = Split
Physical Size = 3147100
Volumes = 2

----------
Path = a.7z
Type = 7z
Physical Size = 3147100
Headers Size = 200

----------
Path = dir
Folder = +
Size = 0
Packed Size = 0

Path = dir/a.bin
Folder = -
Size = 3145728
Packed Size = 1000

Path = dir/b.bin
Folder = -
Size = 2097152
Packed Size = 2000
";

    #[test]
    fn unpacked_size_sums_entries() {
        assert_eq!(parse_unpacked_size(LISTING), Some(5_242_880));
    }

    #[test]
    fn unpacked_size_none_without_entries() {
        assert_eq!(parse_unpacked_size("Listing archive: x\nERROR"), None);
    }

    #[test]
    fn top_level_names_come_from_the_entries_only() {
        assert_eq!(
            parse_top_level_names(LISTING),
            Some(vec!["dir".to_string()])
        );
        let two =
            "Path = a.7z\n\n----------\nPath = Game/a.bin\n\nPath = setup.exe\n\nPath = Game\n";
        assert_eq!(
            parse_top_level_names(two),
            Some(vec!["Game".to_string(), "setup.exe".to_string()])
        );
        assert_eq!(parse_top_level_names("Listing archive: x\nERROR"), None);
        assert_eq!(parse_top_level_names("----------\n"), None);
    }

    #[test]
    fn classify_7z() {
        use ExtractFailure::*;
        use ToolKind::SevenZip as Z;
        assert_eq!(
            classify(Z, Some(2), "Unexpected end of archive", false),
            Some(MissingParts)
        );
        assert_eq!(
            classify(Z, Some(2), "Missing volume : a.7z.002", false),
            Some(MissingParts)
        );
        assert_eq!(
            classify(Z, Some(255), "Enter password:\nBreak signaled", false),
            Some(NeedsPassword)
        );
        assert_eq!(
            classify(Z, Some(2), "ERROR: Wrong password : x", true),
            Some(WrongPassword)
        );
        assert_eq!(
            classify(Z, Some(2), "ERROR: Wrong password : x", false),
            Some(NeedsPassword)
        );
        assert_eq!(
            classify(Z, Some(2), "ERROR: Data Error in 'x'", false),
            Some(Corrupt)
        );
        assert_eq!(classify(Z, Some(2), "CRC Failed : x", false), Some(Corrupt));
        assert_eq!(
            classify(Z, Some(2), "There is not enough space on the disk", false),
            Some(NotEnoughSpace)
        );
        assert_eq!(
            classify(Z, Some(1), "Warning: Some files were locked", false),
            None
        );
        assert_eq!(classify(Z, Some(1), "CRC Failed : x", false), Some(Corrupt));
        assert_eq!(classify(Z, Some(0), "Everything is Ok", false), None);
        assert_eq!(classify(Z, Some(2), "something odd", false), Some(Other));
    }

    #[test]
    fn classify_unrar() {
        use ExtractFailure::*;
        use ToolKind::Unrar as U;
        assert_eq!(classify(U, Some(0), "All OK", false), None);
        assert_eq!(classify(U, Some(3), "", false), Some(Corrupt));
        assert_eq!(classify(U, Some(5), "", false), Some(NotEnoughSpace));
        assert_eq!(classify(U, Some(11), "", false), Some(NeedsPassword));
        assert_eq!(classify(U, Some(11), "", true), Some(WrongPassword));
        assert_eq!(classify(U, Some(9), "boom", false), Some(Other));
    }

    #[test]
    fn last_lines_takes_tail() {
        assert_eq!(last_lines("a\n\nb\r\nc\nd\n", 3), "b\nc\nd");
        assert_eq!(last_lines("", 3), "");
    }

    #[test]
    fn messages() {
        assert_eq!(
            failure_message(ExtractFailure::Other, "boom"),
            "Unpacking failed. boom"
        );
        assert_eq!(
            failure_message(ExtractFailure::NeedsPassword, "boom"),
            "The archive is password protected. Enter the password."
        );
        assert_eq!(
            failure_message(ExtractFailure::Corrupt, ""),
            "The archive is damaged."
        );
    }
}
