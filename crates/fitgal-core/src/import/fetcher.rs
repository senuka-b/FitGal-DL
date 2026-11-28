//! Fetching a FitGirl post or paste over the network.
//!
//! The rules that keep this safe:
//!
//! - **Every URL is checked.** The first URL and every redirect hop go
//!   through the same check (the page-host allowlist in production), so a
//!   redirect can never lead the app to another host.
//! - **Limits.** 20 s per request, a 4 MiB body (checked while streaming, and
//!   early from `Content-Length`), and 5 redirect hops.
//! - **Nothing secret is logged.** A failure logs the host and the error kind
//!   only; the path, the paste id and the paste key never reach a log or an
//!   error message. The key (the URL fragment) is never sent either.
//!
//! A post's cover picture ([`PageFetcher::fetch_cover`]) follows the same
//! page rules for the post itself. The picture is fetched with its own rule:
//! `https` and a domain name on every hop (see
//! [`crate::trust::check_image_trusted`]), at most 5 MiB, and only a PNG,
//! JPEG, WebP or GIF, judged by the file's first bytes, not by what the host
//! claims.

use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use reqwest::header::{CONTENT_LENGTH, HeaderMap, HeaderName, HeaderValue};
use serde::Serialize;
use serde_json::Value;
use url::Url;

use self::browse::BrowseState;
use super::ImportError;
use super::paste::{decrypt_paste, paste_links};
use super::post::{PASTE_HOST, post_image_url, post_links, post_paste_link};
use crate::trust::{self, Untrusted};

mod browse;

pub use crate::browse::BrowseImage;
use crate::browse::{PostCard, PostDetail};

/// How long one request may take, redirects and body included.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

/// The largest page or paste response we read, in bytes.
pub(super) const MAX_BODY_BYTES: u64 = 4 * 1024 * 1024;

/// The most redirect hops a page fetch follows.
const MAX_REDIRECTS: usize = 5;

/// The largest cover picture we read, in bytes.
const MAX_IMAGE_BYTES: u64 = 5 * 1024 * 1024;

/// A cover picture fetched from a post: its bytes and a file extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverImage {
    /// The picture, at most 5 MiB.
    pub bytes: Vec<u8>,
    /// `png`, `jpg`, `webp` or `gif`, from the bytes themselves.
    pub ext: &'static str,
}

/// What importing a page gives: the download links and, for a post page, its
/// card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageImport {
    /// The `fuckingfast.co` links, in page order.
    pub links: Vec<String>,
    /// The post's card, when the page is a post with a body to read. A paste
    /// has none.
    pub card: Option<PostCard>,
}

/// The header that makes the paste site answer with JSON instead of HTML.
const PASTE_HEADER: HeaderName = HeaderName::from_static("x-requested-with");
const PASTE_HEADER_VALUE: HeaderValue = HeaderValue::from_static("JSONHttpRequest");

/// A paste id is this many hex characters.
const PASTE_ID_LEN: usize = 16;

/// The two kinds of page the importer reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PageKind {
    /// A FitGirl post (a page on `fitgirl-repacks.site`).
    Post,
    /// A paste on `paste.fitgirl-repacks.site`.
    Paste,
}

/// Which kind of page `url` is, judged by its shape alone (no network).
///
/// A paste has the paste host, a 16-character hex id as its query and a
/// non-empty fragment (the key). A post is any other host with a path past
/// `/`. Anything else is `None`.
pub fn page_kind(url: &Url) -> Option<PageKind> {
    if url.host_str() == Some(PASTE_HOST) {
        let id_ok: bool = url.query().is_some_and(is_paste_id);
        let key_ok: bool = url.fragment().is_some_and(|key: &str| !key.is_empty());
        return (id_ok && key_ok).then_some(PageKind::Paste);
    }
    (url.path() != "/").then_some(PageKind::Post)
}

/// True for exactly 16 hex characters.
fn is_paste_id(text: &str) -> bool {
    text.len() == PASTE_ID_LEN && text.bytes().all(|byte: u8| byte.is_ascii_hexdigit())
}

/// Fetches pages and pastes. Cloning is cheap: clones share one connection
/// pool.
#[derive(Clone)]
pub struct PageFetcher {
    client: reqwest::Client,
    check: fn(&Url) -> Result<(), Untrusted>,
    /// Fetches cover pictures; its redirects go through `image_check`.
    image_client: reqwest::Client,
    image_check: fn(&Url) -> Result<(), Untrusted>,
    /// Where paste requests really go. `None` in production (the paste URL
    /// itself); tests point it at a mock server.
    paste_origin: Option<Url>,
    /// Where browse (REST) requests really go. `None` in production (the
    /// FitGirl site); tests point it at a mock server.
    rest_origin: Option<Url>,
    /// The browse caches and request limits, shared by every clone.
    browse: Arc<BrowseState>,
}

impl PageFetcher {
    /// A fetcher that only talks to the FitGirl page hosts over `https`.
    pub fn new() -> Result<PageFetcher, ImportError> {
        PageFetcher::with_check(trust::check_page_trusted)
    }

    /// Like [`PageFetcher::new`] but with a caller-chosen check, used for the
    /// first URL and for every redirect hop. Tests use it to trust a local
    /// server; production code uses `new()`.
    pub fn with_check(
        check: fn(&Url) -> Result<(), Untrusted>,
    ) -> Result<PageFetcher, ImportError> {
        PageFetcher::with_checks(check, trust::check_image_trusted)
    }

    /// Like [`PageFetcher::with_check`], with a separate check for cover
    /// pictures. For tests only: they trust a local `http` server for both.
    #[doc(hidden)]
    pub fn with_checks(
        check: fn(&Url) -> Result<(), Untrusted>,
        image_check: fn(&Url) -> Result<(), Untrusted>,
    ) -> Result<PageFetcher, ImportError> {
        Ok(PageFetcher {
            client: build_client(check)?,
            check,
            image_client: build_client(image_check)?,
            image_check,
            paste_origin: None,
            rest_origin: None,
            browse: Arc::new(BrowseState::new()),
        })
    }

    /// Sends browse requests to `origin` instead of the FitGirl site. For
    /// tests only: the site's address is always the real `https` host, which
    /// a test cannot serve.
    #[doc(hidden)]
    pub fn with_rest_origin(mut self, origin: Url) -> PageFetcher {
        self.rest_origin = Some(origin);
        self
    }

    /// Sends paste requests to `origin` instead of the paste host. For tests
    /// only: a paste link is always the real `https` paste host, which a test
    /// cannot serve.
    #[doc(hidden)]
    pub fn with_paste_origin(mut self, origin: Url) -> PageFetcher {
        self.paste_origin = Some(origin);
        self
    }

    /// The `fuckingfast.co` links of a post or paste, in page order, and the
    /// post's card when the page has one.
    ///
    /// A paste-host URL is read as a paste (no card); any other URL as a post,
    /// which falls back to the paste it links to when it lists nothing itself.
    /// The card stays the post's when the paste supplies the links.
    pub async fn fetch(&self, url: &Url) -> Result<PageImport, ImportError> {
        let result: Result<PageImport, ImportError> = if url.host_str() == Some(PASTE_HOST) {
            self.fetch_paste(url)
                .await
                .map(|links: Vec<String>| PageImport { links, card: None })
        } else {
            self.fetch_post(url).await
        };
        if let Err(error) = &result {
            tracing::warn!(
                host = url.host_str().unwrap_or("(none)"),
                error = error_kind(error),
                "page import failed"
            );
        }
        result
    }

    /// Reads a post: its own links, else the links of the paste it points at.
    async fn fetch_post(&self, url: &Url) -> Result<PageImport, ImportError> {
        let (html, detail): (String, Option<PostDetail>) = self.read_post(url).await?;
        let card: Option<PostCard> = detail.map(|detail: PostDetail| detail.card);
        let links: Vec<String> = post_links(&html);
        if !links.is_empty() {
            return Ok(PageImport { links, card });
        }
        match post_paste_link(&html) {
            Some(paste_url) => Ok(PageImport {
                links: self.fetch_paste(&paste_url).await?,
                card,
            }),
            None => Err(ImportError::NoLinks),
        }
    }

    /// Reads a paste: downloads the encrypted JSON, decrypts it with the key
    /// from the fragment, and picks the links out of the text.
    async fn fetch_paste(&self, url: &Url) -> Result<Vec<String>, ImportError> {
        let (Some(id), Some(key)) = (url.query(), url.fragment()) else {
            return Err(ImportError::UnsupportedPaste("link"));
        };
        if !is_paste_id(id) || key.is_empty() {
            return Err(ImportError::UnsupportedPaste("link"));
        }
        let request_url: Url = self.paste_request_url(url, id);
        let body: Vec<u8> = self.get_body(&request_url, true).await?;
        let json: Value =
            serde_json::from_slice(&body).map_err(|_| ImportError::UnsupportedPaste("response"))?;
        if json["status"].as_u64() != Some(0) {
            return Err(ImportError::PasteGone);
        }

        // Key stretching is CPU heavy, so keep it off the async threads.
        let key: String = key.to_owned();
        let text: String = tokio::task::spawn_blocking(move || decrypt_paste(&json, &key))
            .await
            .map_err(|_| ImportError::DecryptFailed)??;
        let links: Vec<String> = paste_links(&text);
        if links.is_empty() {
            Err(ImportError::NoLinks)
        } else {
            Ok(links)
        }
    }

    /// The URL a paste request is sent to: the id as the query and no
    /// fragment, so the key never leaves the app.
    fn paste_request_url(&self, paste_url: &Url, id: &str) -> Url {
        let mut url: Url = match &self.paste_origin {
            Some(origin) => origin.clone(),
            None => paste_url.clone(),
        };
        url.set_path("/");
        url.set_query(Some(id));
        url.set_fragment(None);
        url
    }

    /// GETs `url` (after the page check) and returns its body, at most 4 MiB.
    async fn get_body(&self, url: &Url, as_paste: bool) -> Result<Vec<u8>, ImportError> {
        (self.check)(url).map_err(|untrusted: Untrusted| ImportError::Untrusted {
            host: untrusted.host,
        })?;
        let mut request: reqwest::RequestBuilder = self.client.get(url.clone());
        if as_paste {
            request = request.header(PASTE_HEADER, PASTE_HEADER_VALUE);
        }
        read_limited(request, MAX_BODY_BYTES).await
    }

    /// The main picture of a FitGirl post, fetched once.
    ///
    /// The post is read like any page import (page host check on every hop, 4
    /// MiB cap); its `og:image`, or else its first entry image, is then
    /// fetched under the image rule (see the module docs). A paste address
    /// has no picture. Errors never carry the picture's address; a failure is
    /// logged with the host and the kind only.
    pub async fn fetch_cover(&self, page: &Url) -> Result<CoverImage, ImportError> {
        let result: Result<CoverImage, ImportError> = self.fetch_cover_inner(page).await;
        if let Err(error) = &result {
            tracing::warn!(
                host = page.host_str().unwrap_or("(none)"),
                error = error_kind(error),
                "page cover failed"
            );
        }
        result
    }

    async fn fetch_cover_inner(&self, page: &Url) -> Result<CoverImage, ImportError> {
        if page.host_str() == Some(PASTE_HOST) {
            return Err(ImportError::NoImage);
        }
        let body: Vec<u8> = self.get_body(page, false).await?;
        let html: String = String::from_utf8_lossy(&body).into_owned();
        let image_url: Url = post_image_url(&html, page).ok_or(ImportError::NoImage)?;
        (self.image_check)(&image_url).map_err(|untrusted: Untrusted| ImportError::Untrusted {
            host: untrusted.host,
        })?;
        let bytes: Vec<u8> =
            read_limited(self.image_client.get(image_url), MAX_IMAGE_BYTES).await?;
        let ext: &'static str = sniff_image(&bytes).ok_or(ImportError::NotAnImage)?;
        Ok(CoverImage { bytes, ext })
    }
}

/// Builds a client whose first request and redirects follow the page rules:
/// every hop goes through `check`, at most [`MAX_REDIRECTS`] hops.
fn build_client(check: fn(&Url) -> Result<(), Untrusted>) -> Result<reqwest::Client, ImportError> {
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if let Err(untrusted) = check(attempt.url()) {
            return attempt.error(untrusted);
        }
        if attempt.previous().len() > MAX_REDIRECTS {
            return attempt.error("too many redirects");
        }
        attempt.follow()
    });
    reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .user_agent(concat!("FitGal-DL/", env!("CARGO_PKG_VERSION")))
        // The paste key is in the URL, so no Referer may carry it.
        .referer(false)
        .redirect(policy)
        .build()
        .map_err(|_| ImportError::Network)
}

/// Sends `request` and reads a 200 body of at most `max` bytes, checked early
/// from `Content-Length` and again while streaming.
async fn read_limited(request: reqwest::RequestBuilder, max: u64) -> Result<Vec<u8>, ImportError> {
    let (_, _, body): (u16, HeaderMap, Vec<u8>) = read_response(request, max, &[200]).await?;
    Ok(body)
}

/// Sends `request` and reads a body of at most `max` bytes, checked early
/// from `Content-Length` and again while streaming. Only a status in
/// `accepted` is read; any other is `Http(status)`. The status and the
/// response headers come back with the body.
async fn read_response(
    request: reqwest::RequestBuilder,
    max: u64,
    accepted: &[u16],
) -> Result<(u16, HeaderMap, Vec<u8>), ImportError> {
    let response: reqwest::Response = request.send().await.map_err(request_error)?;
    let status: u16 = response.status().as_u16();
    if !accepted.contains(&status) {
        return Err(ImportError::Http(status));
    }
    let announced: Option<u64> = response
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|value: &HeaderValue| value.to_str().ok())
        .and_then(|text: &str| text.trim().parse::<u64>().ok());
    if announced.is_some_and(|length: u64| length > max) {
        return Err(ImportError::TooLarge);
    }

    let headers: HeaderMap = response.headers().clone();
    let mut body: Vec<u8> = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(request_error)?;
        if (body.len() + chunk.len()) as u64 > max {
            return Err(ImportError::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok((status, headers, body))
}

/// The extension of a PNG, JPEG, WebP or GIF, judged by its first bytes.
fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

/// Turns a reqwest error into an [`ImportError`] without keeping the URL: a
/// redirect that the check refused becomes `Untrusted`, all else `Network`.
fn request_error(error: reqwest::Error) -> ImportError {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(&error);
    while let Some(inner) = cause {
        if let Some(untrusted) = inner.downcast_ref::<Untrusted>() {
            return ImportError::Untrusted {
                host: untrusted.host.clone(),
            };
        }
        cause = inner.source();
    }
    ImportError::Network
}

/// The variant's name, for logs (the messages may name a host or a field).
fn error_kind(error: &ImportError) -> &'static str {
    match error {
        ImportError::Untrusted { .. } => "untrusted",
        ImportError::Network => "network",
        ImportError::Http(_) => "http",
        ImportError::TooLarge => "too_large",
        ImportError::NoLinks => "no_links",
        ImportError::NoImage => "no_image",
        ImportError::NotAnImage => "not_an_image",
        ImportError::PasteGone => "paste_gone",
        ImportError::UnsupportedPaste(_) => "unsupported_paste",
        ImportError::DecryptFailed => "decrypt_failed",
        ImportError::NotFound => "not_found",
        ImportError::BadResponse => "bad_response",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(text: &str) -> Option<PageKind> {
        page_kind(&Url::parse(text).unwrap())
    }

    #[test]
    fn paste_request_url_has_the_id_and_no_fragment() {
        let fetcher: PageFetcher = PageFetcher::new().unwrap();
        let link: Url =
            Url::parse("https://paste.fitgirl-repacks.site/?4e9d5110a8fd8f09#secretkey").unwrap();
        let request: Url = fetcher.paste_request_url(&link, "4e9d5110a8fd8f09");
        assert_eq!(request.query(), Some("4e9d5110a8fd8f09"));
        assert_eq!(request.fragment(), None);
        assert_eq!(request.host_str(), Some(PASTE_HOST));
        assert!(!request.as_str().contains("secretkey"));
    }

    #[tokio::test]
    async fn a_paste_link_with_a_bad_id_is_refused_without_a_request() {
        // The paste host passes the default check, so a request would reach
        // the network; the bad-id error proves none was attempted.
        let fetcher: PageFetcher = PageFetcher::new().unwrap();
        let link: Url = Url::parse("https://paste.fitgirl-repacks.site/?abc#key").unwrap();
        assert_eq!(
            fetcher.fetch(&link).await.unwrap_err(),
            ImportError::UnsupportedPaste("link")
        );
    }

    #[test]
    fn a_post_url_is_a_post() {
        assert_eq!(
            kind("https://fitgirl-repacks.site/the-last-of-us/"),
            Some(PageKind::Post)
        );
    }

    #[test]
    fn the_site_root_is_nothing() {
        assert_eq!(kind("https://fitgirl-repacks.site/"), None);
    }

    #[test]
    fn a_paste_with_id_and_key_is_a_paste() {
        assert_eq!(
            kind("https://paste.fitgirl-repacks.site/?4e9d5110a8fd8f09#JA22yHwq"),
            Some(PageKind::Paste)
        );
    }

    #[test]
    fn a_paste_without_a_key_is_nothing() {
        assert_eq!(
            kind("https://paste.fitgirl-repacks.site/?4e9d5110a8fd8f09"),
            None
        );
        assert_eq!(
            kind("https://paste.fitgirl-repacks.site/?4e9d5110a8fd8f09#"),
            None
        );
    }

    #[test]
    fn a_paste_with_a_non_hex_id_is_nothing() {
        assert_eq!(
            kind("https://paste.fitgirl-repacks.site/?4e9d5110a8fd8fzz#key"),
            None
        );
        assert_eq!(kind("https://paste.fitgirl-repacks.site/?abc#key"), None);
    }

    #[test]
    fn page_kind_serializes_in_snake_case() {
        assert_eq!(serde_json::to_string(&PageKind::Post).unwrap(), "\"post\"");
        assert_eq!(
            serde_json::to_string(&PageKind::Paste).unwrap(),
            "\"paste\""
        );
    }
}
