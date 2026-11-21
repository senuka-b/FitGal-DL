//! Turning a `fuckingfast.co` page link into a direct download URL.
//!
//! The site hides the real file URL behind a Cloudflare Turnstile check, so a
//! resolver needs a real browser. [`LinkResolver`] is the interface the rest of
//! the app uses; [`ChromeResolver`] is the implementation that drives an
//! installed Chromium-family browser. Other implementations (for example an
//! embedded webview, experiment E3) can be swapped in behind the same trait.

pub mod chrome;

use url::Url;

use crate::error::ResolveError;
use crate::links::ParsedLink;

pub use chrome::{ChromeOptions, ChromeResolver, find_browser};

/// Anything that can turn a page link into a direct download.
pub trait LinkResolver {
    /// Resolves one link. Takes `&mut self` because a resolver drives one
    /// browser tab, so only one resolution can run at a time.
    ///
    /// The returned future is `Send`, so a resolution can run inside a
    /// `tokio::spawn`ed task.
    fn resolve(
        &mut self,
        link: &ParsedLink,
    ) -> impl Future<Output = Result<Resolved, ResolveError>> + Send;
}

/// Everything the downloader needs to fetch the file (requirements §15 C3).
#[derive(Debug, Clone)]
pub struct Resolved {
    /// The direct file URL from the `Hx-Redirect` header. Short-lived; never saved to disk.
    pub direct_url: Url,
    /// Every cookie in the browser, so the HTTP client looks like the same visitor.
    pub cookies: Vec<BrowserCookie>,
    /// The browser's `navigator.userAgent`, sent with each download request.
    pub user_agent: String,
    /// True if Cloudflare needed a human click during this resolution.
    pub click_needed: bool,
}

/// One cookie copied out of the browser.
#[derive(Debug, Clone)]
pub struct BrowserCookie {
    /// Cookie name, e.g. `cf_clearance`.
    pub name: String,
    /// Cookie value. Secret: never print or log it.
    pub value: String,
    /// Domain the cookie belongs to. A leading `.` means "this domain and its subdomains".
    pub domain: String,
    /// URL path prefix the cookie applies to, usually `/`.
    pub path: String,
}
