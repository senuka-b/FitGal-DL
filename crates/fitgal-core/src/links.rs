//! Parsing and validating pasted `fuckingfast.co` links.
//!
//! A link looks like `https://fuckingfast.co/<id>#<filename>`. The id is the
//! single path segment; the filename is the URL fragment, percent-decoded and
//! made safe to use as a file name on Windows and Linux.

use std::collections::HashSet;

use percent_encoding::percent_decode_str;
use serde::Serialize;
use url::Url;

use crate::error::LinkError;

/// A link that passed every check: the right host, a file id and a filename.
///
/// The fields are private so a `ParsedLink` can only be made by [`parse_link`],
/// which means every value of this type is known to be valid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedLink {
    url: Url,
    file_id: String,
    filename: String,
}

impl ParsedLink {
    /// The full link as parsed (including the `#filename` fragment).
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// The file id, e.g. `abc123def456`. Used to build `/f/<id>/go`.
    pub fn file_id(&self) -> &str {
        &self.file_id
    }

    /// The cleaned filename, safe to create on disk.
    pub fn filename(&self) -> &str {
        &self.filename
    }
}

/// Characters Windows forbids in file names. Control characters are handled separately.
const ILLEGAL_FILENAME_CHARS: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// Parses one pasted line into a [`ParsedLink`], or says why it can't.
///
/// Leading/trailing whitespace and one leading `- ` bullet are ignored.
pub fn parse_link(raw: &str) -> Result<ParsedLink, LinkError> {
    let text: &str = strip_bullet(raw.trim());
    if text.is_empty() {
        return Err(LinkError::Empty);
    }

    let url: Url = Url::parse(text)?;
    if url.scheme() != "https" {
        return Err(LinkError::NotHttps(url.scheme().to_string()));
    }
    check_host(&url)?;
    let file_id: String = file_id_from(&url)?;
    let filename: String = filename_from(&url)?;

    Ok(ParsedLink {
        url,
        file_id,
        filename,
    })
}

/// Removes one leading `- ` (a Markdown bullet) and the spaces after it.
pub(crate) fn strip_bullet(text: &str) -> &str {
    match text.strip_prefix("- ") {
        Some(rest) => rest.trim_start(),
        None => text,
    }
}

/// Accepts only the hosts in [`crate::trust::LINK_HOSTS`]; anything else, including
/// the download host, is a wrong host.
fn check_host(url: &Url) -> Result<(), LinkError> {
    let host: &str = url.host_str().unwrap_or("");
    if crate::trust::LINK_HOSTS.contains(&host) {
        Ok(())
    } else {
        Err(LinkError::WrongHost(host.to_string()))
    }
}

/// True for an `https` URL whose host is one of [`crate::trust::LINK_HOSTS`].
pub(crate) fn is_link_host_url(text: &str) -> bool {
    match Url::parse(text) {
        Ok(url) => {
            url.scheme() == "https"
                && crate::trust::LINK_HOSTS.contains(&url.host_str().unwrap_or(""))
        }
        Err(_) => false,
    }
}

/// The file id is the one and only non-empty path segment, letters and digits only.
///
/// Empty segments are dropped, so a trailing slash (`/abc/`) still works.
fn file_id_from(url: &Url) -> Result<String, LinkError> {
    let bad = || LinkError::BadFileId(url.path().to_string());

    let segments: Vec<&str> = match url.path_segments() {
        Some(parts) => parts.filter(|part| !part.is_empty()).collect(),
        None => return Err(bad()),
    };
    let [id] = segments.as_slice() else {
        return Err(bad());
    };
    if id.chars().all(|c| c.is_ascii_alphanumeric()) {
        Ok(id.to_string())
    } else {
        Err(bad())
    }
}

/// The filename is the percent-decoded fragment, cleaned by [`sanitize_filename`].
fn filename_from(url: &Url) -> Result<String, LinkError> {
    let fragment: &str = url.fragment().unwrap_or("");
    let decoded = percent_decode_str(fragment).decode_utf8_lossy();
    let clean: String = sanitize_filename(&decoded);
    if clean.is_empty() {
        Err(LinkError::MissingFilename)
    } else {
        Ok(clean)
    }
}

/// Replaces characters Windows forbids with `_` and trims trailing dots and spaces
/// (Windows silently drops them, and a name of only dots would mean "this folder").
fn sanitize_filename(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|c| {
            if ILLEGAL_FILENAME_CHARS.contains(&c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    replaced.trim_end_matches(['.', ' ']).to_string()
}

/// The result of parsing a pasted batch: one row per candidate link, in paste
/// order, and a game name worth offering to the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParsedBatch {
    /// One row for every candidate found in the text.
    pub rows: Vec<BatchRow>,
    /// A name taken from the first accepted file, if there is one.
    pub suggested_name: Option<String>,
}

/// What became of one candidate link in a pasted batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BatchRow {
    /// A valid link that can be added.
    Accepted {
        /// The candidate as found (trimmed, bullet removed).
        raw: String,
        /// The link's file id.
        file_id: String,
        /// The cleaned filename.
        filename: String,
    },
    /// A candidate that cannot be added, with the reason.
    Rejected {
        /// The candidate as found (trimmed, bullet removed).
        raw: String,
        /// The machine-readable reason.
        reason: RejectReason,
        /// The reason in words, for showing to the user.
        message: String,
    },
}

/// Why a candidate in a batch was not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectReason {
    /// Not a URL, or not an `https` one.
    InvalidUrl,
    /// A host other than `fuckingfast.co` or `www.fuckingfast.co`.
    WrongHost,
    /// The path is not a single alphanumeric file id.
    BadFileId,
    /// The link has no filename after `#`.
    NoFilename,
    /// The same file id appeared earlier in this batch.
    Duplicate,
    /// The file id is already in the queue.
    AlreadyInQueue,
}

/// Turns pasted text into one row per candidate link.
///
/// If the text contains `href=` it is treated as HTML and only the `href`
/// values are candidates; otherwise every non-blank line is one. A link whose
/// file id is in `known_ids` is `AlreadyInQueue`; a second copy of an id seen
/// earlier in the same batch is `Duplicate`.
pub fn parse_batch(text: &str, known_ids: &HashSet<String>) -> ParsedBatch {
    let mut rows: Vec<BatchRow> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for raw in candidates(text) {
        rows.extend(row_for(raw, known_ids, &mut seen));
    }

    let accepted: Vec<&str> = rows
        .iter()
        .filter_map(|row| match row {
            BatchRow::Accepted { filename, .. } => Some(filename.as_str()),
            BatchRow::Rejected { .. } => None,
        })
        .collect();
    let suggested_name: Option<String> = batch_release(accepted.iter().copied())
        .or_else(|| accepted.iter().find_map(|name| suggest_name(name)));

    ParsedBatch {
        rows,
        suggested_name,
    }
}

/// Judges one candidate. Returns `None` for an empty one, which is not a row.
fn row_for(
    raw: String,
    known_ids: &HashSet<String>,
    seen: &mut HashSet<String>,
) -> Option<BatchRow> {
    let link: ParsedLink = match parse_link(&raw) {
        Ok(link) => link,
        Err(LinkError::Empty) => return None,
        Err(error) => {
            let reason: RejectReason = reason_for(&error);
            return Some(rejected(raw, reason, error.to_string()));
        }
    };

    let file_id: &str = link.file_id();
    if known_ids.contains(file_id) {
        let message: String = "this file is already in the queue".to_string();
        return Some(rejected(raw, RejectReason::AlreadyInQueue, message));
    }
    if !seen.insert(file_id.to_string()) {
        let message: String = "this link appears more than once in the paste".to_string();
        return Some(rejected(raw, RejectReason::Duplicate, message));
    }
    Some(BatchRow::Accepted {
        raw,
        file_id: file_id.to_string(),
        filename: link.filename().to_string(),
    })
}

fn rejected(raw: String, reason: RejectReason, message: String) -> BatchRow {
    BatchRow::Rejected {
        raw,
        reason,
        message,
    }
}

/// Maps a link error to the reason shown in a batch row.
///
/// `Empty` never reaches here: empty candidates are skipped before this point.
fn reason_for(error: &LinkError) -> RejectReason {
    match error {
        LinkError::Empty | LinkError::InvalidUrl(_) | LinkError::NotHttps(_) => {
            RejectReason::InvalidUrl
        }
        LinkError::WrongHost(_) => RejectReason::WrongHost,
        LinkError::BadFileId(_) => RejectReason::BadFileId,
        LinkError::MissingFilename => RejectReason::NoFilename,
    }
}

/// Finds the candidate links in pasted text: `href` values for HTML, lines otherwise.
///
/// Each candidate is trimmed and has one leading `- ` bullet removed. A line
/// holding several links (`…#a.exehttps://…`, or links separated by spaces) is
/// cut apart at each `http://` or `https://` that is not at its start.
fn candidates(text: &str) -> Vec<String> {
    let pieces: Vec<String> = if text.to_ascii_lowercase().contains("href=") {
        href_values(text)
    } else {
        text.lines()
            .flat_map(|line| split_glued_links(strip_bullet(line.trim())))
            .collect()
    };
    pieces
        .iter()
        .map(|piece| strip_bullet(piece.trim()).to_string())
        .collect()
}

/// Cuts `word` before every `http://` or `https://` after its first character.
fn split_glued_links(word: &str) -> Vec<String> {
    let lowered: String = word.to_ascii_lowercase();
    let mut starts: Vec<usize> = vec![0];
    for (index, _) in lowered.match_indices("http") {
        let rest: &str = &lowered[index..];
        if index > 0 && (rest.starts_with("https://") || rest.starts_with("http://")) {
            starts.push(index);
        }
    }
    starts.push(word.len());
    starts
        .windows(2)
        .map(|pair| word[pair[0]..pair[1]].to_string())
        .collect()
}

/// Every `href=` value in the text, with `&amp;` decoded.
///
/// A value is quoted (`"` or `'`, up to the matching quote) or bare (up to
/// whitespace or `>`). The search ignores case. Lowercasing ASCII keeps every
/// byte offset the same, so positions found in the copy index the original.
pub(crate) fn href_values(text: &str) -> Vec<String> {
    const MARKER: &str = "href=";
    let lowered: String = text.to_ascii_lowercase();
    let mut values: Vec<String> = Vec::new();
    let mut from: usize = 0;

    while let Some(offset) = lowered[from..].find(MARKER) {
        let start: usize = from + offset + MARKER.len();
        let (value, end) = href_value_at(text, start);
        values.push(value.replace("&amp;", "&"));
        from = end.max(start);
    }
    values
}

/// Reads the value that begins at `start`; returns it and where it ends.
fn href_value_at(text: &str, start: usize) -> (&str, usize) {
    let rest: &str = &text[start..];
    match rest.chars().next() {
        Some(quote @ ('"' | '\'')) => {
            let inner: &str = &rest[1..];
            let length: usize = inner.find(quote).unwrap_or(inner.len());
            (&inner[..length], start + 1 + length)
        }
        _ => {
            let length: usize = rest
                .find(|c: char| c.is_whitespace() || c == '>')
                .unwrap_or(rest.len());
            (&rest[..length], start + length)
        }
    }
}

/// The tag the site puts between a game name and `.partNN.rar`.
const SITE_TAG: &str = "_--_fitgirl-repacks.site_--_";

/// The same tag when it opens the file name, so it has no leading `_`.
const SITE_TAG_AT_START: &str = "fitgirl-repacks.site_--_";

/// The game name from a file that carries the site tag, or `None` for any other file.
///
/// Untagged files (`setup-FIXED.exe`, `fg-optional-*.bin`) do not name the
/// release. Tagged ones give the same text as [`suggest_name`].
pub fn release_name(filename: &str) -> Option<String> {
    if filename.contains(SITE_TAG) || filename.starts_with(SITE_TAG_AT_START) {
        suggest_name(filename)
    } else {
        None
    }
}

/// The first release name among `filenames`, in the order given.
pub fn batch_release<'a>(filenames: impl IntoIterator<Item = &'a str>) -> Option<String> {
    filenames.into_iter().find_map(release_name)
}

/// The part of a file name before the site tag and `.partNN.rar`, as a game name.
///
/// `Elden_Ring_--_fitgirl-repacks.site_--_.part01.rar` gives `Elden Ring`.
/// Returns `None` when nothing is left.
pub fn suggest_name(filename: &str) -> Option<String> {
    let without_rar: &str = strip_suffix_ignoring_case(filename, ".rar");
    let without_part: &str = strip_part_number(without_rar);
    let without_tag: String = without_part.replace(SITE_TAG, "");
    let without_start_tag: &str = without_tag
        .strip_prefix(SITE_TAG_AT_START)
        .unwrap_or(&without_tag);

    let spaced: String = without_start_tag.replace('_', " ");
    let name: &str = spaced.trim_end_matches(['.', ' ']).trim_start();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// Removes `suffix` from the end of `text`, ignoring ASCII case, if it is there.
fn strip_suffix_ignoring_case<'a>(text: &'a str, suffix: &str) -> &'a str {
    let Some(cut) = text.len().checked_sub(suffix.len()) else {
        return text;
    };
    if text.is_char_boundary(cut) && text[cut..].eq_ignore_ascii_case(suffix) {
        &text[..cut]
    } else {
        text
    }
}

/// Removes a trailing `.part<digits>` (any case), if the name ends with one.
fn strip_part_number(text: &str) -> &str {
    let lowered: String = text.to_ascii_lowercase();
    let Some(dot) = lowered.rfind(".part") else {
        return text;
    };
    let digits: &str = &lowered[dot + ".part".len()..];
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        &text[..dot]
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(raw: &str) -> ParsedLink {
        match parse_link(raw) {
            Ok(link) => link,
            Err(e) => panic!("expected {raw} to parse, got {e:?}"),
        }
    }

    #[test]
    fn accepts_plain_co_link() {
        let link = ok("https://fuckingfast.co/abc123def456#Game.part01.rar");
        assert_eq!(link.file_id(), "abc123def456");
        assert_eq!(link.filename(), "Game.part01.rar");
    }

    #[test]
    fn accepts_www_link() {
        let link = ok("https://www.fuckingfast.co/abc123def456#a.rar");
        assert_eq!(link.file_id(), "abc123def456");
    }

    #[test]
    fn accepts_uppercase_host() {
        let link = ok("https://FuckingFast.CO/abc123def456#a.rar");
        assert_eq!(link.file_id(), "abc123def456");
    }

    #[test]
    fn rejects_dot_com_host() {
        assert_eq!(
            parse_link("https://fuckingfast.com/abc123def456#a.rar"),
            Err(LinkError::WrongHost("fuckingfast.com".to_string()))
        );
    }

    #[test]
    fn rejects_other_host() {
        assert!(matches!(
            parse_link("https://example.org/abc123def456#a.rar"),
            Err(LinkError::WrongHost(_))
        ));
    }

    #[test]
    fn rejects_lookalike_subdomain() {
        assert!(matches!(
            parse_link("https://fuckingfast.co.evil.net/abc123def456#a.rar"),
            Err(LinkError::WrongHost(_))
        ));
    }

    #[test]
    fn the_download_host_cannot_be_pasted() {
        assert_eq!(
            parse_link("https://dl.fuckingfast.co/abc#f.rar"),
            Err(LinkError::WrongHost("dl.fuckingfast.co".to_string()))
        );
    }

    #[test]
    fn look_alike_link_hosts_are_wrong_host() {
        for link in [
            "https://fuckingfast.co.evil.com/a#x",
            "https://evilfuckingfast.co/a#x",
            "https://fuckingfast.co./a#x",
        ] {
            assert!(matches!(parse_link(link), Err(LinkError::WrongHost(_))));
        }
    }

    #[test]
    fn a_batch_row_for_the_download_host_is_wrong_host() {
        let batch = parse_batch("https://dl.fuckingfast.co/a#x", &no_known_ids());
        assert_eq!(batch.rows.len(), 1);
        let (_, reason, message) = rejection(&batch.rows[0]);
        assert_eq!(reason, RejectReason::WrongHost);
        assert!(message.contains("dl.fuckingfast.co"));
        assert!(!message.contains("/a"));
    }

    #[test]
    fn rejects_http_scheme() {
        assert_eq!(
            parse_link("http://fuckingfast.co/abc123def456#a.rar"),
            Err(LinkError::NotHttps("http".to_string()))
        );
    }

    #[test]
    fn ignores_trailing_slash() {
        assert_eq!(
            ok("https://fuckingfast.co/abc123def456/#a.rar").file_id(),
            "abc123def456"
        );
    }

    #[test]
    fn ignores_query_string() {
        assert_eq!(
            ok("https://fuckingfast.co/abc123def456?ref=x#a.rar").file_id(),
            "abc123def456"
        );
    }

    #[test]
    fn rejects_extra_path_segments() {
        assert!(matches!(
            parse_link("https://fuckingfast.co/f/abc123def456/go#a.rar"),
            Err(LinkError::BadFileId(_))
        ));
    }

    #[test]
    fn rejects_missing_path() {
        assert!(matches!(
            parse_link("https://fuckingfast.co/#a.rar"),
            Err(LinkError::BadFileId(_))
        ));
    }

    #[test]
    fn rejects_missing_fragment() {
        assert_eq!(
            parse_link("https://fuckingfast.co/abc123def456"),
            Err(LinkError::MissingFilename)
        );
    }

    #[test]
    fn rejects_empty_fragment() {
        assert_eq!(
            parse_link("https://fuckingfast.co/abc123def456#"),
            Err(LinkError::MissingFilename)
        );
    }

    #[test]
    fn percent_decodes_filename() {
        let link = ok("https://fuckingfast.co/abc123def456#My%20Game%20%5BFitGirl%5D.part01.rar");
        assert_eq!(link.filename(), "My Game [FitGirl].part01.rar");
    }

    #[test]
    fn replaces_windows_illegal_characters() {
        let link =
            ok("https://fuckingfast.co/abc123def456#a%3Cb%3Ec%3Ad%22e%2Ff%5Cg%7Ch%3Fi%2Aj%01k.rar");
        assert_eq!(link.filename(), "a_b_c_d_e_f_g_h_i_j_k.rar");
    }

    #[test]
    fn rejects_filename_that_is_only_dots_or_spaces() {
        for fragment in ["..", ".", "%20%20"] {
            let raw = format!("https://fuckingfast.co/abc123def456#{fragment}");
            assert_eq!(parse_link(&raw), Err(LinkError::MissingFilename), "{raw}");
        }
    }

    #[test]
    fn trims_trailing_dots_and_spaces_from_filename() {
        let link = ok("https://fuckingfast.co/abc123def456#name.rar.%20");
        assert_eq!(link.filename(), "name.rar");
    }

    #[test]
    fn strips_bullet_prefix_and_whitespace() {
        let link = ok("  - https://fuckingfast.co/abc123def456#a.rar\r\n");
        assert_eq!(link.file_id(), "abc123def456");
    }

    #[test]
    fn rejects_empty_input() {
        assert_eq!(parse_link("   "), Err(LinkError::Empty));
    }

    #[test]
    fn rejects_text_that_is_not_a_url() {
        assert!(matches!(parse_link("hello"), Err(LinkError::InvalidUrl(_))));
    }

    const ABC: &str = "https://fuckingfast.co/abc#a.rar";

    fn no_known_ids() -> HashSet<String> {
        HashSet::new()
    }

    fn accepted(row: &BatchRow) -> (&str, &str, &str) {
        match row {
            BatchRow::Accepted {
                raw,
                file_id,
                filename,
            } => (raw, file_id, filename),
            other => panic!("expected an accepted row, got {other:?}"),
        }
    }

    fn rejection(row: &BatchRow) -> (&str, RejectReason, &str) {
        match row {
            BatchRow::Rejected {
                raw,
                reason,
                message,
            } => (raw, *reason, message),
            other => panic!("expected a rejected row, got {other:?}"),
        }
    }

    #[test]
    fn lines_with_bullets_and_blanks_become_rows_in_order() {
        let text = "- https://fuckingfast.co/a1#one.rar\n\n  https://fuckingfast.co/b2#two.rar  \n\n- https://fuckingfast.co/c3#three.rar\n";
        let batch = parse_batch(text, &no_known_ids());
        assert_eq!(batch.rows.len(), 3);
        assert_eq!(
            accepted(&batch.rows[0]),
            ("https://fuckingfast.co/a1#one.rar", "a1", "one.rar")
        );
        assert_eq!(
            accepted(&batch.rows[1]),
            ("https://fuckingfast.co/b2#two.rar", "b2", "two.rar")
        );
        assert_eq!(accepted(&batch.rows[2]).1, "c3");
    }

    #[test]
    fn html_takes_links_from_href_attributes_only() {
        let text = concat!(
            r#"<a href="https://fuckingfast.co/abc#a.rar">https://fuckingfast.co/zzz#ignored.rar</a>"#,
            "\n",
            r#"<a class="x" href='https://fuckingfast.co/def#b.rar'>text</a>"#,
            "\n",
            "<a href=https://fuckingfast.co/ghi#c.rar>text</a>",
        );
        let batch = parse_batch(text, &no_known_ids());
        let ids: Vec<&str> = batch.rows.iter().map(|row| accepted(row).1).collect();
        assert_eq!(ids, ["abc", "def", "ghi"]);
    }

    #[test]
    fn html_entities_amp_are_decoded_in_hrefs() {
        let text = r#"<a href="https://fuckingfast.co/abc#Tom_&amp;_Jerry.rar">x</a>"#;
        let batch = parse_batch(text, &no_known_ids());
        assert_eq!(accepted(&batch.rows[0]).2, "Tom_&_Jerry.rar");
    }

    #[test]
    fn href_detection_ignores_case() {
        let text = r#"<A HREF="https://fuckingfast.co/abc#a.rar">x</A>"#;
        let batch = parse_batch(text, &no_known_ids());
        assert_eq!(batch.rows.len(), 1);
        assert_eq!(accepted(&batch.rows[0]).1, "abc");
    }

    #[test]
    fn the_same_link_twice_is_flagged_duplicate() {
        let text = format!(r#"<a href="{ABC}">{ABC}</a> <a href="{ABC}">{ABC}</a>"#);
        let batch = parse_batch(&text, &no_known_ids());
        assert_eq!(batch.rows.len(), 2);
        assert_eq!(accepted(&batch.rows[0]).1, "abc");
        assert_eq!(rejection(&batch.rows[1]).1, RejectReason::Duplicate);
    }

    #[test]
    fn links_already_in_the_queue_are_flagged() {
        let known: HashSet<String> = HashSet::from(["abc".to_string()]);
        let batch = parse_batch(ABC, &known);
        assert_eq!(rejection(&batch.rows[0]).1, RejectReason::AlreadyInQueue);
    }

    #[test]
    fn bad_links_are_rejected_with_a_reason() {
        let cases = [
            ("not a url", RejectReason::InvalidUrl),
            ("http://fuckingfast.co/a#x", RejectReason::InvalidUrl),
            ("https://fuckingfast.com/a#x", RejectReason::WrongHost),
            ("https://fuckingfast.co/a/b#x", RejectReason::BadFileId),
            ("https://fuckingfast.co/abc", RejectReason::NoFilename),
        ];
        for (raw, expected) in cases {
            let batch = parse_batch(raw, &no_known_ids());
            let (shown, reason, message) = rejection(&batch.rows[0]);
            assert_eq!(shown, raw);
            assert_eq!(reason, expected, "{raw}");
            assert!(!message.is_empty(), "{raw}");
        }
    }

    #[test]
    fn suggested_name_comes_from_the_first_accepted_file() {
        let text = "nonsense\nhttps://fuckingfast.co/a1#Elden_Ring_--_fitgirl-repacks.site_--_.part01.rar\nhttps://fuckingfast.co/b2#Other.rar";
        let batch = parse_batch(text, &no_known_ids());
        assert_eq!(batch.suggested_name.as_deref(), Some("Elden Ring"));
        assert_eq!(
            parse_batch("nonsense", &no_known_ids()).suggested_name,
            None
        );
    }

    #[test]
    fn suggest_name_cleans_part_markers_and_site_tags() {
        let table = [
            (
                "Elden_Ring_--_fitgirl-repacks.site_--_.part01.rar",
                Some("Elden Ring"),
            ),
            ("Game_v1.0.part12.rar", Some("Game v1.0")),
            ("Setup.rar", Some("Setup")),
            ("fitgirl-repacks.site_--_.part1.rar", None),
            ("Name.bin", Some("Name.bin")),
            ("Trailing_..part2.RAR", Some("Trailing")),
        ];
        for (filename, expected) in table {
            let name = suggest_name(filename);
            assert_eq!(name.as_deref(), expected, "{filename}");
            if let Some(name) = name {
                assert!(!name.ends_with(['.', ' ']), "{filename}");
            }
        }
    }

    #[test]
    fn splits_links_glued_together_or_on_one_line() {
        let glued = "https://fuckingfast.co/aaa111#a.exehttps://fuckingfast.co/bbb222#b.dll \
                     https://fuckingfast.co/ccc333#c.rar";
        let rows = parse_batch(glued, &no_known_ids()).rows;
        let names: Vec<&str> = rows
            .iter()
            .map(|row| match row {
                BatchRow::Accepted { filename, .. } => filename.as_str(),
                other => panic!("unexpected row {other:?}"),
            })
            .collect();
        assert_eq!(names, ["a.exe", "b.dll", "c.rar"]);
    }

    #[test]
    fn release_name_reads_tagged_part_archives() {
        assert_eq!(
            release_name("The_Last_of_Us_-_Part_I_--_fitgirl-repacks.site_--_.part01.rar"),
            Some("The Last of Us - Part I".to_string())
        );
        for file in [
            "RE4_Gold_--_fitgirl-repacks.site_--_.part1.rar",
            "RE4_Gold_--_fitgirl-repacks.site_--_.part001.rar",
            "RE4_Gold_--_fitgirl-repacks.site_--_.rar",
        ] {
            assert_eq!(release_name(file), Some("RE4 Gold".to_string()));
        }
    }

    #[test]
    fn release_name_accepts_the_tag_at_the_start() {
        assert_eq!(
            release_name("fitgirl-repacks.site_--_Foo.rar"),
            Some("Foo".to_string())
        );
    }

    #[test]
    fn release_name_is_none_for_untagged_files() {
        for file in [
            "setup-FIXED.exe",
            "steam_api64.dll",
            "fg-optional-bonus-content.bin",
            "fg-optional-videos.part1.rar",
            "Elden Ring.rar",
        ] {
            assert_eq!(release_name(file), None, "{file}");
        }
    }

    #[test]
    fn batch_release_takes_the_first_tagged_file() {
        let files = [
            "setup-FIXED.exe",
            "Phantom_Blade_Zero_CHANGED_SETUP_FILES_ONLY_--_fitgirl-repacks.site_--_.rar",
            "Phantom_Blade_Zero_--_fitgirl-repacks.site_--_.part01.rar",
        ];
        assert_eq!(
            batch_release(files),
            Some("Phantom Blade Zero CHANGED SETUP FILES ONLY".to_string())
        );
        assert_eq!(batch_release([]), None);
    }

    #[test]
    fn batch_suggests_the_first_tagged_name_not_the_first_file() {
        let text = "https://fuckingfast.co/aaa#setup-FIXED.exe\nhttps://fuckingfast.co/bbb#The_Last_of_Us_-_Part_I_--_fitgirl-repacks.site_--_.part01.rar";
        let batch = parse_batch(text, &no_known_ids());
        assert_eq!(
            batch.suggested_name,
            Some("The Last of Us - Part I".to_string())
        );
    }

    #[test]
    fn batch_without_tags_still_suggests_from_the_first_file() {
        let text = "https://fuckingfast.co/aaa#fg-optional-bonus-content.bin";
        let batch = parse_batch(text, &no_known_ids());
        assert_eq!(
            batch.suggested_name,
            Some("fg-optional-bonus-content.bin".to_string())
        );
    }

    #[test]
    fn batch_without_tags_falls_back_to_the_first_file_that_gives_a_name() {
        let text = "https://fuckingfast.co/aaa#_.rar\nhttps://fuckingfast.co/bbb#Game.rar";
        let batch = parse_batch(text, &no_known_ids());
        assert_eq!(batch.rows.len(), 2);
        assert_eq!(batch.suggested_name, Some("Game".to_string()));
    }
}
