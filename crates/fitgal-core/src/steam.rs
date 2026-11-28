//! Looking up a game's launch executable on Steam (FR-2a extension).
//!
//! This is the only code that talks to the Steam hosts, and it runs only when
//! the user clicks Look up. The rules that keep it safe:
//!
//! - **Every URL is checked.** The first URL and every redirect hop must be
//!   `https` on exactly one of [`crate::trust::STEAM_HOSTS`].
//! - **Limits.** 10 s per request, a 2 MiB body (checked early from
//!   `Content-Length` and again while streaming), 5 redirect hops, and one
//!   request at a time.
//! - **Nothing is written.** The result only names paths; [`resolve_launch`]
//!   reads the game's folder and never changes it.
//!
//! The search term is the only thing sent; failures log the host and the
//! error kind, never the term.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt;
use reqwest::header::{CONTENT_LENGTH, HeaderValue};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::Semaphore;
use url::Url;

use crate::trust::{self, Untrusted};

/// How long one request may take, redirects and body included.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The largest response we read, in bytes.
const MAX_BODY_BYTES: u64 = 2 * 1024 * 1024;

/// The most redirect hops a request follows.
const MAX_REDIRECTS: usize = 5;

/// The store host, where the search lives.
const STORE_ORIGIN: &str = "https://store.steampowered.com/";

/// The app-info host.
const INFO_ORIGIN: &str = "https://api.steamcmd.net/";

/// The most directory levels a launch path may have (a sanity bound).
const MAX_LAUNCH_SEGMENTS: usize = 32;

/// A Steam game that matched a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteamMatch {
    /// Steam's app id.
    pub app_id: u32,
    /// Steam's title for the game.
    pub title: String,
    /// The Windows (or any-OS) launch executables, relative to the game's
    /// folder, with `/` as the separator, in Steam's order.
    pub launch: Vec<String>,
}

/// Why a lookup failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SteamError {
    /// A request or redirect went to a host that is not a Steam host. Holds
    /// the host only.
    #[error("untrusted domain: {host}")]
    Untrusted {
        /// The host as parsed.
        host: String,
    },
    /// The request failed, timed out, or the client could not be built.
    #[error("could not reach Steam")]
    Network,
    /// Steam answered with this status instead of 200.
    #[error("Steam answered with status {0}")]
    Http(u16),
    /// A response was larger than 2 MiB.
    #[error("Steam's answer was too large")]
    TooLarge,
    /// A response was not the JSON that was expected.
    #[error("Steam's answer could not be read")]
    BadResponse,
    /// The client could not be set up (its fixed addresses did not parse).
    #[error("Steam lookup is not available")]
    Setup,
}

/// Asks Steam for a game's launch executables. Cloning is not offered: share
/// one client by reference.
pub struct SteamClient {
    client: reqwest::Client,
    check: fn(&Url) -> Result<(), Untrusted>,
    /// Where the store search goes (scheme and host; the path is fixed).
    store_origin: Url,
    /// Where the app-info request goes (scheme and host; the path is fixed).
    info_origin: Url,
    /// One request at a time.
    turn: Semaphore,
}

impl SteamClient {
    /// A client that only talks to the Steam hosts over `https`.
    pub fn new() -> Result<SteamClient, SteamError> {
        let store: Url = Url::parse(STORE_ORIGIN).map_err(|_| SteamError::Setup)?;
        let info: Url = Url::parse(INFO_ORIGIN).map_err(|_| SteamError::Setup)?;
        SteamClient::with_origins(trust::check_steam_trusted, store, info)
    }

    /// Like [`SteamClient::new`] with a caller-chosen check (for the first URL
    /// and every redirect hop) and caller-chosen origins. For tests only: the
    /// real hosts are always `https`, which a test cannot serve.
    #[doc(hidden)]
    pub fn with_origins(
        check: fn(&Url) -> Result<(), Untrusted>,
        store_origin: Url,
        info_origin: Url,
    ) -> Result<SteamClient, SteamError> {
        let policy = reqwest::redirect::Policy::custom(move |attempt| {
            if let Err(untrusted) = check(attempt.url()) {
                return attempt.error(untrusted);
            }
            if attempt.previous().len() > MAX_REDIRECTS {
                return attempt.error("too many redirects");
            }
            attempt.follow()
        });
        let client: reqwest::Client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .user_agent(concat!("FitGal-DL/", env!("CARGO_PKG_VERSION")))
            .referer(false)
            .redirect(policy)
            .build()
            .map_err(|_| SteamError::Network)?;
        Ok(SteamClient {
            client,
            check,
            store_origin,
            info_origin,
            turn: Semaphore::new(1),
        })
    }

    /// Finds `name` on Steam: the store search's item whose normalised name
    /// equals the normalised `name`, else its first item, with that app's
    /// Windows launch executables. `None` when the search has no item.
    ///
    /// Makes one or two requests, one at a time.
    pub async fn lookup(&self, name: &str) -> Result<Option<SteamMatch>, SteamError> {
        let result: Result<Option<SteamMatch>, SteamError> = self.lookup_inner(name).await;
        if let Err(error) = &result {
            tracing::warn!(error = error_kind(error), "steam lookup failed");
        }
        result
    }

    async fn lookup_inner(&self, name: &str) -> Result<Option<SteamMatch>, SteamError> {
        let term: &str = name.trim();
        if term.is_empty() {
            return Ok(None);
        }
        let _turn = self.turn.acquire().await.map_err(|_| SteamError::Network)?;

        let mut search: Url = self.store_origin.clone();
        search.set_path("/api/storesearch/");
        search
            .query_pairs_mut()
            .append_pair("term", term)
            .append_pair("l", "english")
            .append_pair("cc", "US");
        let body: Vec<u8> = self.get(&search).await?;
        let reply: SearchReply =
            serde_json::from_slice(&body).map_err(|_| SteamError::BadResponse)?;
        let Some(item) = pick_item(reply.items, term) else {
            return Ok(None);
        };

        let mut info: Url = self.info_origin.clone();
        info.set_path(&format!("/v1/info/{}", item.id));
        info.set_query(None);
        let body: Vec<u8> = self.get(&info).await?;
        let json: Value = serde_json::from_slice(&body).map_err(|_| SteamError::BadResponse)?;
        Ok(Some(SteamMatch {
            app_id: item.id,
            title: item.name,
            launch: launch_executables(&json, item.id),
        }))
    }

    /// GETs `url` (after the check) and returns a 200 body of at most 2 MiB.
    async fn get(&self, url: &Url) -> Result<Vec<u8>, SteamError> {
        (self.check)(url).map_err(|untrusted: Untrusted| SteamError::Untrusted {
            host: untrusted.host,
        })?;
        let response: reqwest::Response = self
            .client
            .get(url.clone())
            .send()
            .await
            .map_err(request_error)?;
        let status: u16 = response.status().as_u16();
        if status != 200 {
            return Err(SteamError::Http(status));
        }
        let announced: Option<u64> = response
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|value: &HeaderValue| value.to_str().ok())
            .and_then(|text: &str| text.trim().parse::<u64>().ok());
        if announced.is_some_and(|length: u64| length > MAX_BODY_BYTES) {
            return Err(SteamError::TooLarge);
        }
        let mut body: Vec<u8> = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(request_error)?;
            if (body.len() + chunk.len()) as u64 > MAX_BODY_BYTES {
                return Err(SteamError::TooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }
}

/// The store search reply: only the items matter.
#[derive(Deserialize)]
struct SearchReply {
    #[serde(default)]
    items: Vec<SearchItem>,
}

/// One store search hit.
#[derive(Deserialize)]
struct SearchItem {
    id: u32,
    name: String,
}

/// The item whose normalised name equals the normalised `term`, else the
/// first item.
fn pick_item(items: Vec<SearchItem>, term: &str) -> Option<SearchItem> {
    let wanted: String = normalise(term);
    let exact: Option<usize> = items
        .iter()
        .position(|item: &SearchItem| normalise(&item.name) == wanted);
    let mut items = items.into_iter();
    match exact {
        Some(index) => items.nth(index),
        None => items.next(),
    }
}

/// Lower-case, letters and digits only, words separated by one space.
/// Apostrophes are dropped without splitting a word ("Don't" is "dont").
fn normalise(name: &str) -> String {
    let squeezed: String = name
        .chars()
        .filter(|c: &char| !matches!(c, '\'' | '\u{2019}' | '\u{2018}' | '`'))
        .collect();
    let mut out: String = String::with_capacity(squeezed.len());
    for word in squeezed
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word: &&str| !word.is_empty())
    {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().flat_map(char::to_lowercase));
    }
    out
}

/// The launch executables of `data.<app_id>.config.launch` that run on
/// Windows (an `oslist` naming `windows`, or no `oslist`), `\` made `/`.
fn launch_executables(json: &Value, app_id: u32) -> Vec<String> {
    let launch: &Value = &json["data"][app_id.to_string()]["config"]["launch"];
    let mut entries: Vec<(u32, &Value)> = match launch {
        Value::Object(map) => map
            .iter()
            .map(|(key, value)| (key.parse::<u32>().unwrap_or(u32::MAX), value))
            .collect(),
        Value::Array(list) => list
            .iter()
            .enumerate()
            .map(|(index, value)| (u32::try_from(index).unwrap_or(u32::MAX), value))
            .collect(),
        _ => Vec::new(),
    };
    entries.sort_by_key(|(order, _)| *order);
    entries
        .into_iter()
        .filter(|(_, entry)| runs_on_windows(entry))
        .filter_map(|(_, entry)| entry["executable"].as_str())
        .map(|exe: &str| exe.trim().replace('\\', "/"))
        .filter(|exe: &String| !exe.is_empty())
        .collect()
}

/// True when the launch entry has no `oslist` or its `oslist` names Windows.
fn runs_on_windows(entry: &Value) -> bool {
    match entry["config"]["oslist"].as_str() {
        None => true,
        Some(list) => list
            .split(',')
            .any(|os: &str| os.trim().eq_ignore_ascii_case("windows")),
    }
}

/// Turns a reqwest error into a [`SteamError`] without keeping the URL: a
/// redirect that the check refused becomes `Untrusted`, all else `Network`.
fn request_error(error: reqwest::Error) -> SteamError {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(&error);
    while let Some(inner) = cause {
        if let Some(untrusted) = inner.downcast_ref::<Untrusted>() {
            return SteamError::Untrusted {
                host: untrusted.host.clone(),
            };
        }
        cause = inner.source();
    }
    SteamError::Network
}

/// The variant's name, for logs.
fn error_kind(error: &SteamError) -> &'static str {
    match error {
        SteamError::Untrusted { .. } => "untrusted",
        SteamError::Network => "network",
        SteamError::Http(_) => "http",
        SteamError::TooLarge => "too_large",
        SteamError::BadResponse => "bad_response",
        SteamError::Setup => "setup",
    }
}

/// The first of `launch` that is a file inside `folder`, as `folder` joined
/// with the on-disk segments (the caller's form of the path, so on Windows no
/// `\\?\` prefix is added).
///
/// Each path is read with `\` or `/` as the separator and matched one segment
/// at a time, ignoring case (Steam's paths come from Windows). A path with a
/// `..` segment, a drive or other `:` segment, or whose canonical form leaves
/// `folder` (a symlink out) is skipped. Nothing is written.
pub fn resolve_launch(folder: &Path, launch: &[String]) -> Option<PathBuf> {
    let root: PathBuf = folder.canonicalize().ok()?;
    launch
        .iter()
        .find_map(|entry: &String| resolve_one(folder, &root, entry))
}

/// One launch path under `folder`, checked against its canonical `root`.
fn resolve_one(folder: &Path, root: &Path, entry: &str) -> Option<PathBuf> {
    let segments: Vec<&str> = entry
        .split(['/', '\\'])
        .filter(|segment: &&str| !segment.is_empty() && *segment != ".")
        .collect();
    if segments.is_empty()
        || segments.len() > MAX_LAUNCH_SEGMENTS
        || segments
            .iter()
            .any(|segment: &&str| *segment == ".." || segment.contains(':'))
    {
        return None;
    }
    let mut current: PathBuf = folder.to_path_buf();
    for segment in segments {
        current = child_named(&current, segment)?;
    }
    let canonical: PathBuf = current.canonicalize().ok()?;
    (canonical.starts_with(root) && canonical.is_file()).then_some(current)
}

/// The entry of `dir` named `name`: an exact match first, else the first
/// whose lower-cased name is equal.
fn child_named(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact: PathBuf = dir.join(name);
    if exact.symlink_metadata().is_ok() {
        return Some(exact);
    }
    let wanted: String = name.to_lowercase();
    fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .find(|entry: &fs::DirEntry| entry.file_name().to_string_lossy().to_lowercase() == wanted)
        .map(|entry: fs::DirEntry| entry.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_normalised() {
        assert_eq!(normalise("  Hades:  II "), "hades ii");
        assert_eq!(normalise("Hades"), normalise("hades!"));
        assert_ne!(normalise("Hades II"), normalise("Hades"));
        assert_eq!(normalise("Don't Starve"), normalise("Dont Starve"));
        assert_eq!(normalise("Don\u{2019}t Starve"), "dont starve");
        assert_eq!(normalise("Half-Life: Alyx"), "half life alyx");
    }
}
