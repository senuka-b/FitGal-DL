//! Helpers shared by the download tests.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use bytes::Bytes;
use fitgal_core::download::{Destination, FetchRequest, FetchResponse, HttpFetcher, RetryPolicy};
use fitgal_core::links::{ParsedLink, parse_link};
use fitgal_core::resolve::{LinkResolver, Resolved};
use fitgal_core::{DownloadError, ResolveError};
use futures::StreamExt;
use futures::stream;
use tempfile::TempDir;
use url::Url;
use wiremock::MockServer;

/// The ten bytes most tests download.
pub const CONTENT: &[u8] = b"0123456789";

/// `<dir>/game/file.bin`; the folder does not exist yet, and no total is known.
pub fn destination(dir: &TempDir) -> Destination {
    Destination {
        folder: dir.path().join("game"),
        filename: "file.bin".to_string(),
        known_total: None,
        restart_on_size_change: false,
    }
}

/// A resolution that points at the mock server's `/dl/file`.
pub fn resolved_for(server: &MockServer) -> Resolved {
    Resolved {
        direct_url: Url::parse(&format!("{}/dl/file", server.uri())).unwrap(),
        cookies: Vec::new(),
        user_agent: "FitGalTest/1.0".to_string(),
        click_needed: false,
    }
}

/// A resolution for tests whose fetcher never touches the network.
pub fn fake_resolved() -> Resolved {
    Resolved {
        direct_url: Url::parse("https://dl.example.invalid/dl/file").unwrap(),
        cookies: Vec::new(),
        user_agent: "FitGalTest/1.0".to_string(),
        click_needed: false,
    }
}

/// Matches a request that has no `Range` header.
pub fn no_range() -> impl wiremock::Match {
    |request: &wiremock::Request| !request.headers.contains_key("range")
}

/// Replies 206 "bytes 0-9/10", sends `first_chunk`, then never sends anything again.
pub struct StallingFetcher {
    pub first_chunk: &'static [u8],
}

impl HttpFetcher for StallingFetcher {
    async fn fetch(&self, _request: FetchRequest<'_>) -> Result<FetchResponse, DownloadError> {
        let first: Result<Bytes, DownloadError> = Ok(Bytes::from_static(self.first_chunk));
        let body = stream::iter([first]).chain(stream::pending());
        Ok(FetchResponse {
            status: 206,
            content_length: None,
            content_range: Some("bytes 0-9/10".to_string()),
            content_type: None,
            body: Box::pin(body),
        })
    }
}

/// Never answers the request, like a host that accepts the connection and goes silent.
pub struct HangingFetcher;

impl HttpFetcher for HangingFetcher {
    async fn fetch(&self, _request: FetchRequest<'_>) -> Result<FetchResponse, DownloadError> {
        std::future::pending().await
    }
}

/// Creates `final_path` while the request is in flight, then answers 206 "bytes 4-9/10".
/// Stands in for another process finishing the same file mid-download.
pub struct FinalFileAppearsFetcher {
    pub final_path: PathBuf,
}

impl HttpFetcher for FinalFileAppearsFetcher {
    async fn fetch(&self, _request: FetchRequest<'_>) -> Result<FetchResponse, DownloadError> {
        std::fs::write(&self.final_path, b"old").unwrap();
        let chunk: Result<Bytes, DownloadError> = Ok(Bytes::from_static(b"456789"));
        Ok(FetchResponse {
            status: 206,
            content_length: None,
            content_range: Some("bytes 4-9/10".to_string()),
            content_type: None,
            body: Box::pin(stream::iter([chunk])),
        })
    }
}

/// Answers 503 to the first `failures` requests, then 200 with `CONTENT`.
///
/// It never touches the network, so tests can run on tokio's paused clock
/// (real sockets and a paused clock trigger the engine's 30 s stall timeout).
pub struct FlakyFetcher {
    pub failures: u32,
    requests: AtomicU32,
}

impl FlakyFetcher {
    pub fn failing_first(failures: u32) -> FlakyFetcher {
        FlakyFetcher {
            failures,
            requests: AtomicU32::new(0),
        }
    }
}

impl HttpFetcher for FlakyFetcher {
    async fn fetch(&self, _request: FetchRequest<'_>) -> Result<FetchResponse, DownloadError> {
        let seen: u32 = self.requests.fetch_add(1, Ordering::SeqCst);
        let (status, body): (u16, &'static [u8]) = if seen < self.failures {
            (503, b"")
        } else {
            (200, CONTENT)
        };
        let chunk: Result<Bytes, DownloadError> = Ok(Bytes::from_static(body));
        Ok(FetchResponse {
            status,
            content_length: Some(body.len() as u64),
            content_range: None,
            content_type: None,
            body: Box::pin(stream::iter([chunk])),
        })
    }
}

/// A `LinkResolver` for tests. Counts calls; returns its scripted errors
/// first, then a `Resolved` for the mock server (or never answers).
pub struct FakeResolver {
    /// How many times `resolve` was called.
    pub calls: u32,
    errors: VecDeque<ResolveError>,
    /// `None` means the resolver never answers.
    answer: Option<Resolved>,
}

impl FakeResolver {
    /// Always answers with a `Resolved` that points at the mock server.
    pub fn pointing_at(server: &MockServer) -> FakeResolver {
        FakeResolver {
            calls: 0,
            errors: VecDeque::new(),
            answer: Some(resolved_for(server)),
        }
    }

    /// Fails the first call with `error`, then behaves like `pointing_at`.
    pub fn failing_first_with(error: ResolveError, server: &MockServer) -> FakeResolver {
        FakeResolver {
            errors: VecDeque::from([error]),
            ..FakeResolver::pointing_at(server)
        }
    }

    /// Never answers, like a resolver waiting for a Cloudflare click.
    pub fn hanging() -> FakeResolver {
        FakeResolver {
            calls: 0,
            errors: VecDeque::new(),
            answer: None,
        }
    }
}

impl LinkResolver for FakeResolver {
    async fn resolve(&mut self, _link: &ParsedLink) -> Result<Resolved, ResolveError> {
        self.calls += 1;
        if let Some(error) = self.errors.pop_front() {
            return Err(error);
        }
        match &self.answer {
            Some(resolved) => Ok(resolved.clone()),
            None => std::future::pending().await,
        }
    }
}

/// Five attempts with waits of a millisecond or so, so retry tests run fast.
pub fn tiny_policy() -> RetryPolicy {
    RetryPolicy {
        max_attempts: 5,
        base: Duration::from_millis(1),
        cap: Duration::from_millis(10),
    }
}

/// The link every retry test downloads.
pub fn link() -> ParsedLink {
    parse_link("https://fuckingfast.co/abc123#file.bin").unwrap()
}
