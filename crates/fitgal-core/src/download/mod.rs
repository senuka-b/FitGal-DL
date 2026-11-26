//! Turning a resolved direct URL into a complete, verified file on disk.
//!
//! The flow, from the outside in:
//!
//! 1. `download_file` (the retry loop) asks the [`LinkResolver`] for a fresh
//!    direct URL, because URLs are resolved just in time and never stored.
//! 2. `download_once` makes one attempt: it checks the `.part` file's length,
//!    asks the server for the rest of the file, appends the body to
//!    `<filename>.part`, and reports [`Progress`].
//! 3. It then verifies the size against the server's total and renames
//!    `.part` to the final name. A failed attempt keeps the `.part` file, so
//!    the next attempt resumes.
//! 4. If the error is retryable, `download_file` waits (exponential backoff)
//!    and goes back to step 1. A cancel (a `CancellationToken`, from the
//!    `tokio-util` crate) stops any step and keeps the `.part` file.
//!
//! The HTTP client hides behind the [`HttpFetcher`] trait. The default
//! implementation uses `reqwest`, but requirements FR-14 asks for the client to
//! be swappable (experiment E2 tries `wreq`, E5 lets the browser download the
//! file), and tests use a fake fetcher that can pause in the middle of a body.
//!
//! `download_file` lives in `retry.rs`, `download_once` in `engine.rs`, and
//! `ReqwestFetcher` in `fetcher.rs`. This file holds the public types.

use std::path::PathBuf;
use std::pin::Pin;

use bytes::Bytes;
use futures::Stream;
use url::Url;

use crate::error::DownloadError;
use crate::resolve::BrowserCookie;

mod backoff;
mod engine;
mod range;
mod retry;
mod speed;

pub use engine::download_once;
pub use retry::{RetryPolicy, download_file};

pub mod fetcher;
pub use fetcher::ReqwestFetcher;

/// A stream of body chunks. Boxed and pinned so every fetcher can return the
/// same type, and `Send` so a download can run inside a spawned task.
pub type BodyStream = Pin<Box<dyn Stream<Item = Result<Bytes, DownloadError>> + Send>>;

/// What a download needs from the resolver: where to fetch, and as whom.
///
/// No `Debug`: the URL path and the cookie values are secret.
pub struct FetchRequest<'a> {
    /// The direct file URL.
    pub url: &'a Url,
    /// The browser's cookies, sent so we look like the same visitor.
    pub cookies: &'a [BrowserCookie],
    /// The browser's User-Agent.
    pub user_agent: &'a str,
    /// `None` = whole file; `Some(n)` = send `Range: bytes=n-`.
    pub start: Option<u64>,
}

/// The status line and headers that matter, plus a byte stream for the body.
///
/// No `Debug`: the body stream is not printable and the headers may be long.
pub struct FetchResponse {
    /// HTTP status code.
    pub status: u16,
    /// The `Content-Length` header, if present.
    pub content_length: Option<u64>,
    /// The `Content-Range` header, if present.
    pub content_range: Option<String>,
    /// The `Content-Type` header, if present.
    pub content_type: Option<String>,
    /// The response body, chunk by chunk.
    pub body: BodyStream,
}

/// Anything that can send one HTTP request for a file.
pub trait HttpFetcher {
    /// Sends the request and returns as soon as the headers arrive; the body
    /// is read from [`FetchResponse::body`].
    ///
    /// The returned future is `Send`, so a download can run inside `tokio::spawn`.
    fn fetch(
        &self,
        request: FetchRequest<'_>,
    ) -> impl Future<Output = Result<FetchResponse, DownloadError>> + Send;
}

/// Where a file goes and what we already know about it.
#[derive(Debug, Clone)]
pub struct Destination {
    /// The folder the file goes in. Created if missing.
    pub folder: PathBuf,
    /// The file's name, already cleaned by `links.rs`.
    pub filename: String,
    /// The total size learned in an earlier attempt, to catch a total that changes.
    pub known_total: Option<u64>,
    /// True for a file whose link was replaced: a total that differs from
    /// `known_total` then means "a different file", so the `.part` file is
    /// emptied and the download starts from byte 0 with the new total.
    pub restart_on_size_change: bool,
}

impl Destination {
    /// `<folder>/<filename>`: where the finished file ends up.
    pub fn final_path(&self) -> PathBuf {
        self.folder.join(&self.filename)
    }

    /// `<folder>/<filename>.part`: where the bytes go until the file is verified.
    pub fn part_path(&self) -> PathBuf {
        self.folder.join(format!("{}.part", self.filename))
    }
}

/// Which step of a download the engine is in. The queue turns this into the
/// file's status (`Resolving`, `Downloading`, ...), so it must stay in step
/// with what `download_file` really does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Phase {
    /// Asking the resolver for a direct URL (and waiting for a click, if needed).
    #[default]
    Resolving,
    /// Fetching the body and writing the `.part` file.
    Downloading,
    /// Checking the size and renaming `.part` to the final name.
    Verifying,
    /// Waiting before attempt `attempt` (2, 3, ...).
    Retrying {
        /// The number of the attempt that comes next.
        attempt: u32,
    },
}

/// One progress report.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Progress {
    /// Bytes on disk so far, including any from earlier attempts.
    pub bytes_done: u64,
    /// The file's total size, once known.
    pub bytes_total: Option<u64>,
    /// Speed over the last few seconds.
    pub bytes_per_second: f64,
    /// Estimated time left; `None` while the total or the speed is unknown.
    pub seconds_left: Option<f64>,
    /// The step the engine is in.
    pub phase: Phase,
}

/// How a download ended, when it did not fail.
#[derive(Debug, PartialEq, Eq)]
pub enum DownloadOutcome {
    /// Verified and renamed. `total` is the verified size.
    Done {
        /// The final file.
        path: PathBuf,
        /// The verified size in bytes.
        total: u64,
    },
    /// The token was cancelled. The `.part` file is kept; the caller decides
    /// whether this was a pause or a remove (and deletes files if asked).
    Cancelled {
        /// Bytes on disk when the download stopped.
        bytes_done: u64,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_file_sits_next_to_the_final_file() {
        let destination = Destination {
            folder: PathBuf::from("games/x"),
            filename: "a.rar".to_string(),
            known_total: None,
            restart_on_size_change: false,
        };
        assert_eq!(destination.final_path(), PathBuf::from("games/x/a.rar"));
        assert_eq!(destination.part_path(), PathBuf::from("games/x/a.rar.part"));
    }
}
