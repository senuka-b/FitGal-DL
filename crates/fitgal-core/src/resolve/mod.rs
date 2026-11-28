//! Turning a `fuckingfast.co` page link into a direct download URL.
//!
//! The site hides the real file URL behind a Cloudflare Turnstile check, so a
//! resolver needs a real browser. [`LinkResolver`] is the interface the rest of
//! the app uses; [`ChromeResolver`] is the implementation that drives an
//! installed Chromium-family browser. Other implementations (for example an
//! embedded webview, experiment E3) can be swapped in behind the same trait.

pub mod chrome;
pub mod lazy;

use tokio::sync::watch;
use url::Url;

use crate::error::ResolveError;
use crate::links::ParsedLink;

pub use chrome::{ChromeOptions, ChromeResolver, find_browser};
pub use lazy::{BrowserLauncher, ChromeLauncher, LazyResolver};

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

    /// Gives the resolver a channel to say "a human must click now".
    ///
    /// A resolver that can need a click sends `true` when it starts waiting
    /// and `false` when it stops, even if the wait is cancelled. The default
    /// does nothing, so resolvers that never need a click ignore it.
    fn set_waiting_signal(&mut self, _signal: watch::Sender<bool>) {}

    /// Brings the resolver's window on-screen, if it has one. The next
    /// resolution puts it away again. The default does nothing.
    fn show_window(&mut self) -> impl Future<Output = ()> + Send {
        async {}
    }
}

/// Everything the downloader needs to fetch the file (requirements §15 C3).
///
/// `Debug` is written by hand below, so printing a `Resolved` never shows the
/// secret part of the URL or any cookie value.
#[derive(Clone)]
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

/// One cookie copied out of the browser. `Debug` (below) hides the value.
#[derive(Clone)]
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

impl std::fmt::Debug for Resolved {
    /// Shows only the host of the direct URL; its path is the secret.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Resolved")
            .field("direct_url_host", &self.direct_url.host_str())
            .field("cookies", &self.cookies)
            .field("user_agent", &self.user_agent)
            .field("click_needed", &self.click_needed)
            .finish()
    }
}

impl std::fmt::Debug for BrowserCookie {
    /// Shows everything except the value.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BrowserCookie")
            .field("name", &self.name)
            .field("value", &"<redacted>")
            .field("domain", &self.domain)
            .field("path", &self.path)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie() -> BrowserCookie {
        BrowserCookie {
            name: "cf_clearance".to_string(),
            value: "cookie-secret".to_string(),
            domain: ".fuckingfast.co".to_string(),
            path: "/".to_string(),
        }
    }

    #[test]
    fn cookie_debug_hides_the_value() {
        let printed: String = format!("{:?}", cookie());
        assert!(printed.contains("cf_clearance"));
        assert!(!printed.contains("cookie-secret"));
    }

    #[test]
    fn resolved_debug_hides_the_url_path_and_cookie_values() {
        let resolved = Resolved {
            direct_url: Url::parse("https://dl.fuckingfast.co/dl/url-secret").unwrap(),
            cookies: vec![cookie()],
            user_agent: "Mozilla/5.0".to_string(),
            click_needed: false,
        };
        let printed: String = format!("{resolved:?}");
        assert!(printed.contains("dl.fuckingfast.co"));
        assert!(!printed.contains("url-secret"));
        assert!(!printed.contains("cookie-secret"));
    }
}
