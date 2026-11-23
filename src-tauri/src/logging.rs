//! Logging: a daily log file in the app-data folder, plus the terminal in debug builds.

use std::path::{Path, PathBuf};

use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{Builder, Rotation};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer, fmt};

/// How many daily log files are kept; older ones are deleted.
const LOG_FILES_KEPT: usize = 7;

/// Starts logging to `<data_dir>/logs/fitgal-dl.<date>.log`.
///
/// The level comes from `RUST_LOG`, else `info`. Debug builds also print to
/// stderr. Keep the returned guard alive for the whole run: dropping it stops
/// the background writer, and the last log lines would be lost.
///
/// This is startup code: it panics if the log folder cannot be created.
pub fn init_logging(data_dir: &Path) -> WorkerGuard {
    let log_dir: PathBuf = data_dir.join("logs");
    // Created up front: the appender looks for old files to delete when it starts.
    std::fs::create_dir_all(&log_dir).expect("the log folder should be creatable");
    let appender = Builder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix("fitgal-dl")
        .filename_suffix("log")
        .max_log_files(LOG_FILES_KEPT)
        .build(log_dir)
        .expect("the log appender should build");
    let (writer, guard) = tracing_appender::non_blocking(appender);

    let filter: EnvFilter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let file_layer = fmt::layer().with_ansi(false).with_writer(writer);
    let terminal_layer = cfg!(debug_assertions).then(|| fmt::layer().with_writer(std::io::stderr));

    tracing_subscriber::registry()
        .with(file_layer.and_then(terminal_layer))
        .with(filter)
        .init();
    guard
}
