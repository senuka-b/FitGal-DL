//! One download attempt: fetch, append to the `.part` file, verify, rename.
//!
//! [`download_once`] is the whole attempt. It reads top to bottom as the
//! steps it performs:
//!
//! 1. [`prepare_destination`]: refuse to touch a finished file, create the folder.
//! 2. [`negotiate`]: ask the server for the rest of the file (at most one
//!    restart from byte 0) and decide, with `plan_response`, what the answer means.
//! 3. [`write_body`]: append the body to the `.part` file, reporting progress.
//! 4. [`finish_file`]: check the size and rename `.part` to the final name.
//!
//! A failed or cancelled attempt always keeps the `.part` file, so the next
//! attempt can resume from where this one stopped.

use std::io::ErrorKind;
use std::path::Path;
use std::time::{Duration, Instant};

use futures::StreamExt;
use tokio::fs::{File, OpenOptions};
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use super::range::{ResponsePlan, agreed_total, check_length, plan_response};
use super::speed::SpeedMeter;
use super::{BodyStream, Destination, DownloadOutcome, FetchRequest, FetchResponse};
use super::{HttpFetcher, Phase, Progress};
use crate::error::DownloadError;
use crate::resolve::Resolved;

/// How long the server may stay silent (before the headers, or between two
/// body chunks) before the attempt fails with a network error.
const STALL_TIMEOUT: Duration = Duration::from_secs(30);

/// The least time between two progress reports while the body streams in.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

/// Makes one attempt to download the file described by `resolved` into `dest`.
///
/// Resumes from the `.part` file if there is one. Cancelling `cancel` stops
/// the attempt within moments and returns [`DownloadOutcome::Cancelled`];
/// the `.part` file stays. Progress goes to `progress`; the total is sent as
/// soon as it is known, before the first body byte is written.
pub async fn download_once<F: HttpFetcher>(
    fetcher: &F,
    resolved: &Resolved,
    dest: &Destination,
    cancel: &CancellationToken,
    progress: &watch::Sender<Progress>,
) -> Result<DownloadOutcome, DownloadError> {
    prepare_destination(dest).await?;

    let transfer: Transfer = match negotiate(fetcher, resolved, dest, cancel, progress).await? {
        Negotiation::Cancelled { bytes_done } => {
            return Ok(DownloadOutcome::Cancelled { bytes_done });
        }
        Negotiation::Ready(transfer) => transfer,
    };

    let mut reporter: ProgressReporter<'_> = ProgressReporter::new(progress, transfer.total);
    reporter.update(transfer.len, Instant::now());

    if let Some(body) = transfer.body {
        let end: BodyEnd = write_body(
            dest,
            body,
            transfer.len,
            transfer.total,
            cancel,
            &mut reporter,
        )
        .await?;
        if end.cancelled {
            reporter.finish(end.len, Instant::now());
            return Ok(DownloadOutcome::Cancelled {
                bytes_done: end.len,
            });
        }
    }
    reporter.set_phase(Phase::Verifying);
    finish_file(dest, transfer.total, &mut reporter).await
}

/// Length of the `.part` file, 0 if it doesn't exist.
pub(crate) async fn part_length(path: &Path) -> Result<u64, DownloadError> {
    match tokio::fs::metadata(path).await {
        Ok(metadata) => Ok(metadata.len()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error.into()),
    }
}

/// Refuses to start if a finished file is already there (any `.part` file is
/// kept), then creates the folder.
async fn prepare_destination(dest: &Destination) -> Result<(), DownloadError> {
    if tokio::fs::try_exists(dest.final_path()).await? {
        return Err(DownloadError::DestinationExists(dest.final_path()));
    }
    tokio::fs::create_dir_all(&dest.folder).await?;
    Ok(())
}

/// Sets the length of the `.part` file to 0, creating it if needed.
async fn truncate_part(path: &Path) -> Result<(), DownloadError> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
        .await?;
    Ok(())
}

/// What `negotiate` learned: where the body starts and how big the file is.
struct Transfer {
    /// Bytes already in the `.part` file; the body is appended after them.
    len: u64,
    /// The verified-to-agree total, if anybody reported one.
    total: Option<u64>,
    /// The body to write; `None` when the `.part` file is already complete.
    body: Option<BodyStream>,
}

/// How the request phase ended.
enum Negotiation {
    /// The token was cancelled while waiting for the server.
    Cancelled { bytes_done: u64 },
    /// The server's answer is usable.
    Ready(Transfer),
}

/// Asks the server for the rest of the file and interprets its answer.
///
/// If the answer says "start over" (a `206` for another start, a `416` with
/// another total), the `.part` file is emptied and the server is asked once
/// more. A second "start over" fails the attempt (decision 4).
///
/// For a file whose link was replaced (`dest.restart_on_size_change`), a total
/// that differs from the known one means a different file: the `.part` file is
/// emptied, one progress report says 0 bytes of the new total, and the server
/// is asked once more from byte 0 against the new total.
async fn negotiate<F: HttpFetcher>(
    fetcher: &F,
    resolved: &Resolved,
    dest: &Destination,
    cancel: &CancellationToken,
    progress: &watch::Sender<Progress>,
) -> Result<Negotiation, DownloadError> {
    let part_path = dest.part_path();
    let mut restarted: bool = false;
    let mut resized: bool = false;
    let mut known_total: Option<u64> = dest.known_total;
    loop {
        let len: u64 = part_length(&part_path).await?;
        let Some(response) = fetch_or_cancel(fetcher, resolved, len, cancel).await? else {
            return Ok(Negotiation::Cancelled { bytes_done: len });
        };
        let plan: ResponsePlan = plan_response(&response, len);
        let (start_len, reported, body): (u64, Option<u64>, Option<BodyStream>) = match plan {
            ResponsePlan::Append { total } => (len, total, Some(response.body)),
            ResponsePlan::WriteFromStart { total } => {
                truncate_part(&part_path).await?;
                (0, total, Some(response.body))
            }
            ResponsePlan::AlreadyComplete { total } => (len, Some(total), None),
            ResponsePlan::RestartFromZero if !restarted => {
                truncate_part(&part_path).await?;
                restarted = true;
                continue;
            }
            ResponsePlan::RestartFromZero => {
                return Err(DownloadError::HttpStatus(response.status));
            }
            ResponsePlan::Fail(error) => return Err(error),
        };
        let total: Option<u64> = match agreed_total(known_total, reported) {
            Ok(total) => total,
            Err(DownloadError::SizeMismatch { .. }) if dest.restart_on_size_change && !resized => {
                resized = true;
                known_total = reported;
                if start_len > 0 {
                    // The body would append to the old file's bytes: drop it,
                    // empty the `.part` file and ask again from byte 0.
                    truncate_part(&part_path).await?;
                    report_restart(progress, reported);
                    continue;
                }
                // The body starts at byte 0 already, so it is the new file.
                reported
            }
            Err(error) => return Err(error),
        };
        return Ok(Negotiation::Ready(Transfer {
            len: start_len,
            total,
            body,
        }));
    }
}

/// Tells the watcher that the `.part` file was emptied: 0 bytes of `total`.
///
/// The stored numbers then match the disk even if the attempt ends before the
/// first body byte. `send_modify` publishes the change even with no listener.
fn report_restart(progress: &watch::Sender<Progress>, total: Option<u64>) {
    progress.send_modify(|state| {
        state.bytes_done = 0;
        state.bytes_total = total;
        state.bytes_per_second = 0.0;
        state.seconds_left = None;
    });
}

/// Sends the request, giving up on a cancel (`None`) or after the stall timeout.
async fn fetch_or_cancel<F: HttpFetcher>(
    fetcher: &F,
    resolved: &Resolved,
    part_len: u64,
    cancel: &CancellationToken,
) -> Result<Option<FetchResponse>, DownloadError> {
    let request = FetchRequest {
        url: &resolved.direct_url,
        cookies: &resolved.cookies,
        user_agent: &resolved.user_agent,
        start: (part_len > 0).then_some(part_len),
    };
    tracing::debug!(start = ?request.start, "requesting the file");
    // `biased` checks the branches in order, so a cancel always wins.
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Ok(None),
        result = timeout(STALL_TIMEOUT, fetcher.fetch(request)) => match result {
            Ok(response) => response.map(Some),
            Err(_elapsed) => Err(DownloadError::Network("no response for 30 seconds".to_string())),
        },
    }
}

/// How the body loop ended without an error.
struct BodyEnd {
    /// Bytes in the `.part` file now.
    len: u64,
    /// True if it stopped because of a cancel, false if the body ended.
    cancelled: bool,
}

/// Appends the body to the `.part` file and makes sure it reaches the disk.
///
/// The file is flushed on every way out (end, error, cancel), so a resume
/// finds every byte that was received. If the flush fails on a path that is
/// already failing, the first error is the one returned.
async fn write_body(
    dest: &Destination,
    body: BodyStream,
    start_len: u64,
    total: Option<u64>,
    cancel: &CancellationToken,
    reporter: &mut ProgressReporter<'_>,
) -> Result<BodyEnd, DownloadError> {
    let mut file: File = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dest.part_path())
        .await?;
    let copied: Result<BodyEnd, DownloadError> =
        copy_chunks(&mut file, body, start_len, total, cancel, reporter).await;
    let flushed: std::io::Result<()> = file.flush().await;
    match (copied, flushed) {
        (Ok(end), Ok(())) => {
            if !end.cancelled {
                file.sync_all().await?;
            }
            Ok(end)
        }
        (Ok(_), Err(flush_error)) => Err(flush_error.into()),
        (Err(error), Ok(())) => Err(error),
        (Err(error), Err(flush_error)) => {
            tracing::warn!("flushing the .part file failed too: {flush_error}");
            Err(error)
        }
    }
}

/// The body loop: one chunk per round, until the end, an error or a cancel.
async fn copy_chunks(
    file: &mut File,
    mut body: BodyStream,
    start_len: u64,
    total: Option<u64>,
    cancel: &CancellationToken,
    reporter: &mut ProgressReporter<'_>,
) -> Result<BodyEnd, DownloadError> {
    let mut len: u64 = start_len;
    loop {
        let next = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Ok(BodyEnd { len, cancelled: true }),
            next = timeout(STALL_TIMEOUT, body.next()) => next,
        };
        let chunk = match next {
            Err(_elapsed) => {
                return Err(DownloadError::Network("no data for 30 seconds".to_string()));
            }
            Ok(None) => {
                return Ok(BodyEnd {
                    len,
                    cancelled: false,
                });
            }
            Ok(Some(Err(error))) => return Err(error),
            Ok(Some(Ok(chunk))) => chunk,
        };
        let new_len: u64 = len + chunk.len() as u64;
        if let Some(expected) = total
            && new_len > expected
        {
            return Err(DownloadError::SizeMismatch {
                expected,
                actual: new_len,
            });
        }
        file.write_all(&chunk).await?;
        len = new_len;
        reporter.update(len, Instant::now());
    }
}

/// Verifies the `.part` file's size and renames it to the final name.
async fn finish_file(
    dest: &Destination,
    total: Option<u64>,
    reporter: &mut ProgressReporter<'_>,
) -> Result<DownloadOutcome, DownloadError> {
    let len_on_disk: u64 = part_length(&dest.part_path()).await?;
    let verified: u64 = check_length(len_on_disk, total)?;
    if total.is_none() {
        tracing::warn!("the server reported no total size, so the size could not be verified");
    }
    // `rename` silently replaces an existing file on Linux, so look first
    // (decision 7). Best effort: a file created after this check is still replaced.
    if tokio::fs::try_exists(dest.final_path()).await? {
        return Err(DownloadError::DestinationExists(dest.final_path()));
    }
    tokio::fs::rename(dest.part_path(), dest.final_path()).await?;
    reporter.finish(verified, Instant::now());
    Ok(DownloadOutcome::Done {
        path: dest.final_path(),
        total: verified,
    })
}

/// Turns byte counts into [`Progress`] reports, at most one per 250 ms.
///
/// Every report carries the current [`Phase`]: `Downloading` until
/// [`ProgressReporter::set_phase`] says otherwise.
struct ProgressReporter<'a> {
    sender: &'a watch::Sender<Progress>,
    meter: SpeedMeter,
    total: Option<u64>,
    phase: Phase,
    last_sent: Option<Instant>,
}

impl ProgressReporter<'_> {
    /// A reporter that has sent nothing yet.
    fn new(sender: &watch::Sender<Progress>, total: Option<u64>) -> ProgressReporter<'_> {
        ProgressReporter {
            sender,
            meter: SpeedMeter::new(),
            total,
            phase: Phase::Downloading,
            last_sent: None,
        }
    }

    /// Records a sample; sends only if nothing was sent yet or 250 ms have passed.
    fn update(&mut self, bytes_done: u64, now: Instant) {
        self.meter.record(now, bytes_done);
        let due: bool = match self.last_sent {
            None => true,
            Some(last) => now.saturating_duration_since(last) >= PROGRESS_INTERVAL,
        };
        if due {
            self.send(bytes_done, now);
        }
    }

    /// Always sends: the last report of an attempt must not be skipped.
    fn finish(&mut self, bytes_done: u64, now: Instant) {
        self.meter.record(now, bytes_done);
        self.send(bytes_done, now);
    }

    /// Changes the phase and publishes it at once, keeping the byte counts.
    fn set_phase(&mut self, phase: Phase) {
        self.phase = phase;
        self.sender.send_modify(|progress| progress.phase = phase);
    }

    /// `send_replace` stores the value even if nobody is listening.
    fn send(&mut self, bytes_done: u64, now: Instant) {
        self.sender.send_replace(Progress {
            bytes_done,
            bytes_total: self.total,
            bytes_per_second: self.meter.bytes_per_second(),
            seconds_left: self.meter.seconds_left(bytes_done, self.total),
            phase: self.phase,
        });
        self.last_sent = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_reporter_sends_at_most_every_250_ms() {
        let (sender, receiver) = watch::channel(Progress::default());
        let mut reporter = ProgressReporter::new(&sender, Some(10));
        let t0 = Instant::now();

        reporter.update(1, t0);
        assert_eq!(receiver.borrow().bytes_done, 1);

        reporter.update(2, t0 + Duration::from_millis(100));
        assert_eq!(receiver.borrow().bytes_done, 1);

        reporter.update(3, t0 + Duration::from_millis(250));
        assert_eq!(receiver.borrow().bytes_done, 3);

        reporter.finish(4, t0 + Duration::from_millis(300));
        assert_eq!(receiver.borrow().bytes_done, 4);
    }
}
