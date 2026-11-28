//! The default [`HttpFetcher`]: one `reqwest` client.
//!
//! Two choices are worth knowing:
//!
//! - **Cookies are sent by hand.** The client has no cookie jar. Each request
//!   carries only the browser cookies that match its URL ([`cookie_header`]),
//!   so a cookie never leaks to a host or path it was not set for.
//! - **Errors never contain the URL.** The URL's path is secret, so
//!   [`network_error`] strips it before the error text is stored or logged.
//! - **Redirects are checked.** Each hop must pass the trusted-host check, or
//!   the fetch fails with `UntrustedDomain`.

use std::time::Duration;

use futures::StreamExt;
use reqwest::header::{
    CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, COOKIE, HeaderValue, RANGE, USER_AGENT,
};
use url::Url;

use super::{FetchRequest, FetchResponse, HttpFetcher};
use crate::error::DownloadError;
use crate::resolve::BrowserCookie;
use crate::trust::{self, Untrusted};

/// How long to wait for the TCP/TLS connection. There is deliberately no total
/// timeout: a large file legitimately takes hours.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// The most redirect hops a download follows before giving up.
const MAX_REDIRECTS: usize = 10;

/// An [`HttpFetcher`] backed by `reqwest`. Cloning is cheap: the clones share
/// one connection pool, so the queue gives each download its own clone.
#[derive(Clone)]
pub struct ReqwestFetcher {
    client: reqwest::Client,
}

impl ReqwestFetcher {
    /// One client: connect timeout 15 s, no cookie jar, no fixed User-Agent,
    /// and every redirect hop checked against the trusted-host list.
    pub fn new() -> Result<ReqwestFetcher, DownloadError> {
        ReqwestFetcher::with_redirect_check(trust::check_trusted)
    }

    /// Like [`ReqwestFetcher::new`] but with a caller-chosen redirect check.
    ///
    /// It exists so tests can trust `127.0.0.1`; production code uses `new()`.
    /// The check runs on every redirect target, never on the first request.
    pub fn with_redirect_check(
        check: fn(&Url) -> Result<(), Untrusted>,
    ) -> Result<ReqwestFetcher, DownloadError> {
        // A custom policy replaces reqwest's own limit, so enforce 10 hops here.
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
            .connect_timeout(CONNECT_TIMEOUT)
            // The direct URL's path is secret, so it must not be sent as the Referer on a redirect.
            .referer(false)
            .redirect(policy)
            .build()
            .map_err(network_error)?;
        Ok(ReqwestFetcher { client })
    }
}

impl HttpFetcher for ReqwestFetcher {
    async fn fetch(&self, request: FetchRequest<'_>) -> Result<FetchResponse, DownloadError> {
        let mut builder: reqwest::RequestBuilder = self.client.get(request.url.clone());
        if let Some(start) = request.start {
            builder = builder.header(RANGE, format!("bytes={start}-"));
        }
        if !request.user_agent.is_empty() {
            builder = builder.header(USER_AGENT, request.user_agent);
        }
        if let Some(cookie) = cookie_header(request.cookies, request.url) {
            match HeaderValue::from_str(&cookie) {
                Ok(mut value) => {
                    // Sensitive: HTTP libraries then keep it out of debug output.
                    value.set_sensitive(true);
                    builder = builder.header(COOKIE, value);
                }
                Err(_) => {
                    tracing::warn!("skipping the Cookie header: a cookie is not valid header text")
                }
            }
        }

        let response: reqwest::Response = match builder.send().await {
            Ok(response) => response,
            Err(error) => {
                if let Some(untrusted) = untrusted_in(&error) {
                    tracing::warn!(host = %untrusted.host, "untrusted domain rejected");
                    return Err(DownloadError::UntrustedDomain {
                        host: untrusted.host.clone(),
                    });
                }
                return Err(network_error(error));
            }
        };

        let status: u16 = response.status().as_u16();
        let content_length: Option<u64> =
            header_text(&response, CONTENT_LENGTH).and_then(|text| text.trim().parse::<u64>().ok());
        let content_range: Option<String> = header_text(&response, CONTENT_RANGE);
        let content_type: Option<String> = header_text(&response, CONTENT_TYPE);
        let body = response
            .bytes_stream()
            .map(|chunk| chunk.map_err(network_error));

        Ok(FetchResponse {
            status,
            content_length,
            content_range,
            content_type,
            body: Box::pin(body),
        })
    }
}

/// A response header as text, or `None` if it is missing or not valid text.
fn header_text(response: &reqwest::Response, name: reqwest::header::HeaderName) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

/// The [`Untrusted`] rejection that stopped a redirect, if `error` carries one.
///
/// Walks the `source()` chain; reads nothing else, so no URL is exposed.
fn untrusted_in(error: &reqwest::Error) -> Option<&Untrusted> {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(error);
    while let Some(inner) = cause {
        if let Some(untrusted) = inner.downcast_ref::<Untrusted>() {
            return Some(untrusted);
        }
        cause = inner.source();
    }
    None
}

/// Turns a reqwest error into `Network`, URL removed (decision 9).
///
/// The text is the error's own message followed by each cause in its `source()`
/// chain, joined with ": ", because reqwest's top-level message alone is
/// just "error sending request" and the real reason is in the causes.
pub(crate) fn network_error(error: reqwest::Error) -> DownloadError {
    let error: reqwest::Error = error.without_url();
    let mut text: String = error.to_string();
    let mut cause: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(&error);
    while let Some(inner) = cause {
        text.push_str(": ");
        text.push_str(&inner.to_string());
        cause = inner.source();
    }
    DownloadError::Network(text)
}

/// `name=value; name=value` for the cookies that match `url`, or None if none match.
fn cookie_header(cookies: &[BrowserCookie], url: &Url) -> Option<String> {
    let host: &str = url.host_str()?;
    let path: &str = url.path();
    let pairs: Vec<String> = cookies
        .iter()
        .filter(|cookie| cookie_matches(cookie, host, path))
        .map(|cookie| format!("{}={}", cookie.name, cookie.value))
        .collect();
    if pairs.is_empty() {
        None
    } else {
        Some(pairs.join("; "))
    }
}

/// Host: exact match, or for a domain starting with '.', the bare domain or any host ending in it.
/// Path: equal, or a prefix that ends with '/' or is followed by '/' in the request path.
fn cookie_matches(cookie: &BrowserCookie, host: &str, path: &str) -> bool {
    host_matches(&cookie.domain, host) && path_matches(&cookie.path, path)
}

/// The host half of [`cookie_matches`]. Hosts are compared ignoring case.
fn host_matches(domain: &str, host: &str) -> bool {
    match domain.strip_prefix('.') {
        // ".example.com" covers "example.com" and "x.example.com", but not
        // "evilexample.com": the suffix must start at a dot boundary.
        Some(bare) => {
            host.eq_ignore_ascii_case(bare)
                || host.len() > bare.len()
                    && host.as_bytes()[host.len() - bare.len() - 1] == b'.'
                    && host.as_bytes()[host.len() - bare.len()..]
                        .eq_ignore_ascii_case(bare.as_bytes())
        }
        None => host.eq_ignore_ascii_case(domain),
    }
}

/// The path half of [`cookie_matches`].
fn path_matches(cookie_path: &str, request_path: &str) -> bool {
    if cookie_path == request_path {
        return true;
    }
    match request_path.strip_prefix(cookie_path) {
        Some(rest) => cookie_path.ends_with('/') || rest.starts_with('/'),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn cookie(name: &str, value: &str, domain: &str, path: &str) -> BrowserCookie {
        BrowserCookie {
            name: name.to_string(),
            value: value.to_string(),
            domain: domain.to_string(),
            path: path.to_string(),
        }
    }

    #[test]
    fn cookie_for_the_exact_host_is_sent() {
        let c = cookie("a", "1", "dl.fuckingfast.co", "/");
        assert!(cookie_matches(&c, "dl.fuckingfast.co", "/x"));
    }

    #[test]
    fn dot_domain_cookie_covers_the_domain_and_subdomains() {
        let c = cookie("a", "1", ".fuckingfast.co", "/");
        assert!(cookie_matches(&c, "fuckingfast.co", "/"));
        assert!(cookie_matches(&c, "dl.fuckingfast.co", "/"));
        assert!(!cookie_matches(&c, "evilfuckingfast.co", "/"));
    }

    #[test]
    fn cookie_for_another_host_is_left_out() {
        let other = cookie("a", "1", "example.com", "/");
        assert!(!cookie_matches(&other, "dl.fuckingfast.co", "/"));
        let bare = cookie("a", "1", "fuckingfast.co", "/");
        assert!(!cookie_matches(&bare, "dl.fuckingfast.co", "/"));
    }

    #[test]
    fn cookie_path_must_be_a_path_prefix() {
        let c = cookie("a", "1", "h", "/dl");
        assert!(cookie_matches(&c, "h", "/dl"));
        assert!(cookie_matches(&c, "h", "/dl/abc"));
        assert!(!cookie_matches(&c, "h", "/dlx"));
        assert!(!cookie_matches(&c, "h", "/"));
        let root = cookie("a", "1", "h", "/");
        assert!(cookie_matches(&root, "h", "/anything"));
    }

    #[test]
    fn cookie_header_joins_matching_cookies() {
        let url = Url::parse("https://dl.fuckingfast.co/x").unwrap();
        let cookies = [
            cookie("a", "1", "dl.fuckingfast.co", "/"),
            cookie("b", "2", ".fuckingfast.co", "/"),
            cookie("c", "3", "example.com", "/"),
        ];
        assert_eq!(cookie_header(&cookies, &url), Some("a=1; b=2".to_string()));
        assert_eq!(cookie_header(&cookies[2..], &url), None);
    }

    #[tokio::test]
    async fn request_carries_cookie_user_agent_and_range() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/dl/file"))
            .and(header("cookie", "cf_clearance=abc"))
            .and(header("user-agent", "FitGalTest/1.0"))
            .and(header("range", "bytes=4-"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", "bytes 4-9/10")
                    .set_body_bytes(b"456789".to_vec()),
            )
            .mount(&server)
            .await;
        let url = Url::parse(&format!("{}/dl/file", server.uri())).unwrap();
        let cookies = [
            cookie("cf_clearance", "abc", "127.0.0.1", "/"),
            cookie("other", "zzz", "example.com", "/"),
        ];
        let fetcher = ReqwestFetcher::new().unwrap();
        let response = fetcher
            .fetch(FetchRequest {
                url: &url,
                cookies: &cookies,
                user_agent: "FitGalTest/1.0",
                start: Some(4),
            })
            .await
            .unwrap();
        assert_eq!(response.status, 206);
        assert_eq!(response.content_range.as_deref(), Some("bytes 4-9/10"));
        assert_eq!(response.content_length, Some(6));
        let mut body: Vec<u8> = Vec::new();
        let mut stream = response.body;
        while let Some(chunk) = stream.next().await {
            body.extend_from_slice(&chunk.unwrap());
        }
        assert_eq!(body, b"456789");
    }

    #[tokio::test]
    async fn fresh_request_sends_no_range_header() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"x".to_vec()))
            .mount(&server)
            .await;
        let url = Url::parse(&format!("{}/f", server.uri())).unwrap();
        let fetcher = ReqwestFetcher::new().unwrap();
        fetcher
            .fetch(FetchRequest {
                url: &url,
                cookies: &[],
                user_agent: "",
                start: None,
            })
            .await
            .unwrap();
        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1);
        assert!(!received[0].headers.contains_key("range"));
    }

    #[tokio::test]
    async fn network_error_text_hides_the_url() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let url = Url::parse(&format!("http://127.0.0.1:{port}/dl/secret-path")).unwrap();
        let fetcher = ReqwestFetcher::new().unwrap();
        let result = fetcher
            .fetch(FetchRequest {
                url: &url,
                cookies: &[],
                user_agent: "",
                start: None,
            })
            .await;
        let Err(error) = result else {
            panic!("the connection should have been refused");
        };
        let DownloadError::Network(text) = &error else {
            panic!("expected a Network error");
        };
        assert!(!text.contains("secret-path"));
        assert!(!format!("{error:?}").contains("secret-path"));
        // The cause chain (e.g. "connection refused") must be included.
        assert!(text.contains(": "), "no cause in {text:?}");
    }

    /// Accepts `127.0.0.1` on any port and scheme; rejects every other host.
    fn allow_local(url: &Url) -> Result<(), Untrusted> {
        if url.host_str() == Some("127.0.0.1") {
            Ok(())
        } else {
            Err(Untrusted {
                host: url.host_str().unwrap_or("(none)").to_owned(),
            })
        }
    }

    fn request(url: &Url) -> FetchRequest<'_> {
        FetchRequest {
            url,
            cookies: &[],
            user_agent: "",
            start: None,
        }
    }

    async fn redirect_to(server: &MockServer, from: &str, location: &str) {
        Mock::given(method("GET"))
            .and(path(from))
            .respond_with(ResponseTemplate::new(302).insert_header("location", location))
            .mount(server)
            .await;
    }

    async fn ok_at(server: &MockServer, at: &str) {
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"0123456789".to_vec()))
            .mount(server)
            .await;
    }

    #[tokio::test]
    async fn a_redirect_to_an_untrusted_host_fails_without_retry_and_is_never_requested() {
        let a = MockServer::start().await;
        let b = MockServer::start().await;
        redirect_to(&a, "/dl/file", &format!("{}/dl/file", b.uri())).await;
        ok_at(&b, "/dl/file").await;
        let url = Url::parse(&format!("{}/dl/file", a.uri())).unwrap();
        let fetcher = ReqwestFetcher::new().unwrap();
        let Err(error) = fetcher.fetch(request(&url)).await else {
            panic!("the redirect should have been rejected");
        };
        let DownloadError::UntrustedDomain { host } = &error else {
            panic!("expected UntrustedDomain, got {error:?}");
        };
        assert_eq!(host, "127.0.0.1 (not https)");
        assert!(!error.is_retryable());
        for text in [format!("{error:?}"), error.to_string()] {
            assert!(!text.contains("/dl/file"), "{text}");
            assert!(!text.contains("secret"), "{text}");
        }
        assert_eq!(b.received_requests().await.unwrap().len(), 0);
        assert_eq!(a.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_redirect_to_a_trusted_host_is_followed() {
        let a = MockServer::start().await;
        redirect_to(&a, "/dl/file", "/dl/real").await;
        ok_at(&a, "/dl/real").await;
        let url = Url::parse(&format!("{}/dl/file", a.uri())).unwrap();
        let fetcher = ReqwestFetcher::with_redirect_check(allow_local).unwrap();
        let response = fetcher.fetch(request(&url)).await.unwrap();
        assert_eq!(response.status, 200);
        let mut body: Vec<u8> = Vec::new();
        let mut stream = response.body;
        while let Some(chunk) = stream.next().await {
            body.extend_from_slice(&chunk.unwrap());
        }
        assert_eq!(body, b"0123456789");
        assert_eq!(a.received_requests().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_redirect_to_another_host_the_check_allows_is_followed_across_servers() {
        let a = MockServer::start().await;
        let b = MockServer::start().await;
        redirect_to(&a, "/dl/file", &format!("{}/dl/real", b.uri())).await;
        ok_at(&b, "/dl/real").await;
        let url = Url::parse(&format!("{}/dl/file", a.uri())).unwrap();
        let fetcher = ReqwestFetcher::with_redirect_check(allow_local).unwrap();
        let response = fetcher.fetch(request(&url)).await.unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(b.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_later_hop_to_an_untrusted_host_is_still_rejected() {
        let a = MockServer::start().await;
        let b = MockServer::start().await;
        let b_port = b.address().port();
        redirect_to(&a, "/dl/file", "/hop").await;
        redirect_to(&a, "/hop", &format!("http://localhost:{b_port}/dl/file")).await;
        ok_at(&b, "/dl/file").await;
        let url = Url::parse(&format!("{}/dl/file", a.uri())).unwrap();
        let fetcher = ReqwestFetcher::with_redirect_check(allow_local).unwrap();
        let Err(error) = fetcher.fetch(request(&url)).await else {
            panic!("the second hop should have been rejected");
        };
        let DownloadError::UntrustedDomain { host } = &error else {
            panic!("expected UntrustedDomain, got {error:?}");
        };
        assert!(host.starts_with("localhost"), "{host}");
        assert_eq!(b.received_requests().await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn a_redirect_loop_ends_in_a_network_error_after_the_hop_limit() {
        let a = MockServer::start().await;
        redirect_to(&a, "/loop", "/loop").await;
        let url = Url::parse(&format!("{}/loop", a.uri())).unwrap();
        let fetcher = ReqwestFetcher::with_redirect_check(allow_local).unwrap();
        let Err(error) = fetcher.fetch(request(&url)).await else {
            panic!("the loop should have failed");
        };
        assert!(matches!(error, DownloadError::Network(_)), "{error:?}");
        assert!(error.is_retryable());
        assert!(a.received_requests().await.unwrap().len() <= 12);
    }
}
