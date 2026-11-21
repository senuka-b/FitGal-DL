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
