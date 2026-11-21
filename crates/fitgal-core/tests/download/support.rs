//! Helpers shared by the download tests.

use bytes::Bytes;
use fitgal_core::DownloadError;
use fitgal_core::download::{Destination, FetchRequest, FetchResponse, HttpFetcher};
use fitgal_core::resolve::Resolved;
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
