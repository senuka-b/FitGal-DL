//! `queue`: the download queue end to end, from the command line.
//!
//! Loads the saved queue, optionally adds a game from a text file of links,
//! starts everything and prints one line per file about once a second.
//!
//! ```text
//! cargo run -p fitgal-core --example queue -- \
//!     [--add <links.txt> [--name <name>] [--dir <folder>]] [--state-dir <folder>] [--show]
//! ```
//!
//! - `--add`        a text file with one link per line; they become one game.
//! - `--name`       the game's name (default: `Game`).
//! - `--dir`        the folder the files go into (default: `./<name>`).
//! - `--state-dir`  where `state.json`, `settings.json` and the browser profile
//!   live (default: the normal app-data folder).
//! - `--show`       keep the browser window on-screen (also set by `show_browser`).
//!
//! Ctrl-C pauses everything, saves the state and closes the browser. Running
//! the command again (without `--add`) resumes from the `.part` files. After a
//! `kill -9` the files come back paused, and a re-run resumes them too.
//! Direct URLs and cookie values are never printed.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use fitgal_core::download::{ReqwestFetcher, RetryPolicy};
use fitgal_core::links::{ParsedLink, parse_link};
use fitgal_core::queue::worker::spawn_resolver_worker;
use fitgal_core::queue::{
    FileId, FileStatus, FileView, Origin, QueueConfig, QueueEvent, QueueHandle, QueueSnapshot,
    Target, spawn_queue,
};
use fitgal_core::resolve::{ChromeOptions, ChromeResolver};
use fitgal_core::store::{Settings, app_data_dir, load_settings};
use fitgal_core::window::SystemClock;
use tokio::sync::{broadcast, mpsc};

/// One mebibyte, for the progress lines.
const MIB: f64 = 1024.0 * 1024.0;

/// How often the status lines are printed.
const PRINT_INTERVAL: Duration = Duration::from_secs(1);

/// Command-line options, parsed by hand from `std::env::args`.
struct Args {
    add: Option<PathBuf>,
    name: Option<String>,
    dir: Option<PathBuf>,
    state_dir: Option<PathBuf>,
    show: bool,
}

const USAGE: &str = "usage: queue [--add <links.txt> [--name <name>] [--dir <folder>]] \
                     [--state-dir <folder>] [--show]";

/// A game read from the links file, ready to be added.
struct NewGame {
    origin: Origin,
    name: String,
    folder: PathBuf,
    links: Vec<ParsedLink>,
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let Some(args) = parse_args() else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    let state_dir: PathBuf = match &args.state_dir {
        Some(dir) => dir.clone(),
        None => app_data_dir().expect("app-data folder"),
    };
    // Read the links before launching the browser, so a bad file costs nothing.
    let new_game: Option<NewGame> = args.add.as_ref().map(|path| read_new_game(path, &args));

    let settings: Settings = match load_settings(&state_dir) {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("could not read the settings: {error}");
            std::process::exit(1);
        }
    };
    let mut options: ChromeOptions = ChromeOptions::from_settings(&settings, state_dir.clone());
    options.show_window |= args.show;
    let resolver: ChromeResolver = ChromeResolver::launch(options)
        .await
        .expect("browser should launch");
    let (event_sender, worker_events) = mpsc::unbounded_channel();
    let (client, worker) = spawn_resolver_worker(resolver, event_sender);

    let queue: QueueHandle = match spawn_queue(QueueConfig {
        state_dir,
        max_concurrent: settings.max_concurrent,
        fetcher: ReqwestFetcher::new().expect("HTTP client should build"),
        retry: RetryPolicy::default(),
        resolver: client,
        worker_events,
        save_counter: None,
        schedule: settings.schedule,
        clock: Arc::new(SystemClock),
        extractor: Arc::new(fitgal_core::extract::ToolExtractor::new()),
        auto_extract: true,
        extract_target: fitgal_core::extract::ExtractTarget::Subfolder,
    })
    .await
    {
        Ok(queue) => queue,
        Err(error) => {
            // The config, and with it the worker's client, is gone, so the
            // worker hands the browser back.
            eprintln!("could not load the saved queue: {error}");
            close_browser(worker).await;
            std::process::exit(1);
        }
    };

    if let Some(game) = new_game {
        match queue
            .add_game(game.name, game.folder, game.links, game.origin, Vec::new())
            .await
        {
            Ok(id) => println!("added game {id:?}"),
            Err(error) => eprintln!("could not add the game: {error}"),
        }
    }
    queue.start(Target::All).await.expect("queue is running");

    let failed: bool = watch_queue(&queue).await;

    // The manager pauses everything and saves before it answers; after it
    // stops, nothing holds the worker any more, so it hands the browser back.
    if let Err(error) = queue.shutdown().await {
        eprintln!("shutting down the queue failed: {error}");
    }
    drop(queue);
    close_browser(worker).await;
    if failed {
        std::process::exit(1);
    }
}

/// Waits for the resolver worker to give the browser back, then closes it.
async fn close_browser(worker: tokio::task::JoinHandle<ChromeResolver>) {
    match worker.await {
        Ok(resolver) => {
            if let Err(error) = resolver.close().await {
                eprintln!("closing the browser failed: {error}");
            }
        }
        Err(error) => eprintln!("the resolver worker stopped: {error}"),
    }
}

/// Prints status lines until Ctrl-C or until nothing is left to run.
/// Returns true if any file ended up failed.
async fn watch_queue(queue: &QueueHandle) -> bool {
    let mut events: broadcast::Receiver<QueueEvent> = queue.subscribe();
    let mut ticker = tokio::time::interval(PRINT_INTERVAL);
    // Created once: a Ctrl-C that arrives while a snapshot is printing is kept.
    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);
    let mut speeds: HashMap<FileId, f64> = HashMap::new();
    loop {
        tokio::select! {
            _ = &mut ctrl_c => {
                println!("Ctrl-C: pausing, saving and closing the browser...");
                return false;
            }
            event = events.recv() => match event {
                Ok(event) => note_event(&event, &mut speeds),
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return false,
            },
            _ = ticker.tick() => {
                let Ok(snapshot) = queue.snapshot().await else { return false };
                print_snapshot(&snapshot, &speeds);
                if nothing_left_to_run(&snapshot) {
                    return any_failed(&snapshot);
                }
            }
        }
    }
}

/// Remembers speeds from progress batches and announces clicks.
fn note_event(event: &QueueEvent, speeds: &mut HashMap<FileId, f64>) {
    match event {
        QueueEvent::Progress(batch) => {
            for progress in batch {
                speeds.insert(progress.id, progress.bytes_per_second);
            }
        }
        QueueEvent::ResolverWaiting(Some(_)) => {
            println!("A click is needed: solve the check in the browser window.");
        }
        QueueEvent::ResolverWaiting(None) => println!("No click needed any more."),
        _ => {}
    }
}

fn all_files(snapshot: &QueueSnapshot) -> impl Iterator<Item = &FileView> {
    snapshot.games.iter().flat_map(|game| game.files.iter())
}

/// True when no file is queued or active.
fn nothing_left_to_run(snapshot: &QueueSnapshot) -> bool {
    all_files(snapshot).all(|file| !file.status.is_active() && file.status != FileStatus::Queued)
}

fn any_failed(snapshot: &QueueSnapshot) -> bool {
    all_files(snapshot).any(|file| matches!(file.status, FileStatus::Failed(_)))
}

/// A header line per game, then one line per file: status, percent and speed.
fn print_snapshot(snapshot: &QueueSnapshot, speeds: &HashMap<FileId, f64>) {
    for game in &snapshot.games {
        println!("{} ({:?})", game.name, game.status);
        for file in &game.files {
            let speed: f64 = speeds.get(&file.id).copied().unwrap_or(0.0) / MIB;
            println!(
                "  {:<44} {:<28} {:>6} {:>6.2} MiB/s",
                file.filename,
                format!("{:?}", file.status),
                percent(file),
                if file.status == FileStatus::Downloading {
                    speed
                } else {
                    0.0
                },
            );
        }
    }
}

/// `42.0%`, or `?` while the total is unknown.
fn percent(file: &FileView) -> String {
    match file.bytes_total {
        Some(total) if total > 0 => {
            format!("{:.1}%", file.bytes_done as f64 * 100.0 / total as f64)
        }
        _ => "?".to_string(),
    }
}

/// Reads the links file into a game. Exits with a message if it has no usable link.
fn read_new_game(path: &PathBuf, args: &Args) -> NewGame {
    let text: String = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("cannot read {}: {error}", path.display());
            std::process::exit(2);
        }
    };
    let mut links: Vec<ParsedLink> = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        match parse_link(line) {
            Ok(link) => links.push(link),
            Err(error) => eprintln!("link rejected ({error}): {line}"),
        }
    }
    if links.is_empty() {
        eprintln!("no usable links in {}", path.display());
        std::process::exit(2);
    }
    let name: String = args.name.clone().unwrap_or_else(|| "Game".to_string());
    let folder: PathBuf = match &args.dir {
        Some(dir) if dir.is_absolute() => dir.clone(),
        Some(dir) => std::env::current_dir().expect("current folder").join(dir),
        None => std::env::current_dir().expect("current folder").join(&name),
    };
    let origin: Origin = match path.file_name() {
        Some(file_name) => Origin::TextFile {
            name: file_name.to_string_lossy().into_owned(),
        },
        None => Origin::Pasted,
    };
    NewGame {
        origin,
        name,
        folder,
        links,
    }
}

/// Reads the flags from the command line. `None` means "print usage".
fn parse_args() -> Option<Args> {
    let mut args = Args {
        add: None,
        name: None,
        dir: None,
        state_dir: None,
        show: false,
    };
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--show" => args.show = true,
            "--add" => args.add = Some(PathBuf::from(arguments.next()?)),
            "--name" => args.name = Some(arguments.next()?),
            "--dir" => args.dir = Some(PathBuf::from(arguments.next()?)),
            "--state-dir" => args.state_dir = Some(PathBuf::from(arguments.next()?)),
            _ => return None,
        }
    }
    Some(args)
}
