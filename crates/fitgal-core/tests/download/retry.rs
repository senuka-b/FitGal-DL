//! Tests for `download_file`: the retry loop around `download_once`.

use std::time::Duration;

use fitgal_core::download::{
    DownloadOutcome, Phase, Progress, ReqwestFetcher, RetryPolicy, download_file,
};
use fitgal_core::{DownloadError, ResolveError};
use tempfile::TempDir;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{header, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::{
    CONTENT, FakeResolver, FlakyFetcher, destination, link, no_range, tiny_policy,
};

/// Runs `download_file` with a real fetcher, a fresh token and a fresh channel.
async fn run(
    resolver: &mut FakeResolver,
    dir: &TempDir,
    policy: &RetryPolicy,
) -> Result<DownloadOutcome, DownloadError> {
    let fetcher = ReqwestFetcher::new().unwrap();
    let (sender, _receiver) = watch::channel(Progress::default());
    download_file(
        resolver,
        &fetcher,
        &link(),
        &destination(dir),
        policy,
        &CancellationToken::new(),
        &sender,
    )
    .await
}

/// A 206 reply with the given `Content-Range` and body.
fn partial(content_range: &str, body: &[u8]) -> ResponseTemplate {
    ResponseTemplate::new(206)
        .insert_header("content-range", content_range)
        .set_body_bytes(body.to_vec())
}

/// Cancels `token` after 200 ms, from a background task.
fn cancel_after_200_ms(token: &CancellationToken) {
    let token: CancellationToken = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        token.cancel();
    });
}

#[tokio::test]
async fn early_end_resumes_on_the_next_attempt() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(no_range())
        .respond_with(partial("bytes 0-9/10", b"0123"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(header("range", "bytes=4-"))
        .respond_with(partial("bytes 4-9/10", b"456789"))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let mut resolver = FakeResolver::pointing_at(&server);

    let result = run(&mut resolver, &dir, &tiny_policy()).await;

    assert!(
        matches!(result, Ok(DownloadOutcome::Done { .. })),
        "{result:?}"
    );
    assert_eq!(
        std::fs::read(destination(&dir).final_path()).unwrap(),
        CONTENT
    );
    assert_eq!(resolver.calls, 2);
}

#[tokio::test]
async fn total_changing_between_attempts_is_size_mismatch() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(no_range())
        .respond_with(partial("bytes 0-9/10", b"0123"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(header("range", "bytes=4-"))
        .respond_with(partial("bytes 4-19/20", &[b'x'; 16]))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let mut resolver = FakeResolver::pointing_at(&server);

    let result = run(&mut resolver, &dir, &tiny_policy()).await;

    assert!(
        matches!(
            result,
            Err(DownloadError::SizeMismatch {
                expected: 10,
                actual: 20
            })
        ),
        "{result:?}"
    );
    assert_eq!(resolver.calls, 2);
}

#[tokio::test]
async fn not_found_is_file_removed_without_retry() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let mut resolver = FakeResolver::pointing_at(&server);

    let result = run(&mut resolver, &dir, &tiny_policy()).await;

    assert!(
        matches!(result, Err(DownloadError::FileRemoved)),
        "{result:?}"
    );
    assert_eq!(resolver.calls, 1);
}

#[tokio::test]
async fn removed_link_at_resolve_is_file_removed_without_download() {
    let server = MockServer::start().await;
    let dir = TempDir::new().unwrap();
    let removed = ResolveError::GoRejected {
        status: 404,
        body: "Not Found".to_string(),
    };
    let mut resolver = FakeResolver::failing_first_with(removed, &server);

    let result = run(&mut resolver, &dir, &tiny_policy()).await;

    assert!(
        matches!(result, Err(DownloadError::FileRemoved)),
        "{result:?}"
    );
    assert_eq!(resolver.calls, 1);
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn missing_browser_is_not_retried() {
    let server = MockServer::start().await;
    let dir = TempDir::new().unwrap();
    let mut resolver = FakeResolver::failing_first_with(ResolveError::BrowserNotFound, &server);

    let result = run(&mut resolver, &dir, &tiny_policy()).await;

    assert!(
        matches!(result, Err(DownloadError::ResolverUnavailable(_))),
        "{result:?}"
    );
    assert_eq!(resolver.calls, 1);
}

#[tokio::test(start_paused = true)]
async fn two_server_errors_then_success_after_two_backoffs() {
    // The server only supplies a URL for the resolver; the fake fetcher
    // answers, so the paused clock cannot trip the engine's stall timeout.
    let server = MockServer::start().await;
    let mut resolver = FakeResolver::pointing_at(&server);
    let fetcher = FlakyFetcher::failing_first(2);
    let dir = TempDir::new().unwrap();
    let policy = RetryPolicy {
        max_attempts: 5,
        base: Duration::from_secs(1),
        cap: Duration::from_secs(60),
    };
    let (sender, _receiver) = watch::channel(Progress::default());

    let started = tokio::time::Instant::now();
    let result = download_file(
        &mut resolver,
        &fetcher,
        &link(),
        &destination(&dir),
        &policy,
        &CancellationToken::new(),
        &sender,
    )
    .await;

    assert!(
        matches!(result, Ok(DownloadOutcome::Done { .. })),
        "{result:?}"
    );
    assert_eq!(resolver.calls, 3);
    // Waits of 1 s and 2 s on the paused clock; jitter only adds to them.
    assert!(started.elapsed() >= Duration::from_secs(3));
}

#[tokio::test]
async fn retryable_resolve_error_is_retried() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(CONTENT.to_vec()))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let refused = ResolveError::GoRejected {
        status: 403,
        body: "Forbidden".to_string(),
    };
    let mut resolver = FakeResolver::failing_first_with(refused, &server);

    let result = run(&mut resolver, &dir, &tiny_policy()).await;

    assert!(
        matches!(result, Ok(DownloadOutcome::Done { .. })),
        "{result:?}"
    );
    assert_eq!(resolver.calls, 2);
}

#[tokio::test]
async fn retries_stop_after_max_attempts() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let mut resolver = FakeResolver::pointing_at(&server);

    let result = run(&mut resolver, &dir, &tiny_policy()).await;

    match result {
        Err(DownloadError::RetriesExhausted { attempts, last }) => {
            assert_eq!(attempts, 5);
            assert!(matches!(*last, DownloadError::HttpStatus(503)), "{last:?}");
        }
        other => panic!("expected RetriesExhausted, got {other:?}"),
    }
    assert_eq!(resolver.calls, 5);
}

#[tokio::test]
async fn cancel_during_backoff_returns_cancelled() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let mut resolver = FakeResolver::pointing_at(&server);
    let policy = RetryPolicy {
        max_attempts: 5,
        base: Duration::from_secs(10),
        cap: Duration::from_secs(60),
    };
    let fetcher = ReqwestFetcher::new().unwrap();
    let (sender, _receiver) = watch::channel(Progress::default());
    let cancel = CancellationToken::new();
    cancel_after_200_ms(&cancel);

    let result = timeout(
        Duration::from_secs(1),
        download_file(
            &mut resolver,
            &fetcher,
            &link(),
            &destination(&dir),
            &policy,
            &cancel,
            &sender,
        ),
    )
    .await;

    assert!(
        matches!(result, Ok(Ok(DownloadOutcome::Cancelled { bytes_done: 0 }))),
        "{result:?}"
    );
}

#[tokio::test]
async fn cancel_while_resolving_returns_cancelled() {
    let dir = TempDir::new().unwrap();
    let mut resolver = FakeResolver::hanging();
    let fetcher = ReqwestFetcher::new().unwrap();
    let (sender, _receiver) = watch::channel(Progress::default());
    let cancel = CancellationToken::new();
    cancel_after_200_ms(&cancel);

    let result = timeout(
        Duration::from_secs(1),
        download_file(
            &mut resolver,
            &fetcher,
            &link(),
            &destination(&dir),
            &tiny_policy(),
            &cancel,
            &sender,
        ),
    )
    .await;

    assert!(
        matches!(result, Ok(Ok(DownloadOutcome::Cancelled { bytes_done: 0 }))),
        "{result:?}"
    );
}

/// Records every distinct phase the receiver sees, in order, starting with the current one.
fn record_phases(mut receiver: watch::Receiver<Progress>) -> JoinHandle<Vec<Phase>> {
    tokio::spawn(async move {
        let mut seen: Vec<Phase> = vec![receiver.borrow_and_update().phase];
        while receiver.changed().await.is_ok() {
            let phase: Phase = receiver.borrow_and_update().phase;
            if seen.last() != Some(&phase) {
                seen.push(phase);
            }
        }
        seen
    })
}

/// Runs `download_file` with a fake fetcher that fails `failures` times and
/// returns the phases a listener saw.
async fn phases_seen_with(failures: u32) -> Vec<Phase> {
    let server = MockServer::start().await;
    let mut resolver = FakeResolver::pointing_at(&server);
    let fetcher = FlakyFetcher::failing_first(failures);
    let dir = TempDir::new().unwrap();
    let (sender, receiver) = watch::channel(Progress::default());
    let recorder = record_phases(receiver);

    let result = download_file(
        &mut resolver,
        &fetcher,
        &link(),
        &destination(&dir),
        &tiny_policy(),
        &CancellationToken::new(),
        &sender,
    )
    .await;
    assert!(
        matches!(result, Ok(DownloadOutcome::Done { .. })),
        "{result:?}"
    );

    // Dropping the sender ends the recorder's loop.
    drop(sender);
    recorder.await.unwrap()
}

/// True if `needles` appear in `haystack` in this order (other values may sit between).
fn contains_in_order(haystack: &[Phase], needles: &[Phase]) -> bool {
    let mut remaining = haystack.iter();
    needles
        .iter()
        .all(|needle| remaining.any(|phase| phase == needle))
}

#[tokio::test]
async fn phases_go_resolving_downloading_verifying_on_a_clean_download() {
    let seen: Vec<Phase> = phases_seen_with(0).await;

    let expected = [Phase::Resolving, Phase::Downloading, Phase::Verifying];
    assert!(contains_in_order(&seen, &expected), "{seen:?}");
}

#[tokio::test]
async fn a_retry_reports_retrying_with_the_next_attempt_number() {
    let seen: Vec<Phase> = phases_seen_with(1).await;

    assert!(seen.contains(&Phase::Retrying { attempt: 2 }), "{seen:?}");
}

fn assert_send<T: Send>(_value: &T) {}

/// The queue will `tokio::spawn` downloads, so the future must be `Send`.
/// This only has to compile; the future is never awaited.
#[test]
fn download_file_future_is_send() {
    let dir = TempDir::new().unwrap();
    let mut resolver = FakeResolver::hanging();
    let fetcher = ReqwestFetcher::new().unwrap();
    let (sender, _receiver) = watch::channel(Progress::default());
    let destination = destination(&dir);
    let link = link();
    let policy = tiny_policy();
    let cancel = CancellationToken::new();

    let future = download_file(
        &mut resolver,
        &fetcher,
        &link,
        &destination,
        &policy,
        &cancel,
        &sender,
    );

    assert_send(&future);
}

#[tokio::test]
async fn replaced_flag_keeps_the_new_total_for_later_attempts() {
    const NEW_CONTENT: &[u8] = b"abcdefghijklmnopqrst";
    let server = MockServer::start().await;
    // Attempt 1: the resume from byte 4 meets a 20-byte file, so the engine
    // restarts from zero and the body ends after 4 bytes.
    Mock::given(method("GET"))
        .and(header("range", "bytes=4-"))
        .respond_with(partial("bytes 4-19/20", &NEW_CONTENT[4..]))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(no_range())
        .respond_with(partial("bytes 0-19/20", &NEW_CONTENT[..4]))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    // Attempt 2 must compare against 20, not the old 10, and so resume.
    Mock::given(method("GET"))
        .and(header("range", "bytes=4-"))
        .respond_with(partial("bytes 4-19/20", &NEW_CONTENT[4..]))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let mut destination = destination(&dir);
    destination.known_total = Some(10);
    destination.restart_on_size_change = true;
    std::fs::create_dir_all(&destination.folder).unwrap();
    std::fs::write(destination.part_path(), b"0123").unwrap();
    let mut resolver = FakeResolver::pointing_at(&server);
    let fetcher = ReqwestFetcher::new().unwrap();
    let (sender, _receiver) = watch::channel(Progress::default());

    let result = download_file(
        &mut resolver,
        &fetcher,
        &link(),
        &destination,
        &tiny_policy(),
        &CancellationToken::new(),
        &sender,
    )
    .await;

    assert!(
        matches!(result, Ok(DownloadOutcome::Done { total: 20, .. })),
        "{result:?}"
    );
    assert_eq!(
        std::fs::read(destination.final_path()).unwrap(),
        NEW_CONTENT
    );
    assert_eq!(resolver.calls, 2);
}
