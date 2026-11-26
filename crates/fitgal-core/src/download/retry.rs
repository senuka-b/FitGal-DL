//! The retry loop: resolve, download, and on a retryable failure wait and go again.
//!
//! [`download_file`] is what the queue calls for each file. Every attempt
//! resolves the link afresh (direct URLs expire, so they are never reused),
//! runs [`download_once`], and decides from the error whether another try can
//! help. Between attempts it waits with exponential backoff. A cancel stops
//! it at any point: while resolving, while downloading, or while waiting.

use std::time::Duration;

use tokio::sync::watch;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;

use super::backoff::{backoff_delay, jitter_from_clock};
use super::engine::{download_once, part_length};
use super::{Destination, DownloadOutcome, HttpFetcher, Phase, Progress};
use crate::error::DownloadError;
use crate::links::ParsedLink;
use crate::resolve::{LinkResolver, Resolved};

/// How many times to try, and how long to wait in between.
#[derive(Debug, Clone)]
pub struct RetryPolicy {
    /// Total attempts, including the first (at least one attempt always runs).
    pub max_attempts: u32,
    /// The wait after the first failure; it doubles after each further one.
    pub base: Duration,
    /// The longest wait, before jitter.
    pub cap: Duration,
}

impl Default for RetryPolicy {
    /// 5 attempts, waiting 2 s, 4 s, 8 s, 16 s (never more than 60 s).
    fn default() -> RetryPolicy {
        RetryPolicy {
            max_attempts: 5,
            base: Duration::from_secs(2),
            cap: Duration::from_secs(60),
        }
    }
}

/// Downloads one file, re-resolving the link and retrying on failures that
/// can pass (see [`DownloadError::is_retryable`]).
///
/// Errors that cannot pass are returned unchanged. When every attempt fails,
/// the result is [`DownloadError::RetriesExhausted`] holding the last error.
/// Cancelling `cancel` returns [`DownloadOutcome::Cancelled`] and keeps the
/// `.part` file. The total size learned in one attempt is remembered for the
/// next, so a server that changes its mind is caught (a replaced file, which
/// may legitimately change size, takes the new total instead).
pub async fn download_file<R: LinkResolver, F: HttpFetcher>(
    resolver: &mut R,
    fetcher: &F,
    link: &ParsedLink,
    dest: &Destination,
    policy: &RetryPolicy,
    cancel: &CancellationToken,
    progress: &watch::Sender<Progress>,
) -> Result<DownloadOutcome, DownloadError> {
    // Our own copy, because `known_total` is updated between attempts.
    let mut dest: Destination = dest.clone();
    let mut failures: u32 = 0;
    loop {
        progress.send_modify(|state| state.phase = Phase::Resolving);
        // A resolve failure is sorted exactly like a download failure.
        let resolved: Result<Resolved, DownloadError> = tokio::select! {
            biased;
            _ = cancel.cancelled() => return cancelled(&dest).await,
            result = resolver.resolve(link) => result.map_err(DownloadError::from),
        };
        let result: Result<DownloadOutcome, DownloadError> = match resolved {
            Ok(resolved) => download_once(fetcher, &resolved, &dest, cancel, progress).await,
            Err(error) => Err(error),
        };
        let error: DownloadError = match result {
            Ok(outcome) => return Ok(outcome),
            Err(error) if !error.is_retryable() => return Err(error),
            Err(error) => error,
        };

        failures += 1;
        if let Some(outcome) =
            wait_to_retry(error, failures, policy, &mut dest, cancel, progress).await?
        {
            return Ok(outcome);
        }
    }
}

/// Handles one retryable failure: gives up if the attempts are used up,
/// otherwise remembers the total and sleeps the backoff delay.
///
/// `Ok(None)` means "go round again"; `Ok(Some(..))` is a cancel during the wait.
async fn wait_to_retry(
    error: DownloadError,
    failures: u32,
    policy: &RetryPolicy,
    dest: &mut Destination,
    cancel: &CancellationToken,
    progress: &watch::Sender<Progress>,
) -> Result<Option<DownloadOutcome>, DownloadError> {
    if failures >= policy.max_attempts {
        return Err(DownloadError::RetriesExhausted {
            attempts: failures,
            last: Box::new(error),
        });
    }

    // A replaced file may have a new total (the engine restarted for it), and
    // the next attempt must compare against that one, not the old one.
    if (dest.known_total.is_none() || dest.restart_on_size_change)
        && let Some(total) = progress.borrow().bytes_total
    {
        dest.known_total = Some(total);
    }
    progress.send_modify(|state| {
        state.phase = Phase::Retrying {
            attempt: failures + 1,
        }
    });
    let delay: Duration = backoff_delay(failures, policy.base, policy.cap, jitter_from_clock());
    tracing::warn!("attempt {failures} failed ({error}); retrying in {delay:?}");
    tokio::select! {
        biased;
        _ = cancel.cancelled() => cancelled(dest).await.map(Some),
        _ = sleep(delay) => Ok(None),
    }
}

/// The result for a cancel outside `download_once`: how much is on disk.
///
/// If measuring the `.part` file fails, the cancel becomes `Err(Io)`.
async fn cancelled(dest: &Destination) -> Result<DownloadOutcome, DownloadError> {
    let bytes_done: u64 = part_length(&dest.part_path()).await?;
    Ok(DownloadOutcome::Cancelled { bytes_done })
}
