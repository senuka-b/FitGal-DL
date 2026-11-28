//! Parsing and validating pasted `fuckingfast.co` links.
//!
//! A link looks like `https://fuckingfast.co/<id>#<filename>`. The id is the
//! single path segment; the filename is the URL fragment, percent-decoded and
//! made safe to use as a file name on Windows and Linux.

use std::collections::{HashMap, HashSet};

use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::LinkError;
use crate::import::fetcher::{PageKind, page_kind};
use crate::repack::{FileKind, group_files};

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
/// order, the games those links make, and a game name worth offering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParsedBatch {
    /// One row for every candidate found in the text.
    pub rows: Vec<BatchRow>,
    /// The suggested name of the first group, if there is one.
    pub suggested_name: Option<String>,
    /// The accepted links split into games, in paste order. See [`BatchGroup`].
    pub groups: Vec<BatchGroup>,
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
        /// The page URL that supplied this link; `None` for a link pasted by hand.
        from_page: Option<String>,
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
    /// A FitGirl post or paste URL. The links it holds follow as their own rows.
    Page {
        /// The URL as the user typed it.
        raw: String,
        /// Whether it is a post or a paste. On the wire this is `page_kind`,
        /// because `kind` is already the row's tag.
        #[serde(rename = "page_kind")]
        kind: PageKind,
        /// How far the fetch has got.
        state: PageState,
    },
}

/// How far fetching one page has got.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PageState {
    /// Not fetched yet.
    Fetching,
    /// The fetch failed.
    Failed {
        /// Why, in words for the user.
        message: String,
    },
    /// The fetch worked.
    Done {
        /// How many links the page gave (before the usual checks).
        count: usize,
    },
}

/// What fetching one page gave, as the dialog keeps it and sends it back.
///
/// JSON mapping: `{"url": "...", "links": ["..."]}` for success or
/// `{"url": "...", "error": "..."}` for failure. Exactly one of `links` and
/// `error` is present; reading a value with both or neither is an error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "FetchedPageJson", into = "FetchedPageJson")]
pub struct FetchedPage {
    /// The page URL exactly as it appeared in the input.
    pub url: String,
    /// The links found, or the message to show.
    pub result: Result<Vec<String>, String>,
}

/// The JSON shape of [`FetchedPage`].
#[derive(Serialize, Deserialize)]
struct FetchedPageJson {
    url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    links: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl From<FetchedPage> for FetchedPageJson {
    fn from(page: FetchedPage) -> FetchedPageJson {
        let (links, error) = match page.result {
            Ok(links) => (Some(links), None),
            Err(message) => (None, Some(message)),
        };
        FetchedPageJson {
            url: page.url,
            links,
            error,
        }
    }
}

impl TryFrom<FetchedPageJson> for FetchedPage {
    type Error = String;

    fn try_from(json: FetchedPageJson) -> Result<FetchedPage, String> {
        let result: Result<Vec<String>, String> = match (json.links, json.error) {
            (Some(links), None) => Ok(links),
            (None, Some(message)) => Err(message),
            _ => return Err("a fetched page needs exactly one of `links` and `error`".to_string()),
        };
        Ok(FetchedPage {
            url: json.url,
            result,
        })
    }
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
/// This is [`parse_input`] with no fetched pages.
pub fn parse_batch(text: &str, known_ids: &HashSet<String>) -> ParsedBatch {
    parse_input(text, &[], known_ids)
}

/// Turns pasted text, plus the pages fetched so far, into rows and groups.
///
/// If the text contains `href=` it is treated as HTML and only the `href`
/// values are candidates; otherwise every non-blank line is one. A candidate
/// that is a FitGirl page becomes a [`BatchRow::Page`]; when its fetch is in
/// `pages` and worked, the links it gave follow as rows tagged with the page.
/// A link whose file id is in `known_ids` is `AlreadyInQueue`; a second copy of
/// an id seen earlier in the input (loose or from a page) is `Duplicate`.
pub fn parse_input(text: &str, pages: &[FetchedPage], known_ids: &HashSet<String>) -> ParsedBatch {
    let mut rows: Vec<BatchRow> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for raw in candidates(text) {
        match page_check(&raw) {
            PageCheck::NotAPage => rows.extend(row_for(raw, None, known_ids, &mut seen)),
            PageCheck::Refused(row) => rows.push(row),
            PageCheck::Page(kind) => {
                let found: Option<&FetchedPage> = pages.iter().find(|page| page.url == raw);
                push_page_rows(raw, kind, found, known_ids, &mut seen, &mut rows);
            }
        }
    }

    let groups: Vec<BatchGroup> = group_batch(&rows);
    let suggested_name: Option<String> = groups
        .first()
        .and_then(|group| group.suggested_name.clone());
    ParsedBatch {
        rows,
        suggested_name,
        groups,
    }
}

/// Pushes the page row, then the rows for the links its fetch gave (if it did).
fn push_page_rows(
    raw: String,
    kind: PageKind,
    found: Option<&FetchedPage>,
    known_ids: &HashSet<String>,
    seen: &mut HashSet<String>,
    rows: &mut Vec<BatchRow>,
) {
    let state: PageState = match found.map(|page| &page.result) {
        None => PageState::Fetching,
        Some(Err(message)) => PageState::Failed {
            message: message.clone(),
        },
        Some(Ok(links)) => PageState::Done { count: links.len() },
    };
    rows.push(BatchRow::Page {
        raw: raw.clone(),
        kind,
        state,
    });

    if let Some(FetchedPage {
        result: Ok(links), ..
    }) = found
    {
        for link in links {
            let candidate: String = strip_bullet(link.trim()).to_string();
            rows.extend(row_for(candidate, Some(&raw), known_ids, seen));
        }
    }
}

/// What a candidate is, judged before any fetch.
enum PageCheck {
    /// Not a FitGirl URL: treat it as a link, handled as always.
    NotAPage,
    /// A FitGirl URL that cannot be used; the row says why.
    Refused(BatchRow),
    /// A trusted post or paste URL.
    Page(PageKind),
}

/// The paste site's host, the second of [`crate::trust::PAGE_HOSTS`].
const PASTE_SITE: &str = "paste.fitgirl-repacks.site";

/// Sorts a candidate into link, page or refused FitGirl URL (spec §5.2).
///
/// No message built here holds a path, a paste id or a key.
fn page_check(raw: &str) -> PageCheck {
    let Ok(url) = Url::parse(raw) else {
        return PageCheck::NotAPage;
    };
    if url.scheme() != "https" {
        return PageCheck::NotAPage;
    }
    let host: &str = url.host_str().unwrap_or("");

    if crate::trust::check_page_trusted(&url).is_ok() {
        return match page_kind(&url) {
            Some(kind) => PageCheck::Page(kind),
            None => PageCheck::Refused(rejected(
                raw.to_string(),
                RejectReason::InvalidUrl,
                unusable_page_message(&url),
            )),
        };
    }
    if host.contains("fitgirl") {
        let message: String = format!(
            "{host} is not accepted: only fitgirl-repacks.site pages and fuckingfast.co links are accepted"
        );
        return PageCheck::Refused(rejected(raw.to_string(), RejectReason::WrongHost, message));
    }
    PageCheck::NotAPage
}

/// Why a trusted-host URL is not a post or a paste.
fn unusable_page_message(url: &Url) -> String {
    if url.host_str() != Some(PASTE_SITE) {
        "this is the site's home page, not a post".to_string()
    } else if url.fragment().is_none_or(str::is_empty) {
        "paste link has no key".to_string()
    } else {
        "this is not a valid FitGirl paste link".to_string()
    }
}

/// Judges one candidate. Returns `None` for an empty one, which is not a row.
fn row_for(
    raw: String,
    from_page: Option<&str>,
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
        from_page: from_page.map(str::to_string),
    })
}

fn rejected(raw: String, reason: RejectReason, message: String) -> BatchRow {
    BatchRow::Rejected {
        raw,
        reason,
        message,
    }
}

/// One game's worth of accepted links.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BatchGroup {
    /// The FitGirl release the files belong to, if any file names it.
    pub release: Option<String>,
    /// The first page URL that supplied a link to this group; `None` when
    /// every link was pasted by hand.
    pub origin_url: Option<String>,
    /// The raw links, in paste order.
    pub links: Vec<String>,
    /// The links joined into real files, in order of first appearance.
    pub files: Vec<BatchFile>,
    /// The release, else the name suggested by the first file that gives one.
    pub suggested_name: Option<String>,
}

/// One real file of a group: all of its archive pieces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BatchFile {
    /// Friendly name shown to the user.
    pub name: String,
    /// Role of the file in the repack.
    pub kind: FileKind,
    /// The raw links of its pieces, in piece order.
    pub links: Vec<String>,
}

/// What identifies a group while the rows are being sorted.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum GroupKey {
    /// A release name from a file tag.
    Release(String),
    /// A page whose files carry no release.
    Page(String),
    /// Loose untagged links with nowhere else to go.
    Loose,
}

/// An accepted row, borrowed for grouping.
struct AcceptedFile<'a> {
    raw: &'a str,
    filename: &'a str,
    from_page: Option<&'a str>,
}

/// Splits the accepted rows into games (spec §5.5).
///
/// The key is the release when the file, or the first tagged file of its
/// page, names one; else the page; else nothing. A loose untagged file has no
/// key of its own and joins the first group, or forms a `Loose` group when
/// no file has a key. Two passes, so a page's tagged file that comes after
/// its untagged files still claims them.
fn group_batch(rows: &[BatchRow]) -> Vec<BatchGroup> {
    let files: Vec<AcceptedFile> = rows
        .iter()
        .filter_map(|row| match row {
            BatchRow::Accepted {
                raw,
                filename,
                from_page,
                ..
            } => Some(AcceptedFile {
                raw,
                filename,
                from_page: from_page.as_deref(),
            }),
            _ => None,
        })
        .collect();

    // Pass 1: the first release each page names.
    let mut page_releases: HashMap<&str, String> = HashMap::new();
    for file in &files {
        if let (Some(page), Some(release)) = (file.from_page, release_name(file.filename)) {
            page_releases.entry(page).or_insert(release);
        }
    }
    let keys: Vec<Option<GroupKey>> = files
        .iter()
        .map(|file| key_for(file, &page_releases))
        .collect();
    let first_key: GroupKey = keys
        .iter()
        .flatten()
        .next()
        .cloned()
        .unwrap_or(GroupKey::Loose);

    // Pass 2: put every file in its group, creating groups in first-seen order.
    let mut groups: Vec<BatchGroup> = Vec::new();
    let filenames_by_link: HashMap<&str, &str> =
        files.iter().map(|file| (file.raw, file.filename)).collect();
    let mut filenames: Vec<Vec<&str>> = Vec::new();
    let mut index: HashMap<GroupKey, usize> = HashMap::new();
    for (file, key) in files.iter().zip(keys) {
        let key: GroupKey = key.unwrap_or_else(|| first_key.clone());
        let position: usize = *index.entry(key.clone()).or_insert_with(|| {
            groups.push(BatchGroup {
                release: match key {
                    GroupKey::Release(name) => Some(name),
                    GroupKey::Page(_) | GroupKey::Loose => None,
                },
                origin_url: None,
                links: Vec::new(),
                files: Vec::new(),
                suggested_name: None,
            });
            filenames.push(Vec::new());
            groups.len() - 1
        });
        let group: &mut BatchGroup = &mut groups[position];
        group.links.push(file.raw.to_string());
        if group.origin_url.is_none() {
            group.origin_url = file.from_page.map(str::to_string);
        }
        filenames[position].push(file.filename);
    }

    for (group, names) in groups.iter_mut().zip(filenames) {
        group.suggested_name = group
            .release
            .clone()
            .or_else(|| names.iter().find_map(|name| suggest_name(name)));
    }
    for group in &mut groups {
        group.files = real_files(group, &filenames_by_link);
    }
    groups
}

/// The group's real files: its links, in order, joined into archives by
/// [`group_files`].
fn real_files(group: &BatchGroup, filenames_by_link: &HashMap<&str, &str>) -> Vec<BatchFile> {
    let names: Vec<&str> = group
        .links
        .iter()
        .map(|link| filenames_by_link.get(link.as_str()).copied().unwrap_or(""))
        .collect();
    group_files(&names)
        .into_iter()
        .map(|file| BatchFile {
            name: file.name,
            kind: file.kind,
            links: file
                .members
                .into_iter()
                .map(|index| group.links[index].clone())
                .collect(),
        })
        .collect()
}

/// The group a file belongs to by itself, or `None` for a loose untagged file.
fn key_for(file: &AcceptedFile, page_releases: &HashMap<&str, String>) -> Option<GroupKey> {
    let release: Option<String> = release_name(file.filename).or_else(|| {
        file.from_page
            .and_then(|page| page_releases.get(page).cloned())
    });
    match (release, file.from_page) {
        (Some(release), _) => Some(GroupKey::Release(release)),
        (None, Some(page)) => Some(GroupKey::Page(page.to_string())),
        (None, None) => None,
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
pub(crate) const SITE_TAG: &str = "_--_fitgirl-repacks.site_--_";

/// The same tag when it opens the file name, so it has no leading `_`.
pub(crate) const SITE_TAG_AT_START: &str = "fitgirl-repacks.site_--_";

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

    /// The fixtures of `link_copy_text_round_trips_...` in `src/lib/checks.test.ts`:
    /// the copied link's `encodeURIComponent` fragment reads back as the file name.
    #[test]
    fn copied_link_text_parses_back_to_the_same_file_name() {
        let fixtures = [
            ("a b.rar", "a%20b.rar"),
            ("Game #2.rar", "Game%20%232.rar"),
            ("100% Orange Juice.rar", "100%25%20Orange%20Juice.rar"),
            ("Café 日本.rar", "Caf%C3%A9%20%E6%97%A5%E6%9C%AC.rar"),
        ];
        for (name, encoded) in fixtures {
            let link = ok(&format!("https://fuckingfast.co/abc123#{encoded}"));
            assert_eq!(link.filename(), name);
            assert_eq!(link.file_id(), "abc123");
        }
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
                ..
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

    const POST_A: &str = "https://fitgirl-repacks.site/game-a/";
    const POST_B: &str = "https://fitgirl-repacks.site/game-b/";
    const PASTE_A: &str = "https://paste.fitgirl-repacks.site/?4e9d5110a8fd8f09#JA22abc";

    fn link(id: &str, file: &str) -> String {
        format!("https://fuckingfast.co/{id}#{file}")
    }

    fn tagged(release: &str, part: u32) -> String {
        format!("{release}_--_fitgirl-repacks.site_--_.part{part:02}.rar")
    }

    fn fetched(url: &str, links: &[String]) -> FetchedPage {
        FetchedPage {
            url: url.to_string(),
            result: Ok(links.to_vec()),
        }
    }

    fn input(text: &str, pages: &[FetchedPage]) -> ParsedBatch {
        parse_input(text, pages, &no_known_ids())
    }

    fn group_summary(batch: &ParsedBatch) -> Vec<(Option<&str>, Option<&str>, usize)> {
        batch
            .groups
            .iter()
            .map(|group| {
                (
                    group.release.as_deref(),
                    group.origin_url.as_deref(),
                    group.links.len(),
                )
            })
            .collect()
    }

    #[test]
    fn page_url_without_fetch_is_a_fetching_row() {
        let batch = input(POST_A, &[]);
        assert_eq!(
            batch.rows,
            vec![BatchRow::Page {
                raw: POST_A.to_string(),
                kind: PageKind::Post,
                state: PageState::Fetching,
            }]
        );
    }

    #[test]
    fn failed_page_shows_its_message() {
        let pages = [FetchedPage {
            url: POST_A.to_string(),
            result: Err("could not reach the page".to_string()),
        }];
        let batch = input(POST_A, &pages);
        assert_eq!(
            batch.rows,
            vec![BatchRow::Page {
                raw: POST_A.to_string(),
                kind: PageKind::Post,
                state: PageState::Failed {
                    message: "could not reach the page".to_string()
                },
            }]
        );
    }

    #[test]
    fn done_page_rows_follow_the_page_row_tagged_with_it() {
        let links = [link("a1", "one.rar"), link("b2", "two.rar")];
        let batch = input(PASTE_A, &[fetched(PASTE_A, &links)]);
        assert_eq!(batch.rows.len(), 3);
        assert_eq!(
            batch.rows[0],
            BatchRow::Page {
                raw: PASTE_A.to_string(),
                kind: PageKind::Paste,
                state: PageState::Done { count: 2 },
            }
        );
        for (row, id) in batch.rows[1..].iter().zip(["a1", "b2"]) {
            match row {
                BatchRow::Accepted {
                    file_id, from_page, ..
                } => {
                    assert_eq!(file_id, id);
                    assert_eq!(from_page.as_deref(), Some(PASTE_A));
                }
                other => panic!("expected accepted, got {other:?}"),
            }
        }
    }

    #[test]
    fn loose_links_have_no_page() {
        let batch = input(ABC, &[]);
        match &batch.rows[0] {
            BatchRow::Accepted { from_page, .. } => assert_eq!(*from_page, None),
            other => panic!("expected accepted, got {other:?}"),
        }
    }

    #[test]
    fn fitgirl_look_alike_is_wrong_host_naming_both_sites() {
        for url in [
            "https://www.fitgirl-repacks.site/game/",
            "https://fitgirl-repacks.site.evil.com/game/",
            "https://fitgirl-repacks.cc/game/",
        ] {
            let batch = input(url, &[]);
            let (raw, reason, message) = rejection(&batch.rows[0]);
            assert_eq!(raw, url);
            assert_eq!(reason, RejectReason::WrongHost);
            assert!(message.contains("fitgirl-repacks.site"), "{message}");
            assert!(message.contains("fuckingfast.co"), "{message}");
            assert!(
                message.contains(url.split('/').nth(2).unwrap()),
                "{message}"
            );
        }
    }

    #[test]
    fn paste_without_key_is_rejected_with_paste_link_has_no_key() {
        let url = "https://paste.fitgirl-repacks.site/?4e9d5110a8fd8f09";
        let batch = input(url, &[]);
        let (_, _, message) = rejection(&batch.rows[0]);
        assert_eq!(message, "paste link has no key");
    }

    #[test]
    fn post_root_and_bad_paste_id_are_rejected() {
        for url in [
            "https://fitgirl-repacks.site/",
            "https://paste.fitgirl-repacks.site/?nothex#key",
        ] {
            let batch = input(url, &[]);
            assert!(matches!(batch.rows[0], BatchRow::Rejected { .. }), "{url}");
        }
    }

    #[test]
    fn page_rows_never_repeat_the_key_in_a_message() {
        let url = "https://paste.fitgirl-repacks.site/?nothex#secretkey";
        let batch = input(url, &[]);
        let (_, _, message) = rejection(&batch.rows[0]);
        assert!(!message.contains("secretkey") && !message.contains("nothex"));
    }

    #[test]
    fn link_from_post_and_pasted_again_is_duplicate() {
        let post_links = [link("a1", "one.rar")];
        let text = format!("{POST_A}\n{}", link("a1", "one.rar"));
        let batch = input(&text, &[fetched(POST_A, &post_links)]);
        assert_eq!(batch.rows.len(), 3);
        assert!(matches!(batch.rows[1], BatchRow::Accepted { .. }));
        assert_eq!(rejection(&batch.rows[2]).1, RejectReason::Duplicate);
    }

    #[test]
    fn link_pasted_first_then_listed_by_post_is_duplicate() {
        let post_links = [link("a1", "one.rar")];
        let text = format!("{}\n{POST_A}", link("a1", "one.rar"));
        let batch = input(&text, &[fetched(POST_A, &post_links)]);
        assert!(matches!(batch.rows[0], BatchRow::Accepted { .. }));
        assert_eq!(rejection(&batch.rows[2]).1, RejectReason::Duplicate);
    }

    #[test]
    fn page_links_already_in_the_queue_are_flagged() {
        let known: HashSet<String> = HashSet::from(["a1".to_string()]);
        let post_links = [link("a1", "one.rar")];
        let batch = parse_input(POST_A, &[fetched(POST_A, &post_links)], &known);
        assert_eq!(rejection(&batch.rows[1]).1, RejectReason::AlreadyInQueue);
        assert!(batch.groups.is_empty());
    }

    #[test]
    fn fetched_page_json_has_links_or_error_never_both() {
        let ok = fetched(POST_A, &[link("a1", "one.rar")]);
        let text = serde_json::to_string(&ok).unwrap();
        assert!(text.contains("\"links\"") && !text.contains("\"error\""));
        assert_eq!(serde_json::from_str::<FetchedPage>(&text).unwrap(), ok);

        let failed = FetchedPage {
            url: POST_A.to_string(),
            result: Err("nope".to_string()),
        };
        let text = serde_json::to_string(&failed).unwrap();
        assert!(text.contains("\"error\"") && !text.contains("\"links\""));
        assert_eq!(serde_json::from_str::<FetchedPage>(&text).unwrap(), failed);

        for bad in [r#"{"url":"u","links":[],"error":"x"}"#, r#"{"url":"u"}"#] {
            assert!(serde_json::from_str::<FetchedPage>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn page_row_serializes_with_distinct_tags() {
        let row = BatchRow::Page {
            raw: POST_A.to_string(),
            kind: PageKind::Post,
            state: PageState::Done { count: 3 },
        };
        let value = serde_json::to_value(&row).unwrap();
        assert_eq!(value["kind"], "page");
        assert_eq!(value["page_kind"], "post");
        assert_eq!(value["state"]["state"], "done");
        assert_eq!(value["state"]["count"], 3);
    }

    #[test]
    fn group_post_plus_its_own_paste_is_one_group_with_the_post_origin() {
        let files = [
            link("a1", &tagged("Game_A", 1)),
            link("a2", &tagged("Game_A", 2)),
        ];
        let text = format!("{POST_A}\n{PASTE_A}");
        let pages = [fetched(POST_A, &files), fetched(PASTE_A, &files)];
        let batch = input(&text, &pages);
        assert_eq!(
            group_summary(&batch),
            vec![(Some("Game A"), Some(POST_A), 2)]
        );
    }

    #[test]
    fn batch_groups_carry_real_files() {
        let first = link("a1", &tagged("G", 1));
        let second = link("a2", &tagged("G", 2));
        let bonus = link("a3", "fg-optional-bonus.bin");
        let batch = input(&format!("{first}\n{second}\n{bonus}"), &[]);

        assert_eq!(batch.groups.len(), 1);
        let files = &batch.groups[0].files;
        assert_eq!(files.len(), 2);
        assert_eq!(
            files[0],
            BatchFile {
                name: "G".to_string(),
                kind: FileKind::Main,
                links: vec![first, second],
            }
        );
        assert_eq!(files[1].kind, FileKind::Optional);
        assert_eq!(files[1].links, vec![bonus]);
    }

    #[test]
    fn group_post_with_tagged_parts_and_untagged_extras_is_one_group() {
        let files = [
            link("a0", "setup-FIXED.exe"),
            link("a1", &tagged("Game_A", 1)),
            link("a2", "fg-optional-bonus.bin"),
        ];
        let batch = input(POST_A, &[fetched(POST_A, &files)]);
        assert_eq!(
            group_summary(&batch),
            vec![(Some("Game A"), Some(POST_A), 3)]
        );
    }

    #[test]
    fn group_two_posts_of_untagged_repacks_are_two_groups() {
        let text = format!("{POST_A}\n{POST_B}");
        let pages = [
            fetched(POST_A, &[link("a1", "one.exe")]),
            fetched(POST_B, &[link("b1", "two.exe")]),
        ];
        let batch = input(&text, &pages);
        assert_eq!(
            group_summary(&batch),
            vec![(None, Some(POST_A), 1), (None, Some(POST_B), 1)]
        );
    }

    #[test]
    fn group_untagged_page_next_to_tagged_page_is_two_groups() {
        let text = format!("{POST_A}\n{POST_B}");
        let pages = [
            fetched(POST_A, &[link("a1", "one.exe")]),
            fetched(POST_B, &[link("b1", &tagged("Game_B", 1))]),
        ];
        let batch = input(&text, &pages);
        assert_eq!(
            group_summary(&batch),
            vec![(None, Some(POST_A), 1), (Some("Game B"), Some(POST_B), 1)]
        );
    }

    #[test]
    fn group_loose_tagged_links_plus_a_post_of_the_same_release_is_one_group() {
        let text = format!("{}\n{POST_A}", link("l1", &tagged("Game_A", 1)));
        let pages = [fetched(POST_A, &[link("a2", &tagged("Game_A", 2))])];
        let batch = input(&text, &pages);
        assert_eq!(
            group_summary(&batch),
            vec![(Some("Game A"), Some(POST_A), 2)]
        );
    }

    #[test]
    fn group_two_releases_are_two_groups_and_loose_untagged_joins_the_first() {
        let text = format!(
            "{}\n{}\n{}",
            link("x0", "setup.exe"),
            link("x1", &tagged("Game_X", 1)),
            link("y1", &tagged("Game_Y", 1)),
        );
        let batch = input(&text, &[]);
        assert_eq!(
            group_summary(&batch),
            vec![(Some("Game X"), None, 2), (Some("Game Y"), None, 1)]
        );
    }

    #[test]
    fn group_loose_untagged_links_alone_form_one_group_without_release() {
        let text = format!("{}\n{}", link("a1", "one.exe"), link("a2", "two.exe"));
        let batch = input(&text, &[]);
        assert_eq!(group_summary(&batch), vec![(None, None, 2)]);
    }

    #[test]
    fn suggested_name_is_first_groups_release() {
        let text = format!(
            "{}\n{}",
            link("x1", &tagged("Game_X", 1)),
            link("y1", &tagged("Game_Y", 1))
        );
        let batch = input(&text, &[]);
        assert_eq!(batch.suggested_name, Some("Game X".to_string()));
        assert_eq!(batch.groups[1].suggested_name, Some("Game Y".to_string()));
    }

    #[test]
    fn group_without_release_is_named_from_its_first_file() {
        let batch = input(&link("a1", "Cool_Game.rar"), &[]);
        assert_eq!(
            batch.groups[0].suggested_name,
            Some("Cool Game".to_string())
        );
    }
}
