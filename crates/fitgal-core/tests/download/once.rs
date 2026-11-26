//! Tests for `download_once`: one attempt, start to finish.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use bytes::Bytes;
use fitgal_core::DownloadError;
use fitgal_core::download::{
    Destination, DownloadOutcome, FetchRequest, FetchResponse, HttpFetcher, Progress,
    ReqwestFetcher, download_once,
};
use fitgal_core::resolve::Resolved;
use fitgal_core::trust::Untrusted;
use futures::stream;
use tempfile::TempDir;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{header, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::{
    CONTENT, FinalFileAppearsFetcher, HangingFetcher, StallingFetcher, destination, fake_resolved,
    no_range, resolved_for,
};

/// Trusts `127.0.0.1` over plain http, so a redirect between mock servers is followed.
fn allow_local(url: &url::Url) -> Result<(), Untrusted> {
    if url.host_str() == Some("127.0.0.1") {
        Ok(())
    } else {
        Err(Untrusted {
            host: url.host_str().unwrap_or("(none)").to_owned(),
        })
    }
}

/// Runs one real attempt against the mock server, with a fresh token and channel.
/// Returns the result and the last progress report.
async fn attempt(
    server: &MockServer,
    destination: &Destination,
) -> (Result<DownloadOutcome, DownloadError>, Progress) {
    attempt_with(ReqwestFetcher::new().unwrap(), server, destination).await
}

/// [`attempt`] with a caller-chosen fetcher.
async fn attempt_with(
    fetcher: ReqwestFetcher,
    server: &MockServer,
    destination: &Destination,
) -> (Result<DownloadOutcome, DownloadError>, Progress) {
    let (sender, receiver) = watch::channel(Progress::default());
    let result = download_once(
        &fetcher,
        &resolved_for(server),
        destination,
        &CancellationToken::new(),
        &sender,
    )
    .await;
    let progress: Progress = *receiver.borrow();
    (result, progress)
}

/// Creates the folder and writes `<filename>.part` with `bytes`.
fn write_part(destination: &Destination, bytes: &[u8]) {
    std::fs::create_dir_all(&destination.folder).unwrap();
    std::fs::write(destination.part_path(), bytes).unwrap();
}

fn read(path: PathBuf) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

/// A 206 reply for a resume from byte 4.
fn partial(content_range: &str, body: &[u8]) -> ResponseTemplate {
    ResponseTemplate::new(206)
        .insert_header("content-range", content_range)
        .set_body_bytes(body.to_vec())
}

#[tokio::test]
async fn fresh_download_writes_verifies_and_renames() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(no_range())
        .respond_with(ResponseTemplate::new(200).set_body_bytes(CONTENT.to_vec()))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);

    let (result, progress) = attempt(&server, &destination).await;

    assert_eq!(
        result.unwrap(),
        DownloadOutcome::Done {
            path: destination.final_path(),
            total: 10
        }
    );
    assert_eq!(read(destination.final_path()), CONTENT);
    assert!(!destination.part_path().exists());
    assert_eq!(progress.bytes_done, 10);
    assert_eq!(progress.bytes_total, Some(10));
}

#[tokio::test]
async fn resume_sends_an_open_range_and_appends() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header("range", "bytes=4-"))
        .respond_with(partial("bytes 4-9/10", b"456789"))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);
    write_part(&destination, b"0123");

    let (result, _) = attempt(&server, &destination).await;

    assert!(matches!(
        result,
        Ok(DownloadOutcome::Done { total: 10, .. })
    ));
    assert_eq!(read(destination.final_path()), CONTENT);
}

#[tokio::test]
async fn resume_ignores_a_wrong_content_range_end() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header("range", "bytes=4-"))
        .respond_with(partial("bytes 4-99999/10", b"456789"))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);
    write_part(&destination, b"0123");

    let (result, _) = attempt(&server, &destination).await;

    assert!(matches!(result, Ok(DownloadOutcome::Done { .. })));
    assert_eq!(read(destination.final_path()), CONTENT);
}

#[tokio::test]
async fn server_ignoring_range_restarts_from_zero() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(CONTENT.to_vec()))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);
    write_part(&destination, b"XXXX");

    let (result, _) = attempt(&server, &destination).await;

    assert!(matches!(result, Ok(DownloadOutcome::Done { .. })));
    assert_eq!(read(destination.final_path()), CONTENT);
}

#[tokio::test]
async fn unsatisfiable_range_with_our_length_verifies_without_a_body() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(416).insert_header("content-range", "bytes */10"))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);
    write_part(&destination, CONTENT);

    let (result, _) = attempt(&server, &destination).await;

    assert!(matches!(
        result,
        Ok(DownloadOutcome::Done { total: 10, .. })
    ));
    assert_eq!(read(destination.final_path()), CONTENT);
}

#[tokio::test]
async fn unsatisfiable_range_with_another_total_restarts_from_zero() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header("range", "bytes=12-"))
        .respond_with(ResponseTemplate::new(416).insert_header("content-range", "bytes */10"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(no_range())
        .respond_with(ResponseTemplate::new(200).set_body_bytes(CONTENT.to_vec()))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);
    write_part(&destination, b"0123456789AB");

    let (result, _) = attempt(&server, &destination).await;

    assert!(matches!(result, Ok(DownloadOutcome::Done { .. })));
    assert_eq!(read(destination.final_path()), CONTENT);
}

#[tokio::test]
async fn body_ending_before_the_total_is_incomplete_and_keeps_the_part() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(no_range())
        .respond_with(partial("bytes 0-9/10", b"0123"))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);

    let (result, _) = attempt(&server, &destination).await;

    assert!(matches!(
        result,
        Err(DownloadError::Incomplete {
            expected: 10,
            actual: 4
        })
    ));
    assert_eq!(read(destination.part_path()), b"0123");
    assert!(!destination.final_path().exists());
}

#[tokio::test]
async fn total_different_from_the_known_total_is_size_mismatch() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![b'x'; 12]))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let mut destination = destination(&dir);
    destination.known_total = Some(10);

    let (result, _) = attempt(&server, &destination).await;

    assert!(matches!(
        result,
        Err(DownloadError::SizeMismatch {
            expected: 10,
            actual: 12
        })
    ));
    assert!(!destination.final_path().exists());
}

#[tokio::test]
async fn body_longer_than_total_is_size_mismatch() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(partial("bytes 0-4/5", CONTENT))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);

    let (result, _) = attempt(&server, &destination).await;

    assert!(matches!(
        result,
        Err(DownloadError::SizeMismatch {
            expected: 5,
            actual: 10
        })
    ));
    assert!(!destination.final_path().exists());
    assert!(read(destination.part_path()).len() <= 5);
}

#[tokio::test]
async fn not_found_is_file_removed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();

    let (result, _) = attempt(&server, &destination(&dir)).await;

    assert!(matches!(result, Err(DownloadError::FileRemoved)));
}

#[tokio::test]
async fn html_body_is_unexpected_and_not_written() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/html; charset=utf-8")
                .set_body_bytes(b"<html>".to_vec()),
        )
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);

    let (result, _) = attempt(&server, &destination).await;

    assert!(matches!(result, Err(DownloadError::UnexpectedBody)));
    assert!(!destination.part_path().exists());
}

#[tokio::test]
async fn existing_final_file_without_part_is_destination_exists() {
    let server = MockServer::start().await;
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);
    std::fs::create_dir_all(&destination.folder).unwrap();
    std::fs::write(destination.final_path(), b"old").unwrap();

    let (result, _) = attempt(&server, &destination).await;

    assert!(
        matches!(result, Err(DownloadError::DestinationExists(path)) if path == destination.final_path())
    );
    assert_eq!(read(destination.final_path()), b"old");
    assert_eq!(server.received_requests().await.unwrap().len(), 0);
}

#[tokio::test]
async fn wrong_start_twice_fails_after_one_restart() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(partial("bytes 7-9/10", b"789"))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);
    write_part(&destination, b"0123");

    let (result, _) = attempt(&server, &destination).await;

    assert!(matches!(result, Err(DownloadError::HttpStatus(206))));
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2);
    assert!(!requests[1].headers.contains_key("range"));
}

/// Runs `download_once` with the stalling fetcher; the caller picks the token.
async fn stalled_attempt(
    destination: &Destination,
    cancel: &CancellationToken,
) -> Result<DownloadOutcome, DownloadError> {
    let resolved: Resolved = fake_resolved();
    let (sender, _receiver) = watch::channel(Progress::default());
    let fetcher = StallingFetcher {
        first_chunk: b"0123",
    };
    download_once(&fetcher, &resolved, destination, cancel, &sender).await
}

#[tokio::test]
async fn cancel_during_the_body_returns_cancelled_within_one_second_and_keeps_the_part() {
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);
    let cancel = CancellationToken::new();
    let canceller = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        canceller.cancel();
    });

    let result = tokio::time::timeout(
        Duration::from_secs(1),
        stalled_attempt(&destination, &cancel),
    )
    .await;

    assert!(matches!(
        result,
        Ok(Ok(DownloadOutcome::Cancelled { bytes_done: 4 }))
    ));
    assert_eq!(read(destination.part_path()), b"0123");
}

#[tokio::test(start_paused = true)]
async fn stalled_body_is_a_network_error() {
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);

    let result = stalled_attempt(&destination, &CancellationToken::new()).await;

    assert!(matches!(result, Err(DownloadError::Network(_))));
    assert_eq!(read(destination.part_path()), b"0123");
}

#[tokio::test]
async fn final_file_appearing_mid_download_is_not_overwritten() {
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);
    write_part(&destination, b"0123");
    let fetcher = FinalFileAppearsFetcher {
        final_path: destination.final_path(),
    };
    let (sender, _receiver) = watch::channel(Progress::default());

    let result = download_once(
        &fetcher,
        &fake_resolved(),
        &destination,
        &CancellationToken::new(),
        &sender,
    )
    .await;

    assert!(
        matches!(result, Err(DownloadError::DestinationExists(path)) if path == destination.final_path())
    );
    assert_eq!(read(destination.final_path()), b"old");
    assert_eq!(read(destination.part_path()), CONTENT);
}

#[tokio::test]
async fn existing_final_file_with_a_part_is_refused_before_any_request() {
    let server = MockServer::start().await;
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);
    write_part(&destination, b"0123");
    std::fs::write(destination.final_path(), b"old").unwrap();

    let (result, _) = attempt(&server, &destination).await;

    assert!(matches!(result, Err(DownloadError::DestinationExists(_))));
    assert_eq!(read(destination.part_path()), b"0123");
    assert_eq!(server.received_requests().await.unwrap().len(), 0);
}

/// Runs `download_once` with the hanging fetcher; the caller picks the token.
async fn hanging_attempt(
    destination: &Destination,
    cancel: &CancellationToken,
) -> Result<DownloadOutcome, DownloadError> {
    let (sender, _receiver) = watch::channel(Progress::default());
    download_once(
        &HangingFetcher,
        &fake_resolved(),
        destination,
        cancel,
        &sender,
    )
    .await
}

#[tokio::test]
async fn cancel_while_waiting_for_the_headers_returns_cancelled_within_one_second() {
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);
    let cancel = CancellationToken::new();
    let canceller = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        canceller.cancel();
    });

    let result = tokio::time::timeout(
        Duration::from_secs(1),
        hanging_attempt(&destination, &cancel),
    )
    .await;

    assert!(matches!(
        result,
        Ok(Ok(DownloadOutcome::Cancelled { bytes_done: 0 }))
    ));
}

#[tokio::test(start_paused = true)]
async fn stalled_headers_are_a_network_error() {
    let dir = TempDir::new().unwrap();

    let result = hanging_attempt(&destination(&dir), &CancellationToken::new()).await;

    assert!(matches!(result, Err(DownloadError::Network(_))));
}

#[tokio::test]
async fn redirect_does_not_send_a_referer() {
    let target = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(CONTENT.to_vec()))
        .mount(&target)
        .await;
    let origin = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", format!("{}/elsewhere", target.uri()).as_str()),
        )
        .mount(&origin)
        .await;
    let dir = TempDir::new().unwrap();
    let destination = destination(&dir);

    let (result, _) = attempt_with(
        ReqwestFetcher::with_redirect_check(allow_local).unwrap(),
        &origin,
        &destination,
    )
    .await;

    assert!(
        matches!(result, Ok(DownloadOutcome::Done { .. })),
        "{result:?}"
    );
    let requests = target.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert!(!requests[0].headers.contains_key("referer"));
}

/// A destination for a file whose link was replaced: it has 4 bytes of the old
/// file, an old total of 10, and the engine may restart on a size change.
fn replaced_destination(dir: &TempDir) -> Destination {
    let mut destination = destination(dir);
    destination.known_total = Some(10);
    destination.restart_on_size_change = true;
    write_part(&destination, b"0123");
    destination
}

/// The new file: 20 bytes.
const NEW_CONTENT: &[u8] = b"abcdefghijklmnopqrst";

#[tokio::test]
async fn replaced_file_with_the_same_size_resumes_with_a_range_request() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header("range", "bytes=4-"))
        .respond_with(partial("bytes 4-9/10", b"456789"))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let destination = replaced_destination(&dir);

    let (result, _) = attempt(&server, &destination).await;

    assert!(matches!(
        result,
        Ok(DownloadOutcome::Done { total: 10, .. })
    ));
    assert_eq!(read(destination.final_path()), CONTENT);
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn replaced_file_with_a_different_size_empties_the_part_and_downloads_from_zero() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header("range", "bytes=4-"))
        .respond_with(partial("bytes 4-19/20", &NEW_CONTENT[4..]))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(no_range())
        .respond_with(ResponseTemplate::new(200).set_body_bytes(NEW_CONTENT.to_vec()))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let destination = replaced_destination(&dir);

    let (result, progress) = attempt(&server, &destination).await;

    assert!(matches!(
        result,
        Ok(DownloadOutcome::Done { total: 20, .. })
    ));
    assert_eq!(read(destination.final_path()), NEW_CONTENT);
    assert!(!destination.part_path().exists());
    assert_eq!(progress.bytes_total, Some(20));
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].headers.contains_key("range"));
    assert!(!requests[1].headers.contains_key("range"));
}

#[tokio::test]
async fn replaced_file_answered_with_a_whole_body_accepts_the_new_total() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(NEW_CONTENT.to_vec()))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let destination = replaced_destination(&dir);

    let (result, _) = attempt(&server, &destination).await;

    assert!(matches!(
        result,
        Ok(DownloadOutcome::Done { total: 20, .. })
    ));
    assert_eq!(read(destination.final_path()), NEW_CONTENT);
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn replaced_file_asks_again_only_once() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header("range", "bytes=4-"))
        .respond_with(partial("bytes 4-19/20", &NEW_CONTENT[4..]))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(no_range())
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![b'z'; 30]))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let destination = replaced_destination(&dir);

    let (result, _) = attempt(&server, &destination).await;

    assert!(
        matches!(
            result,
            Err(DownloadError::SizeMismatch {
                expected: 20,
                actual: 30
            })
        ),
        "{result:?}"
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn size_mismatch_without_the_flag_still_fails() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header("range", "bytes=4-"))
        .respond_with(partial("bytes 4-19/20", &NEW_CONTENT[4..]))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let mut destination = replaced_destination(&dir);
    destination.restart_on_size_change = false;

    let (result, _) = attempt(&server, &destination).await;

    assert!(matches!(
        result,
        Err(DownloadError::SizeMismatch {
            expected: 10,
            actual: 20
        })
    ));
    assert_eq!(read(destination.part_path()), b"0123");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

/// Answers the first request (a resume from byte 4) with a 206 for a 20-byte
/// file, which makes the engine empty the `.part` file. On the second request
/// it records what the progress channel and the disk say, then does `then`.
struct ResizedFileFetcher {
    progress: watch::Receiver<Progress>,
    part_path: PathBuf,
    requests: AtomicUsize,
    /// Progress and `.part` length seen when the second request arrived.
    seen: Mutex<Option<(Progress, u64)>>,
    /// Cancelled on the second request, if set.
    cancel_on_second: Option<CancellationToken>,
}

impl HttpFetcher for ResizedFileFetcher {
    async fn fetch(&self, request: FetchRequest<'_>) -> Result<FetchResponse, DownloadError> {
        let number: usize = self.requests.fetch_add(1, Ordering::SeqCst);
        let (status, content_range, body): (u16, Option<String>, Vec<u8>) = if number == 0 {
            assert_eq!(request.start, Some(4));
            (
                206,
                Some("bytes 4-19/20".to_string()),
                NEW_CONTENT[4..].to_vec(),
            )
        } else {
            assert_eq!(request.start, None, "the second request starts at byte 0");
            let length: u64 = std::fs::metadata(&self.part_path).unwrap().len();
            *self.seen.lock().unwrap() = Some((*self.progress.borrow(), length));
            if let Some(cancel) = &self.cancel_on_second {
                cancel.cancel();
                std::future::pending::<()>().await;
            }
            (200, None, NEW_CONTENT.to_vec())
        };
        let chunk: Result<Bytes, DownloadError> = Ok(Bytes::from(body));
        Ok(FetchResponse {
            status,
            content_length: None,
            content_range,
            content_type: None,
            body: Box::pin(stream::iter([chunk])),
        })
    }
}

fn resized_file_fetcher(
    destination: &Destination,
    progress: &watch::Sender<Progress>,
    cancel_on_second: Option<CancellationToken>,
) -> ResizedFileFetcher {
    ResizedFileFetcher {
        progress: progress.subscribe(),
        part_path: destination.part_path(),
        requests: AtomicUsize::new(0),
        seen: Mutex::new(None),
        cancel_on_second,
    }
}

#[tokio::test]
async fn replaced_file_reports_zero_bytes_and_the_new_total_before_asking_again() {
    let dir = TempDir::new().unwrap();
    let destination = replaced_destination(&dir);
    let (sender, _receiver) = watch::channel(Progress {
        bytes_done: 4,
        bytes_total: Some(10),
        ..Progress::default()
    });
    let fetcher = resized_file_fetcher(&destination, &sender, None);

    let result = download_once(
        &fetcher,
        &fake_resolved(),
        &destination,
        &CancellationToken::new(),
        &sender,
    )
    .await;

    assert!(matches!(
        result,
        Ok(DownloadOutcome::Done { total: 20, .. })
    ));
    let (progress, part_length) = fetcher.seen.lock().unwrap().take().unwrap();
    assert_eq!(progress.bytes_done, 0);
    assert_eq!(progress.bytes_total, Some(20));
    assert_eq!(part_length, 0);
}

#[tokio::test]
async fn cancel_after_the_part_was_emptied_leaves_the_last_progress_at_zero() {
    let dir = TempDir::new().unwrap();
    let destination = replaced_destination(&dir);
    let (sender, receiver) = watch::channel(Progress {
        bytes_done: 4,
        bytes_total: Some(10),
        ..Progress::default()
    });
    let cancel = CancellationToken::new();
    let fetcher = resized_file_fetcher(&destination, &sender, Some(cancel.clone()));

    let result = download_once(&fetcher, &fake_resolved(), &destination, &cancel, &sender).await;

    assert!(matches!(
        result,
        Ok(DownloadOutcome::Cancelled { bytes_done: 0 })
    ));
    assert_eq!(read(destination.part_path()), b"");
    let progress: Progress = *receiver.borrow();
    assert_eq!(progress.bytes_done, 0);
    assert_eq!(progress.bytes_total, Some(20));
}
