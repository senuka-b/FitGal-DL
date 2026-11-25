//! Error types for `fitgal-core`.
//!
//! Each error is an enum with one variant per thing that can go wrong, so
//! callers can `match` on the exact cause. `thiserror` writes the
//! `Display` and `std::error::Error` impls from the `#[error(...)]` lines.

use std::path::PathBuf;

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

    /// The URL points at a host that is not a pasteable link host (the value is the host).
    #[error("untrusted domain: {0} (only fuckingfast.co links are accepted)")]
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

    /// The task that owns the resolver has stopped, so nobody can resolve links.
    #[error("the resolver stopped")]
    WorkerGone,

    /// The request was cancelled (a pause or remove) before it was resolved.
    /// `download_file` drops a cancelled resolution, so it never sees this;
    /// it exists so a cancel cannot be mistaken for a dead worker.
    #[error("the resolution was cancelled")]
    Cancelled,

    /// The URL's host is not on the trusted list. The value is the host
    /// only, never the path.
    #[error("untrusted domain: {host}")]
    UntrustedDomain {
        /// The offending host.
        host: String,
    },
}

/// Why the queue's files could not be read or written.
#[derive(Debug, Error)]
pub enum StoreError {
    /// A file-system error (reading, writing, renaming).
    #[error("file system error: {0}")]
    Io(#[from] std::io::Error),

    /// The JSON could not be written (a path that is not valid text, for example).
    #[error("could not encode or decode JSON: {0}")]
    Json(#[from] serde_json::Error),

    /// The file was written by a newer version of the app. It is left alone,
    /// so an older build never overwrites it.
    #[error("the saved data uses format version {found}, which this version cannot read")]
    NewerSchema {
        /// The `schema_version` found in the file.
        found: u32,
    },

    /// The OS did not report an app-data folder.
    #[error("could not find the app-data folder")]
    NoAppDataDir,
}

/// Why a download did not produce a finished file.
///
/// The variants follow the failure reasons in the requirements (§4).
/// [`DownloadError::is_retryable`] says which ones the retry loop tries again.
/// No variant ever holds the direct URL or a cookie value.
#[derive(Debug, Error)]
pub enum DownloadError {
    /// The host says the file is gone (404 or 410, from `/go` or from the direct URL).
    #[error("the file was removed from the host")]
    FileRemoved,

    /// The resolver cannot work on this machine (no browser, bad settings). Retrying won't help.
    #[error("cannot resolve links: {0}")]
    ResolverUnavailable(ResolveError),

    /// Any other resolver failure. It may pass on the next try.
    #[error("resolving the link failed: {0}")]
    Resolve(ResolveError),

    /// The direct-URL server answered with a status the engine cannot use.
    #[error("the download server answered HTTP {0}")]
    HttpStatus(u16),

    /// Connect, timeout, reset or mid-stream disconnect. The text never holds the URL.
    #[error("network error: {0}")]
    Network(String),

    /// The file ran past the expected total, or two reported totals disagree.
    #[error("size mismatch: expected {expected} bytes, got {actual}")]
    SizeMismatch {
        /// The size we expected.
        expected: u64,
        /// The size we got.
        actual: u64,
    },

    /// The body ended before the total: a dropped connection. The `.part`
    /// file is kept, so the next attempt resumes.
    #[error("the download stopped at {actual} of {expected} bytes")]
    Incomplete {
        /// The size the file should have.
        expected: u64,
        /// How many bytes are on disk.
        actual: u64,
    },

    /// An HTML page came back where the file should be (usually a challenge page).
    #[error("the server sent a web page instead of the file")]
    UnexpectedBody,

    /// The finished file already exists, and the engine never overwrites it.
    #[error("the file already exists: {}", .0.display())]
    DestinationExists(PathBuf),

    /// A disk error while writing or renaming the file.
    #[error("disk error: {0}")]
    Io(#[from] std::io::Error),

    /// The retry loop gave up. `last` is the error from the final attempt.
    #[error("gave up after {attempts} attempts: {last}")]
    RetriesExhausted {
        /// How many attempts were made.
        attempts: u32,
        /// Why the last attempt failed.
        last: Box<DownloadError>,
    },

    /// The URL's host is not on the trusted list. The value is the host
    /// only, never the path. Retrying cannot help.
    #[error("untrusted domain: {host}")]
    UntrustedDomain {
        /// The offending host.
        host: String,
    },
}

impl DownloadError {
    /// True if trying again, with a fresh resolution, might succeed.
    ///
    /// Retryable: a resolver hiccup, network trouble, a body that stopped early,
    /// a web page instead of the file, HTTP 429 and 5xx. Everything else needs
    /// the user (or is already final).
    pub fn is_retryable(&self) -> bool {
        match self {
            DownloadError::Resolve(_)
            | DownloadError::Network(_)
            | DownloadError::Incomplete { .. }
            | DownloadError::UnexpectedBody => true,
            DownloadError::HttpStatus(status) => matches!(status, 429 | 500..=599),
            DownloadError::FileRemoved
            | DownloadError::ResolverUnavailable(_)
            | DownloadError::SizeMismatch { .. }
            | DownloadError::DestinationExists(_)
            | DownloadError::Io(_)
            | DownloadError::RetriesExhausted { .. }
            | DownloadError::UntrustedDomain { .. } => false,
        }
    }
}

/// Sorts a resolver failure into the download error the caller should see.
///
/// Written by hand (not `#[from]`) because two variants hold a `ResolveError`.
impl From<ResolveError> for DownloadError {
    fn from(error: ResolveError) -> Self {
        match error {
            ResolveError::GoRejected {
                status: 404 | 410, ..
            } => DownloadError::FileRemoved,
            ResolveError::UntrustedDomain { host } => DownloadError::UntrustedDomain { host },
            ResolveError::BrowserNotFound
            | ResolveError::NoAppDataDir
            | ResolveError::BadConfig(_)
            | ResolveError::WorkerGone
            | ResolveError::Cancelled => DownloadError::ResolverUnavailable(error),
            other => DownloadError::Resolve(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrong_host_message_names_the_host_only() {
        assert_eq!(
            LinkError::WrongHost("fuckingfast.com".to_string()).to_string(),
            "untrusted domain: fuckingfast.com (only fuckingfast.co links are accepted)"
        );
    }

    #[test]
    fn go_rejected_404_and_410_become_file_removed() {
        for status in [404, 410] {
            let error = DownloadError::from(ResolveError::GoRejected {
                status,
                body: String::new(),
            });
            assert!(matches!(error, DownloadError::FileRemoved));
        }
    }

    #[test]
    fn missing_browser_or_config_is_resolver_unavailable() {
        let causes = [
            ResolveError::BrowserNotFound,
            ResolveError::NoAppDataDir,
            ResolveError::BadConfig("x".to_string()),
        ];
        for cause in causes {
            let error = DownloadError::from(cause);
            assert!(matches!(error, DownloadError::ResolverUnavailable(_)));
            assert!(!error.is_retryable());
        }
    }

    #[test]
    fn worker_gone_is_resolver_unavailable_and_not_retryable() {
        let error = DownloadError::from(ResolveError::WorkerGone);
        assert!(matches!(error, DownloadError::ResolverUnavailable(_)));
        assert!(!error.is_retryable());
    }

    #[test]
    fn cancelled_is_not_retryable_and_not_confused_with_a_dead_worker() {
        let error = DownloadError::from(ResolveError::Cancelled);
        assert!(matches!(error, DownloadError::ResolverUnavailable(_)));
        assert!(!error.is_retryable());
        assert_ne!(
            ResolveError::Cancelled.to_string(),
            ResolveError::WorkerGone.to_string()
        );
    }

    #[test]
    fn other_resolve_errors_are_retryable() {
        let causes = [
            ResolveError::GoRejected {
                status: 403,
                body: String::new(),
            },
            ResolveError::BadRedirect,
        ];
        for cause in causes {
            let error = DownloadError::from(cause);
            assert!(matches!(error, DownloadError::Resolve(_)));
            assert!(error.is_retryable());
        }
    }

    #[test]
    fn retryable_errors_follow_the_spec_table() {
        let retryable = [
            DownloadError::Network("x".to_string()),
            DownloadError::Incomplete {
                expected: 10,
                actual: 4,
            },
            DownloadError::UnexpectedBody,
            DownloadError::HttpStatus(429),
            DownloadError::HttpStatus(503),
        ];
        for error in &retryable {
            assert!(error.is_retryable(), "{error} should be retryable");
        }

        let not_retryable = [
            DownloadError::FileRemoved,
            DownloadError::HttpStatus(403),
            DownloadError::HttpStatus(206),
            DownloadError::SizeMismatch {
                expected: 10,
                actual: 12,
            },
            DownloadError::DestinationExists("a".into()),
            DownloadError::Io(std::io::Error::other("x")),
            DownloadError::RetriesExhausted {
                attempts: 5,
                last: Box::new(DownloadError::Network("x".to_string())),
            },
            DownloadError::UntrustedDomain {
                host: "evil.example".to_string(),
            },
        ];
        for error in &not_retryable {
            assert!(!error.is_retryable(), "{error} should not be retryable");
        }
    }

    #[test]
    fn untrusted_domain_resolve_error_becomes_the_download_error() {
        let error = DownloadError::from(ResolveError::UntrustedDomain {
            host: "evil.example".into(),
        });
        assert!(
            matches!(&error, DownloadError::UntrustedDomain { host } if host == "evil.example")
        );
        assert!(!error.is_retryable());
        assert_eq!(error.to_string(), "untrusted domain: evil.example");
    }

    #[test]
    fn untrusted_domain_is_not_swallowed_by_the_catch_all_resolve_arm() {
        let error = DownloadError::from(ResolveError::UntrustedDomain {
            host: "evil.example".into(),
        });
        assert!(!matches!(error, DownloadError::Resolve(_)));
    }
}
