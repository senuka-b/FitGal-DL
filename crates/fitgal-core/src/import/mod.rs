//! Reads the `fuckingfast.co` links from a FitGirl post or paste.
//!
//! The pure parts (decrypting a paste, picking links out of text) live apart
//! from the network part, so they can be tested without a network.

pub mod fetcher;
pub mod paste;
pub mod post;

use thiserror::Error;

/// Why importing a FitGirl page or paste failed.
///
/// The messages are shown to the user, so they never carry a path, a paste id
/// or a paste key.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ImportError {
    /// The page, or a redirect on the way to it, is not a trusted page host.
    #[error("untrusted domain: {host}")]
    Untrusted {
        /// The host that was refused.
        host: String,
    },
    /// The request failed or timed out.
    #[error("could not reach the page")]
    Network,
    /// The page answered with a status other than 200.
    #[error("the page answered HTTP {0}")]
    Http(u16),
    /// The page, or the decrypted paste, is over the size cap.
    #[error("the page is too large")]
    TooLarge,
    /// The page holds no `fuckingfast.co` links.
    #[error("no FuckingFast links on this page")]
    NoLinks,
    /// The post has no cover picture.
    #[error("the page has no picture")]
    NoImage,
    /// The picture is not a PNG, JPEG, WebP or GIF.
    #[error("the picture is not a supported image")]
    NotAnImage,
    /// The paste was deleted or has expired.
    #[error("the paste no longer exists")]
    PasteGone,
    /// The paste uses a format this app does not read; the field names which.
    #[error("paste format not supported ({0})")]
    UnsupportedPaste(&'static str),
    /// The key is wrong or the data is damaged.
    #[error("the paste could not be decrypted (wrong key?)")]
    DecryptFailed,
    /// The post is not on the site (the site answered with no post).
    #[error("that post was not found")]
    NotFound,
    /// The site answered, but not in the form we expect.
    #[error("the site answered in an unexpected form")]
    BadResponse,
}
