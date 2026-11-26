//! `fetch`: download one `fuckingfast.co` file end to end.
//!
//! Resolves the link with [`ChromeResolver`], downloads the file with
//! [`download_file`] (retries, resume, size check) and prints progress.
//!
//! ```text
//! cargo run -p fitgal-core --example fetch -- <link> [--dir <folder>] [--show]
//! ```
//!
//! - `--dir`  the folder to save into (default: the current folder).
//! - `--show` keep the browser window on-screen.
//!
//! Ctrl-C pauses: the `.part` file is kept, and running the same command again
//! resumes. The direct URL and the cookie values are never printed.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use fitgal_core::download::{
    Destination, DownloadOutcome, Progress, ReqwestFetcher, RetryPolicy, download_file,
};
use fitgal_core::error::DownloadError;
use fitgal_core::links::{ParsedLink, parse_link};
use fitgal_core::resolve::{ChromeOptions, ChromeResolver};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

/// How often the progress line is printed at most.
const PRINT_INTERVAL: Duration = Duration::from_secs(1);

/// One mebibyte, for the progress line.
const MIB: f64 = 1024.0 * 1024.0;

/// Command-line options, parsed by hand from `std::env::args`.
struct Args {
    link: String,
    dir: PathBuf,
    show: bool,
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let args: Args = match parse_args() {
        Some(args) => args,
        None => {
            eprintln!("usage: fetch <link> [--dir <folder>] [--show]");
            std::process::exit(2);
        }
    };

    // Parse before launching the browser, so a bad link costs nothing.
    let link: ParsedLink = match parse_link(&args.link) {
        Ok(link) => link,
        Err(error) => {
            eprintln!("link rejected: {error}");
            std::process::exit(2);
        }
    };

    let mut options: ChromeOptions = ChromeOptions::new().expect("app-data folder");
    options.show_window = args.show;
    let mut resolver: ChromeResolver = ChromeResolver::launch(options)
        .await
        .expect("browser should launch");
    let fetcher: ReqwestFetcher = ReqwestFetcher::new().expect("HTTP client should build");

    let destination = Destination {
        folder: args.dir,
        filename: link.filename().to_string(),
        known_total: None,
        restart_on_size_change: false,
    };

    // Listen before resolving, so Ctrl-C works during the browser step too.
    let cancel: CancellationToken = CancellationToken::new();
    listen_for_ctrl_c(cancel.clone());

    let (sender, receiver) = watch::channel(Progress::default());
    let printer = tokio::spawn(print_progress(receiver));

    let result: Result<DownloadOutcome, DownloadError> = download_file(
        &mut resolver,
        &fetcher,
        &link,
        &destination,
        &RetryPolicy::default(),
        &cancel,
        &sender,
    )
    .await;

    // The printer stops when the sender is gone.
    drop(sender);
    if let Err(error) = printer.await {
        eprintln!("the progress printer stopped: {error}");
    }
    // Closing the browser runs on every path: done, paused and failed.
    if let Err(error) = resolver.close().await {
        eprintln!("closing the browser failed: {error}");
    }

    match result {
        Ok(DownloadOutcome::Done { path, total }) => {
            println!("done: {} ({total} bytes)", path.display());
        }
        Ok(DownloadOutcome::Cancelled { bytes_done }) => {
            println!("paused at {bytes_done} bytes; run again to resume");
        }
        Err(error) => {
            println!("failed: {error}");
            std::process::exit(1);
        }
    }
}

/// Reads the link and flags from the command line. `None` means "print usage".
fn parse_args() -> Option<Args> {
    let mut link: Option<String> = None;
    let mut dir: Option<PathBuf> = None;
    let mut show: bool = false;

    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--show" => show = true,
            "--dir" => dir = Some(PathBuf::from(arguments.next()?)),
            flag if flag.starts_with("--") => return None,
            _ if link.is_none() => link = Some(argument),
            _ => return None,
        }
    }

    let dir: PathBuf = match dir {
        Some(dir) => dir,
        None => std::env::current_dir().ok()?,
    };
    Some(Args {
        link: link?,
        dir,
        show,
    })
}

/// Cancels the token on the first Ctrl-C.
fn listen_for_ctrl_c(cancel: CancellationToken) {
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            cancel.cancel();
        }
    });
}

/// Prints a progress line at most once a second, until the sender is dropped.
async fn print_progress(mut receiver: watch::Receiver<Progress>) {
    let mut last_print: Option<Instant> = None;
    while receiver.changed().await.is_ok() {
        let due: bool = last_print.is_none_or(|time| time.elapsed() >= PRINT_INTERVAL);
        if due {
            let progress: Progress = *receiver.borrow_and_update();
            println!("{}", progress_line(&progress));
            last_print = Some(Instant::now());
        }
    }
}

/// One progress line: `  42.0%   2.9 / 6.8 MiB   0.31 MiB/s   12s left`.
fn progress_line(progress: &Progress) -> String {
    let done_mib: f64 = progress.bytes_done as f64 / MIB;
    let (percent, total) = match progress.bytes_total {
        Some(total) if total > 0 => (
            format!("{:.1}%", progress.bytes_done as f64 * 100.0 / total as f64),
            format!("{:.1}", total as f64 / MIB),
        ),
        _ => ("?".to_string(), "?".to_string()),
    };
    let speed: f64 = progress.bytes_per_second / MIB;
    let left: String = match progress.seconds_left {
        Some(seconds) => format!("{} left", format_seconds(seconds)),
        None => "--".to_string(),
    };
    format!("{percent:>6}   {done_mib:.1} / {total} MiB   {speed:.2} MiB/s   {left}")
}

/// Formats a duration like `1h02m03s`, `4m05s` or `12s`.
fn format_seconds(seconds: f64) -> String {
    let total: u64 = seconds.max(0.0).round() as u64;
    let (hours, minutes, secs) = (total / 3600, total % 3600 / 60, total % 60);
    if hours > 0 {
        format!("{hours}h{minutes:02}m{secs:02}s")
    } else if minutes > 0 {
        format!("{minutes}m{secs:02}s")
    } else {
        format!("{secs}s")
    }
}
