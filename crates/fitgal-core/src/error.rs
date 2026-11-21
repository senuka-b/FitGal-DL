//! Error types for `fitgal-core`.
//!
//! Each error is an enum with one variant per thing that can go wrong, so
//! callers can `match` on the exact cause. `thiserror` writes the
//! `Display` and `std::error::Error` impls from the `#[error(...)]` lines.

use thiserror::Error;

/// Why a pasted line is not a usable `fuckingfast.co` link.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum LinkError {
    /// The line was empty (or only whitespace and a bullet).
    #[error("the line is empty")]
    Empty,

    /// The text could not be parsed as a URL at all.
    #[error("not a valid URL: {0}")]
    InvalidUrl(#[from] url::ParseError),

    /// The URL uses a scheme other than `https` (the value is the scheme).
    #[error("only https links are supported (got {0})")]
    NotHttps(String),

    /// The URL points at a host other than `fuckingfast.co` / `www.fuckingfast.co`.
    #[error("only fuckingfast.co links are supported (got {0})")]
    WrongHost(String),

    /// The path is not a single alphanumeric file id (the value is the path).
    #[error("the link has no valid file id (path was {0})")]
    BadFileId(String),

    /// The link has no `#filename` part, or the filename is empty after cleaning.
    #[error("the link has no filename after '#'")]
    MissingFilename,
}

/// Why a link could not be resolved into a direct download URL.
#[derive(Debug, Error)]
pub enum ResolveError {
    /// No Chromium-family browser was found (requirements FR-7, `ResolverUnavailable`).
    #[error(
        "no Chromium-based browser found: install Chrome, Chromium, Brave or Edge, \
         or set FITGAL_BROWSER to the browser's path"
    )]
    BrowserNotFound,

    /// The OS did not report a home / app-data folder to keep the browser profile in.
    #[error("could not find the app-data folder for the browser profile")]
    NoAppDataDir,

    /// A file-system error (creating the profile folder, writing the PID file, …).
    #[error("file system error: {0}")]
    Io(#[from] std::io::Error),

    /// chromiumoxide rejected the browser launch settings (the value is its message).
    #[error("invalid browser launch settings: {0}")]
    BadConfig(String),

    /// The browser connection failed or a DevTools command returned an error.
    #[error("browser error: {0}")]
    Cdp(#[from] chromiumoxide::error::CdpError),

    /// JavaScript in the page returned a value of an unexpected shape.
    #[error("unexpected value from the page: {0}")]
    UnexpectedJs(#[from] serde_json::Error),

    /// `POST /f/<id>/go` did not answer 200 with an `Hx-Redirect` header.
    /// `body` holds the start of the response, to tell a removed file from other failures.
    #[error("the host refused the download (HTTP {status}): {body}")]
    GoRejected {
        /// HTTP status of the `/go` response.
        status: u16,
        /// The first 300 characters of the response body.
        body: String,
    },

    /// The `Hx-Redirect` header was present but not a valid URL. The value is
    /// left out on purpose: it would contain the secret download path.
    #[error("the host returned an invalid download URL")]
    BadRedirect,
}
