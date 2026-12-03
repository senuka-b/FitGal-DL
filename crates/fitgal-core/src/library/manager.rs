//! The library actor: one task that owns every game's library entry.
//!
//! Nothing else touches the data. Other code sends commands through a
//! [`LibraryHandle`] and listens to [`LibraryEvent`]s, so there is no lock.
//! The pattern is the one of `queue/manager.rs`.
//!
//! The loop waits for three things and handles one at a time:
//!
//! 1. a command from a handle;
//! 2. a [`Finished`] report from a background job (a checksum check, a setup
//!    program, a game session);
//! 3. a 250 ms tick that publishes the checksum progress.
//!
//! Every background job carries a **run number**. The slot remembers the run
//! it is waiting for; a report with another number (the job was cancelled,
//! the game forgotten, "I installed it myself" was clicked) is dropped. This
//! is why a quick CHECK, CANCEL, CHECK never leaves a state stuck.
//!
//! The actor does a few short file-system calls itself: a scan of the game's
//! folders (the repack, at most 5000 entries for executables, a cover file of
//! at most 8 MiB) and the small `library.json`. On a slow disk or a network
//! share these can stall the loop briefly; that is accepted for now. The
//! unbounded work, hashing, runs in `spawn_blocking` with a cancel flag, and
//! the installer's folder search runs there too.

#[cfg(test)]
#[path = "manager_tests.rs"]
mod manager_tests;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::time::{Instant, MissedTickBehavior, interval_at};

use super::cover::{self, CoverError};
use super::exe::rank_executables;
use super::installdirs::{new_install_dirs, pick_install_folder};
use super::layout::{Repack, find_repack};
use super::md5::{CheckReason, VerifyOutcome, failure_message, plan_checks, verify};
use super::proton::{RunnerReport, detect_runners};
use super::runner::{
    ExitInfo, ProcessRunner, RunArgs, RunSpec, Runner, RunnerOptions, choose_runner, install_roots,
    prefix_for, run_args_of, validate_launch,
};
use super::store::{load_library, save_library};
use super::{
    Install, LaunchSettings, LibraryEntry, LibraryError, LibraryEvent, LibraryView, RepackView,
    RunnerPick, rebase,
};
use crate::error::StoreError;
use crate::queue::GameId;

/// How many commands may wait for the actor.
const COMMAND_BUFFER: usize = 256;

/// How many events a slow listener may fall behind before it loses some.
const EVENT_CAPACITY: usize = 1024;

/// How often checksum progress is published (at most four events a second).
const PROGRESS_TICK: Duration = Duration::from_millis(250);

/// Finds a program by name on `PATH` (`None` when it is not there).
pub type ProgramLookup = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;

/// The settings the library reads. Kept in memory; the settings file is owned elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryOptions {
    /// Whether the shell should start a check when an extraction finishes.
    pub verify_after_extract: bool,
    /// The Wine prefix; `None` uses `<data>/wine-prefix`.
    pub wine_prefix: Option<PathBuf>,
    /// A Proton folder; `None` uses Wine from the system.
    pub proton_path: Option<PathBuf>,
}

impl Default for LibraryOptions {
    fn default() -> Self {
        LibraryOptions {
            verify_after_extract: true,
            wine_prefix: None,
            proton_path: None,
        }
    }
}

/// Everything [`spawn_library`] needs.
pub struct LibraryConfig {
    /// Where `library.json`, `covers/` and the default Wine prefix live.
    pub data_dir: PathBuf,
    /// Starts setup programs and games (a fake in tests).
    pub runner: Arc<dyn ProcessRunner>,
    /// The starting options.
    pub options: LibraryOptions,
    /// True on Windows: programs are run directly.
    pub is_windows: bool,
    /// Finds a program on `PATH` (used to find Wine).
    pub lookup: ProgramLookup,
    /// The user's home folder (to find the Steam client for Proton).
    pub home: Option<PathBuf>,
    /// The Windows `%ProgramFiles%` folders (empty on Linux).
    pub program_files: Vec<PathBuf>,
}

/// Loads `library.json`, starts the actor and returns the handle to talk to it.
/// Nothing runs by itself: no check, no process (a restart loads `Verifying`
/// as `NotChecked` and `SettingUp` as `Ready`, see [`LibraryEntry`]).
pub async fn spawn_library(config: LibraryConfig) -> Result<LibraryHandle, StoreError> {
    let games: HashMap<GameId, LibraryEntry> = load_blocking(config.data_dir.clone()).await?;
    let slots: HashMap<GameId, Slot> = games
        .into_iter()
        .map(|(game, entry)| {
            let slot = Slot {
                entry,
                ..Slot::default()
            };
            (game, slot)
        })
        .collect();

    let (command_sender, commands) = mpsc::channel(COMMAND_BUFFER);
    let (events, _first_listener) = broadcast::channel(EVENT_CAPACITY);
    let (finished_sender, finished) = mpsc::unbounded_channel();

    let covers_dir: PathBuf = config.data_dir.join("covers");
    let manager = Manager {
        env: Env {
            data_dir: config.data_dir,
            covers_dir: covers_dir.clone(),
            process: config.runner,
            options: config.options,
            is_windows: config.is_windows,
            lookup: config.lookup,
            home: config.home,
            program_files: config.program_files,
        },
        slots,
        cover_tried: HashSet::new(),
        forgotten: HashSet::new(),
        events: events.clone(),
        finished_sender,
        next_run: 0,
    };
    tokio::spawn(manager.run(commands, finished));
    Ok(LibraryHandle {
        commands: command_sender,
        events,
        covers_dir,
    })
}

/// Reads `library.json` on a blocking thread.
async fn load_blocking(dir: PathBuf) -> Result<HashMap<GameId, LibraryEntry>, StoreError> {
    match tokio::task::spawn_blocking(move || load_library(&dir)).await {
        Ok(result) => result,
        Err(join_error) => Err(StoreError::Io(io::Error::other(join_error))),
    }
}

// ----- the handle -----

/// A request to the actor.
enum Command {
    Probe {
        game: GameId,
        folder: PathBuf,
        name: String,
    },
    Verify {
        game: GameId,
        folder: PathBuf,
    },
    CancelVerify(GameId),
    InstallAnyway(GameId),
    LaunchSetup {
        game: GameId,
        folder: PathBuf,
        name: String,
    },
    MarkInstalled(GameId),
    SetInstallFolder {
        game: GameId,
        folder: PathBuf,
        name: String,
        reply: oneshot::Sender<Result<(), LibraryError>>,
    },
    AdoptLocal {
        game: GameId,
        name: String,
        folder: PathBuf,
        exe: PathBuf,
        reply: oneshot::Sender<Result<(), LibraryError>>,
    },
    SetExecutable {
        game: GameId,
        path: PathBuf,
        reply: oneshot::Sender<Result<(), LibraryError>>,
    },
    ClearExecutable {
        game: GameId,
        name: String,
    },
    Play(GameId),
    SetLaunch {
        game: GameId,
        launch: LaunchSettings,
        reply: oneshot::Sender<Result<(), LibraryError>>,
    },
    SetCover {
        game: GameId,
        path: PathBuf,
        reply: oneshot::Sender<Result<(), LibraryError>>,
    },
    ClearCover(GameId),
    CoverName {
        game: GameId,
        reply: oneshot::Sender<Option<String>>,
    },
    ClaimCoverTry {
        game: GameId,
        reply: oneshot::Sender<bool>,
    },
    CoverWanted {
        game: GameId,
        reply: oneshot::Sender<bool>,
    },
    SetPageCover {
        game: GameId,
        ext: &'static str,
        bytes: Vec<u8>,
        reply: oneshot::Sender<Result<bool, LibraryError>>,
    },
    SetOptions(LibraryOptions),
    Forget(GameId),
    Snapshot(oneshot::Sender<Vec<LibraryView>>),
    Runners(oneshot::Sender<RunnerReport>),
    Shutdown(oneshot::Sender<()>),
    RebasePaths {
        game: GameId,
        from: PathBuf,
        to: PathBuf,
        reply: oneshot::Sender<Result<(), LibraryError>>,
    },
    SetMoving {
        game: GameId,
        moving: bool,
        reply: oneshot::Sender<Result<(), LibraryError>>,
    },
}

/// Talks to the library actor. Cheap to clone.
///
/// A method fails with [`LibraryError::Stopped`] when the actor is gone. The
/// ones that validate their input (`set_install_folder`, `set_executable`,
/// `set_cover`) also report why the input was refused; the others only change
/// state, which the events then show.
#[derive(Clone)]
pub struct LibraryHandle {
    commands: mpsc::Sender<Command>,
    events: broadcast::Sender<LibraryEvent>,
    covers_dir: PathBuf,
}

impl LibraryHandle {
    async fn send(&self, command: Command) -> Result<(), LibraryError> {
        self.commands
            .send(command)
            .await
            .map_err(|_| LibraryError::Stopped)
    }

    /// Sends a command that carries a reply channel and waits for the answer.
    async fn ask<T>(
        &self,
        make: impl FnOnce(oneshot::Sender<T>) -> Command,
    ) -> Result<T, LibraryError> {
        let (reply, answer) = oneshot::channel();
        self.send(make(reply)).await?;
        answer.await.map_err(|_| LibraryError::Stopped)
    }

    /// Looks at the game's folder for a repack, executables and a cover, and
    /// publishes the view. Starts nothing.
    pub async fn probe(
        &self,
        game: GameId,
        folder: PathBuf,
        name: String,
    ) -> Result<(), LibraryError> {
        self.send(Command::Probe { game, folder, name }).await
    }

    /// Starts the checksum check (ignored while one runs or setup runs).
    pub async fn verify(&self, game: GameId, folder: PathBuf) -> Result<(), LibraryError> {
        self.send(Command::Verify { game, folder }).await
    }

    /// Stops the running check; the game goes back to `NotChecked`.
    pub async fn cancel_verify(&self, game: GameId) -> Result<(), LibraryError> {
        self.send(Command::CancelVerify(game)).await
    }

    /// Treats a failed or missing check as good enough: `Ready { checked: false }`.
    pub async fn install_anyway(&self, game: GameId) -> Result<(), LibraryError> {
        self.send(Command::InstallAnyway(game)).await
    }

    /// Runs the repack's `setup.exe` (ignored while a setup runs).
    pub async fn launch_setup(
        &self,
        game: GameId,
        folder: PathBuf,
        name: String,
    ) -> Result<(), LibraryError> {
        self.send(Command::LaunchSetup { game, folder, name }).await
    }

    /// The user says the game is installed.
    pub async fn mark_installed(&self, game: GameId) -> Result<(), LibraryError> {
        self.send(Command::MarkInstalled(game)).await
    }

    /// Sets the install folder by hand. It must be an existing folder.
    pub async fn set_install_folder(
        &self,
        game: GameId,
        folder: PathBuf,
        name: String,
    ) -> Result<(), LibraryError> {
        self.ask(|reply| Command::SetInstallFolder {
            game,
            folder,
            name,
            reply,
        })
        .await?
    }

    /// Adds a game that is already installed: sets its folder, marks it
    /// installed and picks `exe` as the program, in one step. The folder must
    /// be a directory and `exe` an existing `.exe` inside it (checked on
    /// canonical paths, so `..` and symlinks cannot leave the folder).
    pub async fn adopt_local(
        &self,
        game: GameId,
        name: String,
        folder: PathBuf,
        exe: PathBuf,
    ) -> Result<(), LibraryError> {
        self.ask(|reply| Command::AdoptLocal {
            game,
            name,
            folder,
            exe,
            reply,
        })
        .await?
    }

    /// Sets the program to start. It must be an existing `.exe`.
    pub async fn set_executable(&self, game: GameId, path: PathBuf) -> Result<(), LibraryError> {
        self.ask(|reply| Command::SetExecutable { game, path, reply })
            .await?
    }

    /// Goes back to the detected program.
    pub async fn clear_executable(&self, game: GameId, name: String) -> Result<(), LibraryError> {
        self.send(Command::ClearExecutable { game, name }).await
    }

    /// Starts the game and counts its play time (ignored while it runs).
    /// A failure to start shows up as `last_error` in the view.
    pub async fn play(&self, game: GameId) -> Result<(), LibraryError> {
        self.send(Command::Play(game)).await
    }

    /// Sets how the game is started: runner, own prefix, arguments and
    /// environment. Refused with a plain sentence when a value is not valid.
    pub async fn set_launch(
        &self,
        game: GameId,
        launch: LaunchSettings,
    ) -> Result<(), LibraryError> {
        self.ask(|reply| Command::SetLaunch {
            game,
            launch,
            reply,
        })
        .await?
    }

    /// Copies an image in as the game's cover.
    pub async fn set_cover(&self, game: GameId, path: PathBuf) -> Result<(), LibraryError> {
        self.ask(|reply| Command::SetCover { game, path, reply })
            .await?
    }

    /// Removes the cover (only the copy inside the app's data folder).
    pub async fn clear_cover(&self, game: GameId) -> Result<(), LibraryError> {
        self.send(Command::ClearCover(game)).await
    }

    /// True when the game has no cover and the user has not removed one, so a
    /// cover taken from its FitGirl page would be welcome.
    pub async fn cover_wanted(&self, game: GameId) -> Result<bool, LibraryError> {
        self.ask(|reply| Command::CoverWanted { game, reply }).await
    }

    /// True the first time it is asked about `game` in this run, false
    /// afterwards. Used to try a page cover at most once per run; not saved.
    pub async fn claim_cover_try(&self, game: GameId) -> Result<bool, LibraryError> {
        self.ask(|reply| Command::ClaimCoverTry { game, reply })
            .await
    }

    /// Stores a picture fetched from the game's page as its cover, but only
    /// if the game still has no cover and none was removed (the user may
    /// have picked or removed one while the picture downloaded). `ext` is a
    /// cover extension (`png`, `jpg`, `webp`, `gif`). Returns whether it was
    /// stored.
    pub async fn set_page_cover(
        &self,
        game: GameId,
        ext: &'static str,
        bytes: Vec<u8>,
    ) -> Result<bool, LibraryError> {
        self.ask(|reply| Command::SetPageCover {
            game,
            ext,
            bytes,
            reply,
        })
        .await?
    }

    /// The cover as a `data:` URL, if the game has one.
    pub async fn cover(&self, game: GameId) -> Result<Option<String>, LibraryError> {
        let name: Option<String> = self.ask(|reply| Command::CoverName { game, reply }).await?;
        let Some(name) = name else {
            return Ok(None);
        };
        // Reading and encoding up to 8 MiB happens here, not in the actor.
        let covers_dir: PathBuf = self.covers_dir.clone();
        let read =
            tokio::task::spawn_blocking(move || cover::cover_data_url(&covers_dir, &name)).await;
        match read {
            Ok(Ok(url)) => Ok(Some(url)),
            Ok(Err(error)) => {
                tracing::debug!("cover not readable: {error}");
                Ok(None)
            }
            Err(join_error) => Err(LibraryError::Io(join_error.to_string())),
        }
    }

    /// Changes the options (in memory).
    pub async fn set_options(&self, options: LibraryOptions) -> Result<(), LibraryError> {
        self.send(Command::SetOptions(options)).await
    }

    /// Drops the game's entry and its copied cover, and stops its check.
    /// No install folder is touched.
    pub async fn forget(&self, game: GameId) -> Result<(), LibraryError> {
        self.send(Command::Forget(game)).await
    }

    /// After the game's folder moved from `from` to `to`: rewrites the install
    /// folder, the program and a Proton folder that are `from` or inside it,
    /// saves, and publishes the new view. Other paths stay. A game the
    /// library has no entry for is left alone.
    pub async fn rebase_paths(
        &self,
        game: GameId,
        from: PathBuf,
        to: PathBuf,
    ) -> Result<(), LibraryError> {
        self.ask(|reply| Command::RebasePaths {
            game,
            from,
            to,
            reply,
        })
        .await?
    }

    /// Flags the game as being moved (`true`) or not (`false`). While it is
    /// flagged, checking, setup and play are refused with
    /// [`LibraryError::Moving`] (shown as the view's `last_error`).
    /// Flagging fails with [`LibraryError::Busy`] while the game is being
    /// checked, is running setup or is being played. Clearing a flag that is
    /// not set does nothing.
    pub async fn set_moving(&self, game: GameId, moving: bool) -> Result<(), LibraryError> {
        self.ask(|reply| Command::SetMoving {
            game,
            moving,
            reply,
        })
        .await?
    }

    /// A view of every known game.
    pub async fn snapshot(&self) -> Result<Vec<LibraryView>, LibraryError> {
        self.ask(Command::Snapshot).await
    }

    /// Wine and the Proton installs found on this machine. The folder scan
    /// runs on a blocking thread, each time this is called.
    pub async fn runners(&self) -> Result<RunnerReport, LibraryError> {
        self.ask(Command::Runners).await
    }

    /// A new listener for library events.
    pub fn subscribe(&self) -> broadcast::Receiver<LibraryEvent> {
        self.events.subscribe()
    }

    /// Stops checks, adds the time of running games, saves and stops the actor.
    /// Setup programs and games keep running.
    pub async fn shutdown(&self) -> Result<(), LibraryError> {
        self.ask(Command::Shutdown).await
    }
}

// ----- the actor's data -----

/// What never changes while the actor runs, apart from the options.
struct Env {
    data_dir: PathBuf,
    covers_dir: PathBuf,
    process: Arc<dyn ProcessRunner>,
    options: LibraryOptions,
    is_windows: bool,
    lookup: ProgramLookup,
    home: Option<PathBuf>,
    program_files: Vec<PathBuf>,
}

/// A checksum check that is running.
struct RunningVerify {
    run: u64,
    /// Set to stop the hashing thread.
    cancel: Arc<AtomicBool>,
    /// The hashing thread's latest percent; the tick copies it out.
    percent: Arc<AtomicU8>,
}

/// A game session that is running.
struct Playing {
    run: u64,
    started: Instant,
}

/// One game: the saved entry plus what is only known while the app runs.
#[derive(Default)]
struct Slot {
    entry: LibraryEntry,
    /// The game's download folder, as the shell last told us.
    folder: Option<PathBuf>,
    /// The game's name, as the shell last told us.
    name: String,
    repack: Option<Repack>,
    checksum_files: u32,
    candidates: Vec<PathBuf>,
    last_error: Option<String>,
    verify: Option<RunningVerify>,
    /// The run number of the running setup, if any.
    setup: Option<u64>,
    /// The run number of a setup the user gave up waiting for (the installer
    /// itself may still be alive). Cleared when its report arrives; no new
    /// setup starts until then.
    orphan_setup: Option<u64>,
    play: Option<Playing>,
    /// The last percent sent as a `VerifyProgress` event.
    announced_percent: Option<u8>,
    /// True while the shell moves the game's folder; verify, setup and play are refused.
    moving: bool,
}

/// What a background job reports back.
enum Finished {
    Verify {
        game: GameId,
        run: u64,
        result: Result<CheckResult, LibraryError>,
    },
    Setup {
        game: GameId,
        run: u64,
        result: io::Result<ExitInfo>,
        found: Detected,
    },
    Play {
        game: GameId,
        run: u64,
        result: io::Result<ExitInfo>,
    },
}

/// The result of the hashing job.
enum CheckResult {
    /// The repack has no checksum list (or no usable line in it).
    NoList,
    /// The check ran; the outcome includes lines refused for leaving the repack.
    Done(VerifyOutcome),
}

/// What looking around after a successful setup found.
#[derive(Default)]
struct Detected {
    folder: Option<PathBuf>,
    candidates: Vec<PathBuf>,
}

/// Where and how to look for a new install folder after setup.
struct InstallSearch {
    roots: Vec<PathBuf>,
    since: SystemTime,
    name: String,
}

struct Manager {
    env: Env,
    slots: HashMap<GameId, Slot>,
    /// Games removed during this run: a late page cover must not bring them back.
    forgotten: HashSet<GameId>,
    /// Games whose page cover was tried in this run (not saved).
    cover_tried: HashSet<GameId>,
    events: broadcast::Sender<LibraryEvent>,
    finished_sender: mpsc::UnboundedSender<Finished>,
    next_run: u64,
}

impl Manager {
    /// The loop. Returns after a shutdown, once the entries are saved.
    async fn run(
        mut self,
        mut commands: mpsc::Receiver<Command>,
        mut finished: mpsc::UnboundedReceiver<Finished>,
    ) {
        let mut tick = interval_at(Instant::now() + PROGRESS_TICK, PROGRESS_TICK);
        tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                command = commands.recv() => match command {
                    Some(command) => {
                        if self.handle_command(command) {
                            return;
                        }
                    }
                    None => {
                        // Every handle was dropped: stop like a shutdown would.
                        self.shut_down();
                        return;
                    }
                },
                Some(done) = finished.recv() => self.handle_finished(done),
                _ = tick.tick() => self.publish_progress(),
            }
        }
    }

    /// Handles one command; true when the actor must stop.
    fn handle_command(&mut self, command: Command) -> bool {
        match command {
            Command::Probe { game, folder, name } => self.probe(game, folder, name),
            Command::Verify { game, folder } => self.start_verify(game, folder),
            Command::CancelVerify(game) => self.cancel_verify(game),
            Command::InstallAnyway(game) => self.install_anyway(game),
            Command::LaunchSetup { game, folder, name } => self.launch_setup(game, folder, name),
            Command::MarkInstalled(game) => self.mark_installed(game),
            Command::SetInstallFolder {
                game,
                folder,
                name,
                reply,
            } => {
                let _ = reply.send(self.set_install_folder(game, folder, name));
            }
            Command::AdoptLocal {
                game,
                name,
                folder,
                exe,
                reply,
            } => {
                let _ = reply.send(self.adopt_local(game, name, folder, exe));
            }
            Command::SetExecutable { game, path, reply } => {
                let _ = reply.send(self.set_executable(game, &path));
            }
            Command::ClearExecutable { game, name } => self.clear_executable(game, name),
            Command::Play(game) => self.play(game),
            Command::SetLaunch {
                game,
                launch,
                reply,
            } => {
                let _ = reply.send(self.set_launch(game, launch));
            }
            Command::SetCover { game, path, reply } => {
                let _ = reply.send(self.set_cover(game, &path));
            }
            Command::ClearCover(game) => self.clear_cover(game),
            Command::CoverName { game, reply } => {
                let name: Option<String> =
                    self.slots.get(&game).and_then(|s| s.entry.cover.clone());
                let _ = reply.send(name);
            }
            Command::ClaimCoverTry { game, reply } => {
                let _ = reply.send(self.cover_tried.insert(game));
            }
            Command::CoverWanted { game, reply } => {
                // A game the library has not looked at yet wants a cover too.
                let wanted: bool = match self.slots.get(&game) {
                    Some(slot) => slot.entry.cover.is_none() && !slot.entry.cover_cleared,
                    None => !self.forgotten.contains(&game),
                };
                let _ = reply.send(wanted);
            }
            Command::SetPageCover {
                game,
                ext,
                bytes,
                reply,
            } => {
                let _ = reply.send(self.set_page_cover(game, ext, &bytes));
            }
            Command::Runners(reply) => {
                let home: Option<PathBuf> = self.env.home.clone();
                let lookup: ProgramLookup = self.env.lookup.clone();
                tokio::spawn(async move {
                    let scan = tokio::task::spawn_blocking(move || {
                        detect_runners(home.as_deref(), &*lookup)
                    })
                    .await;
                    if let Ok(report) = scan {
                        let _ = reply.send(report);
                    }
                });
            }
            Command::SetOptions(options) => self.env.options = options,
            Command::RebasePaths {
                game,
                from,
                to,
                reply,
            } => {
                let _ = reply.send(self.rebase_paths(game, &from, &to));
            }
            Command::SetMoving {
                game,
                moving,
                reply,
            } => {
                let _ = reply.send(self.set_moving(game, moving));
            }
            Command::Forget(game) => self.forget(game),
            Command::Snapshot(reply) => {
                let views: Vec<LibraryView> = self
                    .slots
                    .iter()
                    .map(|(game, slot)| view_of(*game, slot))
                    .collect();
                let _ = reply.send(views);
            }
            Command::Shutdown(reply) => {
                self.shut_down();
                let _ = reply.send(());
                return true;
            }
        }
        false
    }

    // ----- helpers -----

    fn next_run(&mut self) -> u64 {
        self.next_run += 1;
        self.next_run
    }

    /// Sends the game's current view.
    fn publish(&self, game: GameId) {
        if let Some(slot) = self.slots.get(&game) {
            // No listener is not an error.
            let _ = self.events.send(LibraryEvent::Changed(view_of(game, slot)));
        }
    }

    /// Writes `library.json`. Entries that hold nothing are left out.
    fn save(&self) {
        let games: HashMap<GameId, LibraryEntry> = self
            .slots
            .iter()
            .filter(|(_, slot)| slot.entry != LibraryEntry::default())
            .map(|(game, slot)| (*game, slot.entry.clone()))
            .collect();
        if let Err(error) = save_library(&self.env.data_dir, &games) {
            tracing::warn!("could not save library.json: {error}");
        }
    }

    /// Saves and publishes, the end of every state change.
    fn commit(&self, game: GameId) {
        self.save();
        self.publish(game);
    }

    // ----- probe -----

    fn probe(&mut self, game: GameId, folder: PathBuf, name: String) {
        let slot: &mut Slot = self.slots.entry(game).or_default();
        slot.folder = Some(folder);
        slot.name = name;
        if rescan(slot, game, &self.env.covers_dir) {
            self.save();
        }
        self.publish(game);
    }

    // ----- moving the game's folder -----

    /// Rewrites the paths that are `from` or inside it, then saves and publishes.
    fn rebase_paths(&mut self, game: GameId, from: &Path, to: &Path) -> Result<(), LibraryError> {
        let Some(slot) = self.slots.get_mut(&game) else {
            return Ok(());
        };
        let entry: &mut LibraryEntry = &mut slot.entry;
        let mut changed: bool = rebase_in_place(&mut entry.install_folder, from, to);
        changed |= rebase_in_place(&mut entry.executable, from, to);
        if let RunnerPick::Proton { folder } = &mut entry.launch.runner
            && let Some(moved) = rebase(folder, from, to)
        {
            *folder = moved;
            changed = true;
        }
        // The candidates are looked up again on the next probe; until then keep them in step.
        for candidate in &mut slot.candidates {
            if let Some(moved) = rebase(candidate, from, to) {
                *candidate = moved;
            }
        }
        if changed {
            self.commit(game);
        }
        Ok(())
    }

    /// Sets or clears the "being moved" flag. Setting it needs an idle game.
    fn set_moving(&mut self, game: GameId, moving: bool) -> Result<(), LibraryError> {
        if !moving {
            let Some(slot) = self.slots.get_mut(&game) else {
                return Ok(());
            };
            slot.moving = false;
            // A "being moved" refusal must not outlive the move.
            if slot.last_error.as_deref() == Some(LibraryError::Moving.to_string().as_str()) {
                slot.last_error = None;
                self.publish(game);
            }
            return Ok(());
        }
        let slot: &mut Slot = self.slots.entry(game).or_default();
        let busy: bool = slot.verify.is_some()
            || slot.setup.is_some()
            || slot.orphan_setup.is_some()
            || slot.play.is_some();
        if busy {
            return Err(LibraryError::Busy);
        }
        slot.moving = true;
        Ok(())
    }

    // ----- verify -----

    fn start_verify(&mut self, game: GameId, folder: PathBuf) {
        let run: u64 = self.next_run();
        let slot: &mut Slot = self.slots.entry(game).or_default();
        if slot.moving {
            tracing::debug!("verify refused: the game is being moved");
            slot.last_error = Some(LibraryError::Moving.to_string());
            self.publish(game);
            return;
        }
        slot.folder = Some(folder);
        // A game that is installed or running keeps its Install and Play controls.
        let refused: bool = slot.verify.is_some()
            || slot.play.is_some()
            || matches!(
                slot.entry.install,
                Install::SettingUp { .. } | Install::Installed
            );
        if refused {
            tracing::debug!("verify ignored: a check, a setup or a game is running, or installed");
            return;
        }
        let changed: bool = rescan(slot, game, &self.env.covers_dir);
        let Some(repack) = slot.repack.clone() else {
            tracing::debug!("verify ignored: no repack found");
            if changed {
                self.save();
            }
            self.publish(game);
            return;
        };

        let cancel = Arc::new(AtomicBool::new(false));
        let percent = Arc::new(AtomicU8::new(0));
        slot.verify = Some(RunningVerify {
            run,
            cancel: cancel.clone(),
            percent: percent.clone(),
        });
        slot.announced_percent = None;
        slot.last_error = None;
        slot.entry.install = Install::Verifying { percent: 0 };

        let sender = self.finished_sender.clone();
        tokio::spawn(async move {
            let work = move || run_check(&repack, &cancel, &percent);
            let result: Result<CheckResult, LibraryError> =
                match tokio::task::spawn_blocking(work).await {
                    Ok(result) => result,
                    Err(join_error) => Err(LibraryError::Io(join_error.to_string())),
                };
            let _ = sender.send(Finished::Verify { game, run, result });
        });
        // Not saved: `Verifying` is never written.
        self.publish(game);
    }

    fn cancel_verify(&mut self, game: GameId) {
        let Some(slot) = self.slots.get_mut(&game) else {
            return;
        };
        let Some(running) = slot.verify.take() else {
            return;
        };
        running.cancel.store(true, Ordering::Relaxed);
        slot.announced_percent = None;
        slot.entry.install = Install::NotChecked;
        self.commit(game);
    }

    fn install_anyway(&mut self, game: GameId) {
        let Some(slot) = self.slots.get_mut(&game) else {
            return;
        };
        if matches!(
            slot.entry.install,
            Install::VerifyFailed { .. } | Install::NotChecked
        ) {
            slot.entry.install = Install::Ready { checked: false };
            self.commit(game);
        }
    }

    /// Copies each running check's percent out and publishes the changes.
    fn publish_progress(&mut self) {
        for (game, slot) in &mut self.slots {
            let Some(running) = &slot.verify else {
                continue;
            };
            let percent: u8 = running.percent.load(Ordering::Relaxed);
            if slot.announced_percent != Some(percent) {
                slot.announced_percent = Some(percent);
                slot.entry.install = Install::Verifying { percent };
                let _ = self.events.send(LibraryEvent::VerifyProgress {
                    game: *game,
                    percent,
                });
            }
        }
    }

    // ----- setup -----

    fn launch_setup(&mut self, game: GameId, folder: PathBuf, name: String) {
        let launch: LaunchSettings = self
            .slots
            .get(&game)
            .map(|slot| slot.entry.launch.clone())
            .unwrap_or_default();
        let runner: Result<Runner, String> = choose(&self.env, &launch, game);
        let run: u64 = self.next_run();
        let slot: &mut Slot = self.slots.entry(game).or_default();
        if slot.moving {
            tracing::debug!("launch setup refused: the game is being moved");
            slot.last_error = Some(LibraryError::Moving.to_string());
            self.publish(game);
            return;
        }
        slot.folder = Some(folder);
        slot.name = name;

        let busy: bool = slot.verify.is_some()
            || slot.setup.is_some()
            || slot.orphan_setup.is_some()
            || slot.play.is_some();
        let allowed: bool = matches!(
            slot.entry.install,
            Install::Ready { .. }
                | Install::SetupFailed { .. }
                | Install::NotChecked
                | Install::Installed
        );
        if busy || !allowed {
            tracing::debug!("launch setup ignored: busy or not allowed in this state");
            return;
        }
        rescan(slot, game, &self.env.covers_dir);
        slot.last_error = None;

        let outcome: Result<(Runner, Repack), String> = match (runner, slot.repack.clone()) {
            (_, None) => Err("No setup.exe was found in this game's folder.".to_owned()),
            (Err(message), _) => Err(message),
            (Ok(runner), Some(repack)) => Ok((runner, repack)),
        };
        let (runner, repack) = match outcome {
            Ok(pair) => pair,
            Err(message) => {
                slot.entry.install = Install::SetupFailed { message };
                self.commit(game);
                return;
            }
        };

        let checked: bool = matches!(slot.entry.install, Install::Ready { checked: true });
        slot.entry.install = Install::SettingUp { checked };
        slot.setup = Some(run);

        let spec = RunSpec::for_program(
            &runner,
            &repack.setup,
            self.env.home.as_deref(),
            &RunArgs::default(),
        );
        let search = InstallSearch {
            roots: install_roots(&runner, &self.env.program_files),
            since: SystemTime::now(),
            name: slot.name.clone(),
        };
        let process = self.env.process.clone();
        let sender = self.finished_sender.clone();
        tokio::spawn(run_setup(process, spec, search, sender, game, run));
        // Not saved: `SettingUp` is never written.
        self.publish(game);
    }

    fn mark_installed(&mut self, game: GameId) {
        let Some(slot) = self.slots.get_mut(&game) else {
            return;
        };
        abandon_runs(slot);
        slot.entry.install = Install::Installed;
        self.commit(game);
    }

    // ----- install folder and executable -----

    fn set_install_folder(
        &mut self,
        game: GameId,
        folder: PathBuf,
        name: String,
    ) -> Result<(), LibraryError> {
        match std::fs::metadata(&folder) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(LibraryError::InvalidPath("That is not a folder.".into())),
            Err(_) => {
                return Err(LibraryError::InvalidPath(
                    "That folder does not exist.".into(),
                ));
            }
        }
        let slot: &mut Slot = self.slots.entry(game).or_default();
        abandon_runs(slot);
        slot.name = name;
        slot.entry.install_folder = Some(folder);
        slot.entry.install = Install::Installed;
        slot.last_error = None;
        refresh_candidates(slot);
        self.commit(game);
        Ok(())
    }

    fn adopt_local(
        &mut self,
        game: GameId,
        name: String,
        folder: PathBuf,
        exe: PathBuf,
    ) -> Result<(), LibraryError> {
        let folder_real: PathBuf = match std::fs::canonicalize(&folder) {
            Ok(real) if real.is_dir() => real,
            Ok(_) => return Err(LibraryError::InvalidPath("That is not a folder.".into())),
            Err(_) => {
                return Err(LibraryError::InvalidPath(
                    "That folder does not exist.".into(),
                ));
            }
        };
        let is_exe: bool = exe
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"));
        if !is_exe {
            return Err(LibraryError::InvalidPath(
                "Pick a program file (.exe).".into(),
            ));
        }
        let exe_real: PathBuf = match std::fs::canonicalize(&exe) {
            Ok(real) if real.is_file() => real,
            _ => {
                return Err(LibraryError::InvalidPath(
                    "That file does not exist.".into(),
                ));
            }
        };
        if !exe_real.starts_with(&folder_real) {
            return Err(LibraryError::InvalidPath(
                "The program must be inside the game's folder.".into(),
            ));
        }
        let slot: &mut Slot = self.slots.entry(game).or_default();
        abandon_runs(slot);
        slot.name = name;
        slot.entry.install_folder = Some(folder);
        slot.entry.install = Install::Installed;
        slot.entry.executable = Some(exe);
        slot.entry.executable_chosen = true;
        slot.last_error = None;
        refresh_candidates(slot);
        self.commit(game);
        Ok(())
    }

    fn set_executable(&mut self, game: GameId, path: &Path) -> Result<(), LibraryError> {
        let Some(slot) = self.slots.get_mut(&game) else {
            return Err(LibraryError::UnknownGame);
        };
        let is_exe: bool = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"));
        if !is_exe {
            return Err(LibraryError::InvalidPath(
                "Pick a program file (.exe).".into(),
            ));
        }
        if !std::fs::metadata(path).is_ok_and(|meta| meta.is_file()) {
            return Err(LibraryError::InvalidPath(
                "That file does not exist.".into(),
            ));
        }
        slot.entry.executable = Some(path.to_path_buf());
        slot.entry.executable_chosen = true;
        slot.last_error = None;
        self.commit(game);
        Ok(())
    }

    fn clear_executable(&mut self, game: GameId, name: String) {
        let Some(slot) = self.slots.get_mut(&game) else {
            return;
        };
        slot.name = name;
        slot.entry.executable_chosen = false;
        slot.entry.executable = None;
        refresh_candidates(slot);
        self.commit(game);
    }

    // ----- play -----

    fn play(&mut self, game: GameId) {
        let Some(launch) = self.slots.get(&game).map(|slot| slot.entry.launch.clone()) else {
            return;
        };
        let runner: Result<Runner, String> = choose(&self.env, &launch, game);
        let run: u64 = self.next_run();
        let Some(slot) = self.slots.get_mut(&game) else {
            return;
        };
        if slot.play.is_some() {
            tracing::debug!("play ignored: the game is already running");
            return;
        }
        if slot.moving {
            tracing::debug!("play refused: the game is being moved");
            slot.last_error = Some(LibraryError::Moving.to_string());
            self.publish(game);
            return;
        }
        slot.last_error = None;

        let exe: Result<PathBuf, String> = match (&slot.entry.install, &slot.entry.executable) {
            (Install::Installed, Some(exe)) => Ok(exe.clone()),
            (Install::Installed, None) => Err(LibraryError::NoExecutable.to_string()),
            _ => Err(LibraryError::NotInstalled.to_string()),
        };
        let exe: PathBuf = match exe {
            Ok(exe) => exe,
            Err(message) => {
                slot.last_error = Some(message);
                self.publish(game);
                return;
            }
        };
        let runner: Runner = match runner {
            Ok(runner) => runner,
            Err(message) => {
                slot.last_error = Some(message);
                self.publish(game);
                return;
            }
        };

        slot.play = Some(Playing {
            run,
            started: Instant::now(),
        });
        let spec = RunSpec::for_program(
            &runner,
            &exe,
            self.env.home.as_deref(),
            &run_args_of(&slot.entry.launch),
        );
        let process = self.env.process.clone();
        let sender = self.finished_sender.clone();
        tokio::spawn(async move {
            let result: io::Result<ExitInfo> = run_guarded(process, spec).await;
            let _ = sender.send(Finished::Play { game, run, result });
        });
        // Not saved: `playing` is never written.
        self.publish(game);
    }

    fn set_launch(&mut self, game: GameId, launch: LaunchSettings) -> Result<(), LibraryError> {
        let Some(slot) = self.slots.get_mut(&game) else {
            return Err(LibraryError::UnknownGame);
        };
        validate_launch(&launch).map_err(LibraryError::InvalidPath)?;
        slot.entry.launch = launch;
        slot.last_error = None;
        self.commit(game);
        Ok(())
    }

    // ----- cover -----

    fn set_cover(&mut self, game: GameId, path: &Path) -> Result<(), LibraryError> {
        let Some(slot) = self.slots.get_mut(&game) else {
            return Err(LibraryError::UnknownGame);
        };
        let key: String = game_key(game)?;
        let name: String =
            cover::import_cover(path, &self.env.covers_dir, &key).map_err(cover_error)?;
        slot.entry.cover = Some(name);
        slot.entry.cover_cleared = false;
        self.commit(game);
        Ok(())
    }

    /// Takes a cover fetched from the game's page, unless the game got one
    /// (or the user removed one) in the meantime. A game still downloading has
    /// no entry yet; it gets one here, so its cover shows while it downloads.
    fn set_page_cover(
        &mut self,
        game: GameId,
        ext: &str,
        bytes: &[u8],
    ) -> Result<bool, LibraryError> {
        if self.forgotten.contains(&game) {
            return Err(LibraryError::UnknownGame);
        }
        let slot: &mut Slot = self.slots.entry(game).or_default();
        if slot.entry.cover.is_some() || slot.entry.cover_cleared {
            return Ok(false);
        }
        let key: String = game_key(game)?;
        let name: String = cover::store_cover_bytes(bytes, &self.env.covers_dir, &key, ext)
            .map_err(cover_error)?;
        slot.entry.cover = Some(name);
        self.commit(game);
        Ok(true)
    }

    fn clear_cover(&mut self, game: GameId) {
        let Some(slot) = self.slots.get_mut(&game) else {
            return;
        };
        // Whatever the cover was (picked or found), do not look for one again.
        slot.entry.cover_cleared = true;
        let Some(name) = slot.entry.cover.take() else {
            self.commit(game);
            return;
        };
        if let Err(error) = cover::remove_cover(&self.env.covers_dir, &name) {
            tracing::warn!("could not delete a cover: {error}");
        }
        self.commit(game);
    }

    // ----- forget and shutdown -----

    fn forget(&mut self, game: GameId) {
        self.forgotten.insert(game);
        let Some(mut slot) = self.slots.remove(&game) else {
            return;
        };
        abandon_runs(&mut slot);
        if let Some(name) = &slot.entry.cover
            && let Err(error) = cover::remove_cover(&self.env.covers_dir, name)
        {
            tracing::warn!("could not delete a cover: {error}");
        }
        self.save();
        let _ = self.events.send(LibraryEvent::Removed(game));
    }

    /// Stops the checks, adds the time of games that are still running, saves.
    /// Setup programs and games are left alone.
    fn shut_down(&mut self) {
        for slot in self.slots.values_mut() {
            if let Some(running) = slot.verify.take() {
                running.cancel.store(true, Ordering::Relaxed);
            }
            if let Some(session) = slot.play.take() {
                add_play_time(&mut slot.entry, session.started.elapsed());
            }
        }
        self.save();
    }

    // ----- reports from background jobs -----

    fn handle_finished(&mut self, done: Finished) {
        match done {
            Finished::Verify { game, run, result } => self.verify_finished(game, run, result),
            Finished::Setup {
                game,
                run,
                result,
                found,
            } => self.setup_finished(game, run, result, found),
            Finished::Play { game, run, result } => self.play_finished(game, run, result),
        }
    }

    fn verify_finished(
        &mut self,
        game: GameId,
        run: u64,
        result: Result<CheckResult, LibraryError>,
    ) {
        let Some(slot) = self.slots.get_mut(&game) else {
            return;
        };
        if slot.verify.as_ref().map(|running| running.run) != Some(run) {
            // Cancelled, forgotten or replaced by a newer check.
            return;
        }
        slot.verify = None;

        let mut reached_end: bool = false;
        slot.entry.install = match result {
            Err(error) => Install::VerifyFailed {
                bad: 0,
                message: error.to_string(),
            },
            Ok(CheckResult::NoList) => Install::Ready { checked: false },
            Ok(CheckResult::Done(outcome)) if outcome.cancelled => Install::NotChecked,
            Ok(CheckResult::Done(outcome)) => {
                reached_end = true;
                if outcome.bad.is_empty() {
                    // A list of only optional files that are missing proved nothing.
                    Install::Ready {
                        checked: outcome.checked > 0,
                    }
                } else {
                    Install::VerifyFailed {
                        bad: u32::try_from(outcome.bad.len()).unwrap_or(u32::MAX),
                        message: failure_message(&outcome),
                    }
                }
            }
        };
        if reached_end && slot.announced_percent != Some(100) {
            // The check was faster than a tick: still show it reaching the end.
            let _ = self
                .events
                .send(LibraryEvent::VerifyProgress { game, percent: 100 });
        }
        slot.announced_percent = None;
        self.commit(game);
    }

    fn setup_finished(
        &mut self,
        game: GameId,
        run: u64,
        result: io::Result<ExitInfo>,
        found: Detected,
    ) {
        let Some(slot) = self.slots.get_mut(&game) else {
            return;
        };
        if slot.orphan_setup == Some(run) {
            slot.orphan_setup = None;
            // The installer of an abandoned run ended. Its result is not wanted,
            // but the folder it made is still worth finding.
            if let Some(folder) = found.folder.filter(|_| {
                matches!(&result, Ok(ExitInfo { code: Some(0) }))
                    && slot.entry.install_folder.is_none()
            }) {
                slot.entry.install_folder = Some(folder);
                slot.candidates = found.candidates;
                apply_detection(slot);
                self.commit(game);
            }
            return;
        }
        if slot.setup != Some(run) {
            return;
        }
        slot.setup = None;
        slot.entry.install = match result {
            Ok(ExitInfo { code: Some(0) }) => {
                if let Some(folder) = found.folder {
                    slot.entry.install_folder = Some(folder);
                    slot.candidates = found.candidates;
                    apply_detection(slot);
                }
                Install::Installed
            }
            Ok(ExitInfo { code: Some(code) }) => Install::SetupFailed {
                message: format!("Setup closed with code {code}."),
            },
            Ok(ExitInfo { code: None }) => Install::SetupFailed {
                message: "Setup was stopped before it finished.".to_owned(),
            },
            Err(error) => Install::SetupFailed {
                message: format!("Setup could not be started: {error}"),
            },
        };
        self.commit(game);
    }

    fn play_finished(&mut self, game: GameId, run: u64, result: io::Result<ExitInfo>) {
        let Some(slot) = self.slots.get_mut(&game) else {
            return;
        };
        let Some(session) = slot.play.take_if(|session| session.run == run) else {
            // The actor already counted this session at shutdown.
            return;
        };
        match result {
            Ok(_) => {
                add_play_time(&mut slot.entry, session.started.elapsed());
                self.commit(game);
            }
            Err(error) => {
                slot.last_error = Some(format!("The game could not be started: {error}"));
                self.publish(game);
            }
        }
    }
}

// ----- free helpers (no access to the actor) -----

/// The runner for the game's launch settings and the current options. The
/// error is the plain sentence to show.
fn choose(env: &Env, launch: &LaunchSettings, game: GameId) -> Result<Runner, String> {
    let options = RunnerOptions {
        wine_prefix: env.options.wine_prefix.clone(),
        proton_path: env.options.proton_path.clone(),
    };
    let key: String = if launch.own_prefix {
        game_key(game).map_err(|error| error.to_string())?
    } else {
        String::new()
    };
    let prefix = prefix_for(&options, launch.own_prefix, &env.data_dir, &key);
    choose_runner(
        &options,
        &launch.runner,
        env.is_windows,
        &*env.lookup,
        &prefix,
    )
    .map_err(|error| error.to_string())
}

/// The folders to look for a repack in: `<game>/extracted`, then the game folder.
fn search_dirs(folder: Option<&Path>) -> Vec<PathBuf> {
    match folder {
        Some(folder) => vec![folder.join("extracted"), folder.to_path_buf()],
        None => Vec::new(),
    }
}

/// Looks at the disk again: the repack, the executable candidates and a cover
/// image. Returns true if the saved entry changed.
fn rescan(slot: &mut Slot, game: GameId, covers_dir: &Path) -> bool {
    let before: LibraryEntry = slot.entry.clone();

    slot.repack = find_repack(&search_dirs(slot.folder.as_deref()));
    slot.checksum_files = slot
        .repack
        .as_ref()
        .and_then(|repack| repack.md5_dir.as_deref())
        .map_or(0, count_lists);
    refresh_candidates(slot);

    if slot.entry.cover.is_none() && !slot.entry.cover_cleared {
        let mut dirs: Vec<PathBuf> = Vec::new();
        dirs.extend(slot.entry.install_folder.clone());
        dirs.extend(slot.repack.as_ref().map(|repack| repack.root.clone()));
        dirs.extend(slot.folder.clone());
        if let Some(found) = cover::find_cover(&dirs) {
            let imported: Result<String, LibraryError> = game_key(game)
                .and_then(|key| cover::import_cover(&found, covers_dir, &key).map_err(cover_error));
            match imported {
                Ok(name) => slot.entry.cover = Some(name),
                Err(error) => tracing::debug!("a cover image was found but not used: {error}"),
            }
        }
    }
    slot.entry != before
}

/// Ranks the executables of the install folder, then picks one if needed.
fn refresh_candidates(slot: &mut Slot) {
    slot.candidates = match &slot.entry.install_folder {
        Some(folder) => rank_executables(folder, &slot.name),
        None => Vec::new(),
    };
    apply_detection(slot);
}

/// Uses the best candidate as the executable, unless the user chose one that
/// still exists. A chosen executable is also kept while its install folder is
/// missing (an unmounted drive): only a folder that is there without it drops the pick.
fn apply_detection(slot: &mut Slot) {
    if slot.entry.executable_chosen {
        let exe_there: bool = slot.entry.executable.as_deref().is_some_and(Path::is_file);
        let folder_there: bool = slot
            .entry
            .install_folder
            .as_deref()
            .is_some_and(Path::is_dir);
        if exe_there || !folder_there {
            return;
        }
    }
    slot.entry.executable_chosen = false;
    slot.entry.executable = slot.candidates.first().cloned();
}

/// How many `.md5` lists a folder holds.
fn count_lists(md5_dir: &Path) -> u32 {
    let Ok(read) = std::fs::read_dir(md5_dir) else {
        return 0;
    };
    let count: usize = read
        .flatten()
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("md5"))
        })
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// Rebases an optional path in place; true when it changed.
fn rebase_in_place(path: &mut Option<PathBuf>, from: &Path, to: &Path) -> bool {
    let Some(moved) = path.as_deref().and_then(|p| rebase(p, from, to)) else {
        return false;
    };
    *path = Some(moved);
    true
}

/// Stops whatever the slot is waiting for. The reports of those jobs are
/// dropped when they arrive (their run numbers no longer match).
fn abandon_runs(slot: &mut Slot) {
    if let Some(running) = slot.verify.take() {
        running.cancel.store(true, Ordering::Relaxed);
    }
    if let Some(run) = slot.setup.take() {
        // The installer is still alive; remember it until its report arrives.
        slot.orphan_setup = Some(run);
    }
    slot.announced_percent = None;
}

/// Adds a finished session to the entry: at least one second, and the time it ended.
fn add_play_time(entry: &mut LibraryEntry, elapsed: Duration) {
    entry.play_seconds = entry.play_seconds.saturating_add(elapsed.as_secs().max(1));
    entry.last_played = Some(unix_now());
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The game id as text (its JSON form), for file names. An id that does not
/// serialise to text is refused, so no cover is ever stored under a bare extension.
fn game_key(game: GameId) -> Result<String, LibraryError> {
    match serde_json::to_value(game) {
        Ok(serde_json::Value::String(text)) if !text.is_empty() => Ok(text),
        _ => Err(LibraryError::Io("invalid game id".into())),
    }
}

fn cover_error(error: CoverError) -> LibraryError {
    match error {
        CoverError::Io(text) => LibraryError::Io(text),
        other => LibraryError::InvalidPath(other.to_string()),
    }
}

fn view_of(game: GameId, slot: &Slot) -> LibraryView {
    let repack: Option<RepackView> = slot.repack.as_ref().map(|repack| RepackView {
        setup_name: repack
            .setup
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        checksum_files: slot.checksum_files,
    });
    LibraryView {
        game,
        install: slot.entry.install.clone(),
        install_folder: slot.entry.install_folder.clone(),
        executable: slot.entry.executable.clone(),
        executable_chosen: slot.entry.executable_chosen,
        has_cover: slot.entry.cover.is_some(),
        play_seconds: slot.entry.play_seconds,
        last_played: slot.entry.last_played,
        playing: slot.play.is_some(),
        repack,
        candidates: slot.candidates.clone(),
        last_error: slot.last_error.clone(),
        launch: slot.entry.launch.clone(),
    }
}

// ----- background jobs -----

/// The blocking part of a check: read the lists, hash the files.
///
/// Lines refused for leaving the repack count as failures, shown by their
/// file name only.
fn run_check(
    repack: &Repack,
    cancel: &AtomicBool,
    percent: &AtomicU8,
) -> Result<CheckResult, LibraryError> {
    let (checks, refused) = plan_checks(repack)?;
    if checks.is_empty() && refused.is_empty() {
        return Ok(CheckResult::NoList);
    }
    let mut outcome: VerifyOutcome = verify(
        &checks,
        &mut |value| percent.store(value, Ordering::Relaxed),
        cancel,
    );
    for line in refused {
        let name: &str = line
            .rsplit(['/', '\\'])
            .find(|part| !part.is_empty())
            .unwrap_or("a listed file");
        outcome
            .bad
            .push((PathBuf::from(name), CheckReason::Refused));
    }
    Ok(CheckResult::Done(outcome))
}

/// Runs the setup program, then (when it succeeded) looks for the new install folder.
async fn run_setup(
    process: Arc<dyn ProcessRunner>,
    spec: RunSpec,
    search: InstallSearch,
    sender: mpsc::UnboundedSender<Finished>,
    game: GameId,
    run: u64,
) {
    let result: io::Result<ExitInfo> = run_guarded(process, spec).await;
    let succeeded: bool = matches!(&result, Ok(ExitInfo { code: Some(0) }));
    let found: Detected = if succeeded {
        tokio::task::spawn_blocking(move || detect_install(&search))
            .await
            .unwrap_or_default()
    } else {
        Detected::default()
    };
    let _ = sender.send(Finished::Setup {
        game,
        run,
        result,
        found,
    });
}

/// Starts the process on its own task, so a panic inside the runner becomes an
/// error here instead of a report that never comes (the game would stay
/// "playing", the setup "running", forever).
async fn run_guarded(process: Arc<dyn ProcessRunner>, spec: RunSpec) -> io::Result<ExitInfo> {
    match tokio::spawn(async move { process.run(spec).await }).await {
        Ok(result) => result,
        Err(join_error) => Err(io::Error::other(join_error.to_string())),
    }
}

/// The new install folder (if exactly one stands out) and its executables.
fn detect_install(search: &InstallSearch) -> Detected {
    let new_dirs: Vec<PathBuf> = new_install_dirs(&search.roots, search.since);
    let folder: Option<PathBuf> = pick_install_folder(&new_dirs, &search.name);
    let candidates: Vec<PathBuf> = match &folder {
        Some(folder) => rank_executables(folder, &search.name),
        None => Vec::new(),
    };
    Detected { folder, candidates }
}
