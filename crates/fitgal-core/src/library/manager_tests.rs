//! Tests of the library actor: a fake process runner, real temp folders.
//!
//! Most tests run in real time because the checksum job runs on a blocking
//! thread. The ones about play time and the second click use paused time and
//! only start jobs that are not blocking.

use std::ffi::OsString;
use std::sync::Mutex;

use ::md5::{Digest, Md5};
use futures::future::BoxFuture;
use tempfile::TempDir;
use tokio::sync::broadcast::error::RecvError;

use super::super::runner::RunnerError;
use super::super::store::LIBRARY_FILE;
use super::super::{EnvVar, RunnerPick};
use super::*;

// ----- fakes and fixtures -----

/// How the fake process goes wrong, if it does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    /// `run` resolves with an `Err`, as when the program cannot be started.
    CannotStart,
    /// `run` panics.
    Panics,
}

/// A process runner that records what it was asked to start.
struct FakeRunner {
    specs: Mutex<Vec<RunSpec>>,
    code: Option<i32>,
    delay: Duration,
    fault: Fault,
    /// A folder (with `game.exe`) to create when the process runs, like an installer.
    install_into: Option<PathBuf>,
}

impl FakeRunner {
    fn exits_with(code: i32) -> FakeRunner {
        FakeRunner {
            specs: Mutex::new(Vec::new()),
            code: Some(code),
            delay: Duration::ZERO,
            fault: Fault::None,
            install_into: None,
        }
    }

    fn faulty(fault: Fault) -> FakeRunner {
        FakeRunner {
            fault,
            ..FakeRunner::exits_with(0)
        }
    }

    fn after(mut self, delay: Duration) -> FakeRunner {
        self.delay = delay;
        self
    }

    fn installing_into(mut self, folder: PathBuf) -> FakeRunner {
        self.install_into = Some(folder);
        self
    }

    fn specs(&self) -> Vec<RunSpec> {
        self.specs.lock().unwrap().clone()
    }
}

impl ProcessRunner for FakeRunner {
    fn run(&self, spec: RunSpec) -> BoxFuture<'static, io::Result<ExitInfo>> {
        self.specs.lock().unwrap().push(spec);
        let delay: Duration = self.delay;
        let code: Option<i32> = self.code;
        let fault: Fault = self.fault;
        let install_into: Option<PathBuf> = self.install_into.clone();
        Box::pin(async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            match fault {
                Fault::None => {}
                Fault::CannotStart => return Err(io::Error::other("no such program")),
                Fault::Panics => panic!("the fake runner panics on purpose"),
            }
            if let Some(folder) = install_into {
                std::fs::create_dir_all(&folder)?;
                std::fs::write(folder.join("game.exe"), b"MZ")?;
            }
            Ok(ExitInfo { code })
        })
    }
}

struct Fixture {
    /// The app data folder.
    data: TempDir,
    /// The game's folder, with the repack in it.
    game_dir: TempDir,
    runner: Arc<FakeRunner>,
    handle: LibraryHandle,
    game: GameId,
    events: broadcast::Receiver<LibraryEvent>,
}

const NAME: &str = "Fake Game";

/// Where the fake installer puts the game (a Wine prefix inside the data folder).
fn install_dir(data: &Path) -> PathBuf {
    data.join("prefix")
        .join("drive_c")
        .join("Program Files")
        .join(NAME)
}

async fn spawn_in(data: &Path, runner: Arc<FakeRunner>, has_wine: bool) -> LibraryHandle {
    let lookup = move |name: &str| -> Option<PathBuf> {
        (has_wine && name == "wine64").then(|| PathBuf::from("/fake/wine"))
    };
    spawn_library(LibraryConfig {
        data_dir: data.to_path_buf(),
        runner,
        options: LibraryOptions {
            wine_prefix: Some(data.join("prefix")),
            ..LibraryOptions::default()
        },
        is_windows: false,
        lookup: Arc::new(lookup),
        home: None,
        program_files: Vec::new(),
    })
    .await
    .unwrap()
}

/// A fixture whose fake runner is built knowing the app data folder.
async fn fixture_with_data(
    make_runner: impl FnOnce(&Path) -> FakeRunner,
    has_wine: bool,
) -> Fixture {
    let data = TempDir::new().unwrap();
    let game_dir = TempDir::new().unwrap();
    let runner = Arc::new(make_runner(data.path()));
    let handle = spawn_in(data.path(), runner.clone(), has_wine).await;
    let events = handle.subscribe();
    Fixture {
        data,
        game_dir,
        runner,
        handle,
        game: GameId::new(),
        events,
    }
}

async fn fixture_with(runner: FakeRunner, has_wine: bool) -> Fixture {
    fixture_with_data(|_| runner, has_wine).await
}

/// A fixture whose installer succeeds at once.
async fn fixture() -> Fixture {
    fixture_with(FakeRunner::exits_with(0), true).await
}

fn md5_hex(bytes: &[u8]) -> String {
    Md5::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A repack: `setup.exe`, the given files, and (when `md5_lines` is given) `MD5/fg.md5`.
fn write_repack(dir: &Path, files: &[(&str, &[u8])], md5_lines: Option<Vec<String>>) {
    std::fs::write(dir.join("setup.exe"), b"MZ").unwrap();
    for (name, bytes) in files {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    if let Some(lines) = md5_lines {
        std::fs::create_dir_all(dir.join("MD5")).unwrap();
        std::fs::write(dir.join("MD5").join("fg.md5"), lines.join("\n")).unwrap();
    }
}

/// A repack with one good file and a matching list.
fn write_good_repack(dir: &Path) {
    let bytes: &[u8] = b"some game data";
    let line = format!("{}  fg-01.bin", md5_hex(bytes));
    write_repack(dir, &[("fg-01.bin", bytes)], Some(vec![line]));
}

impl Fixture {
    fn folder(&self) -> PathBuf {
        self.game_dir.path().to_path_buf()
    }

    async fn verify(&self) {
        self.handle.verify(self.game, self.folder()).await.unwrap();
    }

    async fn launch_setup(&self) {
        self.handle
            .launch_setup(self.game, self.folder(), NAME.to_owned())
            .await
            .unwrap();
    }

    async fn probe(&self) {
        self.handle
            .probe(self.game, self.folder(), NAME.to_owned())
            .await
            .unwrap();
    }

    /// Makes the game `Installed` with `game.exe` found, as the user would by picking a folder.
    async fn install_by_hand(&self) -> PathBuf {
        let folder: PathBuf = self.data.path().join("installed");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("game.exe"), b"MZ").unwrap();
        self.handle
            .set_install_folder(self.game, folder.clone(), NAME.to_owned())
            .await
            .unwrap();
        folder
    }

    async fn view(&self) -> LibraryView {
        self.handle
            .snapshot()
            .await
            .unwrap()
            .into_iter()
            .find(|view| view.game == self.game)
            .unwrap()
    }

    /// The next `Changed` view that satisfies `pred`.
    async fn view_where(&mut self, pred: impl Fn(&LibraryView) -> bool) -> LibraryView {
        view_where(&mut self.events, pred).await
    }
}

async fn view_where(
    events: &mut broadcast::Receiver<LibraryEvent>,
    pred: impl Fn(&LibraryView) -> bool,
) -> LibraryView {
    let wait = async {
        loop {
            match events.recv().await {
                Ok(LibraryEvent::Changed(view)) if pred(&view) => return view,
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => panic!("the event channel closed"),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(30), wait)
        .await
        .expect("timed out waiting for a view")
}

/// Every event that is already waiting.
fn drain(events: &mut broadcast::Receiver<LibraryEvent>) -> Vec<LibraryEvent> {
    let mut out: Vec<LibraryEvent> = Vec::new();
    while let Ok(event) = events.try_recv() {
        out.push(event);
    }
    out
}

// ----- verify -----

#[tokio::test]
async fn a_good_repack_verifies_to_ready_checked() {
    let mut fx = fixture().await;
    write_good_repack(fx.game_dir.path());
    fx.verify().await;
    let view = fx
        .view_where(|v| matches!(v.install, Install::Ready { .. }))
        .await;
    assert_eq!(view.install, Install::Ready { checked: true });
    let saved = load_library(fx.data.path()).unwrap();
    assert_eq!(saved[&fx.game].install, Install::Ready { checked: true });
}

#[tokio::test]
async fn a_changed_file_fails_the_check() {
    let mut fx = fixture().await;
    let line = format!("{}  fg-01.bin", md5_hex(b"what the list expects"));
    write_repack(
        fx.game_dir.path(),
        &[("fg-01.bin", b"what is on disk")],
        Some(vec![line]),
    );
    fx.verify().await;
    let view = fx
        .view_where(|v| matches!(v.install, Install::VerifyFailed { .. }))
        .await;
    match view.install {
        Install::VerifyFailed { bad, message } => {
            assert_eq!(bad, 1);
            assert!(message.contains("fg-01.bin differs"), "{message}");
        }
        other => panic!("unexpected state {other:?}"),
    }
}

#[tokio::test]
async fn a_list_line_that_leaves_the_repack_counts_as_bad() {
    let mut fx = fixture().await;
    let good: &[u8] = b"data";
    let lines = vec![
        format!("{}  fg-01.bin", md5_hex(good)),
        format!("{}  ..\\..\\..\\etc\\passwd", md5_hex(good)),
    ];
    write_repack(fx.game_dir.path(), &[("fg-01.bin", good)], Some(lines));
    fx.verify().await;
    let view = fx
        .view_where(|v| matches!(v.install, Install::VerifyFailed { .. }))
        .await;
    match view.install {
        Install::VerifyFailed { bad, message } => {
            assert_eq!(bad, 1);
            assert!(message.contains("passwd"), "{message}");
            assert!(!message.contains(".."), "{message}");
        }
        other => panic!("unexpected state {other:?}"),
    }
}

#[tokio::test]
async fn no_checksum_list_gives_ready_unchecked() {
    let mut fx = fixture().await;
    write_repack(fx.game_dir.path(), &[], None);
    fx.verify().await;
    let view = fx
        .view_where(|v| matches!(v.install, Install::Ready { .. }))
        .await;
    assert_eq!(view.install, Install::Ready { checked: false });
}

#[tokio::test]
async fn progress_is_coalesced_and_ends_at_100() {
    let mut fx = fixture().await;
    write_good_repack(fx.game_dir.path());
    fx.verify().await;
    let mut percents: Vec<u8> = Vec::new();
    loop {
        match tokio::time::timeout(Duration::from_secs(30), fx.events.recv())
            .await
            .unwrap()
            .unwrap()
        {
            LibraryEvent::VerifyProgress { percent, .. } => percents.push(percent),
            LibraryEvent::Changed(v) if matches!(v.install, Install::Ready { .. }) => break,
            _ => {}
        }
    }
    assert_eq!(percents.last(), Some(&100));
    assert!(
        percents.windows(2).all(|pair| pair[0] < pair[1]),
        "{percents:?}"
    );
}

#[tokio::test]
async fn cancel_goes_back_to_not_checked_and_the_result_is_ignored() {
    let fx = fixture().await;
    write_good_repack(fx.game_dir.path());
    fx.verify().await;
    fx.handle.cancel_verify(fx.game).await.unwrap();
    // Give the hashing thread time to finish and report: its report must be dropped.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fx.view().await.install, Install::NotChecked);
}

#[tokio::test]
async fn check_cancel_check_does_not_get_stuck() {
    let mut fx = fixture().await;
    write_good_repack(fx.game_dir.path());
    fx.verify().await;
    fx.handle.cancel_verify(fx.game).await.unwrap();
    fx.verify().await;
    let view = fx
        .view_where(|v| matches!(v.install, Install::Ready { .. }))
        .await;
    assert_eq!(view.install, Install::Ready { checked: true });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fx.view().await.install, Install::Ready { checked: true });
}

#[tokio::test]
async fn a_second_verify_while_one_runs_is_ignored() {
    let mut fx = fixture().await;
    write_good_repack(fx.game_dir.path());
    fx.verify().await;
    fx.verify().await;
    let mut started: u32 = 0;
    loop {
        match fx.events.recv().await.unwrap() {
            LibraryEvent::Changed(v) if matches!(v.install, Install::Verifying { .. }) => {
                started += 1;
            }
            LibraryEvent::Changed(v) if matches!(v.install, Install::Ready { .. }) => break,
            _ => {}
        }
    }
    assert_eq!(started, 1);
}

#[tokio::test]
async fn install_anyway_turns_a_failed_check_into_ready() {
    let mut fx = fixture().await;
    let line = format!("{}  fg-01.bin", md5_hex(b"expected"));
    write_repack(
        fx.game_dir.path(),
        &[("fg-01.bin", b"other")],
        Some(vec![line]),
    );
    fx.verify().await;
    fx.view_where(|v| matches!(v.install, Install::VerifyFailed { .. }))
        .await;
    fx.handle.install_anyway(fx.game).await.unwrap();
    let view = fx
        .view_where(|v| matches!(v.install, Install::Ready { .. }))
        .await;
    assert_eq!(view.install, Install::Ready { checked: false });
}

#[tokio::test]
async fn forgetting_during_a_check_drops_the_entry_for_good() {
    let mut fx = fixture().await;
    write_good_repack(fx.game_dir.path());
    fx.verify().await;
    fx.handle.forget(fx.game).await.unwrap();
    loop {
        if let LibraryEvent::Removed(game) = fx.events.recv().await.unwrap() {
            assert_eq!(game, fx.game);
            break;
        }
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(fx.handle.snapshot().await.unwrap().is_empty());
    let later = drain(&mut fx.events);
    assert!(
        later.iter().all(|e| !matches!(e, LibraryEvent::Changed(_))),
        "{later:?}"
    );
}

// ----- probe -----

#[tokio::test]
async fn probe_finds_the_repack_and_a_cover_without_hashing() {
    let mut fx = fixture().await;
    write_good_repack(fx.game_dir.path());
    std::fs::write(fx.game_dir.path().join("Cover.PNG"), b"png").unwrap();
    fx.probe().await;
    let view = fx.view_where(|_| true).await;
    let repack = view.repack.unwrap();
    assert_eq!(repack.setup_name, "setup.exe");
    assert_eq!(repack.checksum_files, 1);
    assert!(view.has_cover);
    assert_eq!(view.install, Install::NotChecked);
}

// ----- setup -----

#[tokio::test]
async fn setup_success_finds_the_new_folder_and_the_executable() {
    let mut fx = fixture_with_data(
        |data| FakeRunner::exits_with(0).installing_into(install_dir(data)),
        true,
    )
    .await;

    write_good_repack(fx.game_dir.path());
    fx.launch_setup().await;
    let setting_up = fx
        .view_where(|v| matches!(v.install, Install::SettingUp { .. }))
        .await;
    assert_eq!(setting_up.install, Install::SettingUp { checked: false });
    let done = fx.view_where(|v| v.install == Install::Installed).await;

    let expected_folder: PathBuf = install_dir(fx.data.path());
    assert_eq!(
        done.install_folder.as_deref(),
        Some(expected_folder.as_path())
    );
    assert_eq!(
        done.executable.as_deref(),
        Some(expected_folder.join("game.exe").as_path())
    );
    assert!(!done.executable_chosen);

    let specs = fx.runner.specs();
    assert_eq!(specs.len(), 1);
    assert_eq!(specs[0].program, PathBuf::from("/fake/wine"));
    assert_eq!(
        specs[0].args,
        vec![fx.game_dir.path().join("setup.exe").into_os_string()]
    );
    let saved = load_library(fx.data.path()).unwrap();
    assert_eq!(saved[&fx.game].install, Install::Installed);
}

#[tokio::test]
async fn setup_remembers_that_the_files_were_checked() {
    let mut fx = fixture().await;
    write_good_repack(fx.game_dir.path());
    fx.verify().await;
    fx.view_where(|v| matches!(v.install, Install::Ready { .. }))
        .await;
    fx.launch_setup().await;
    let view = fx
        .view_where(|v| matches!(v.install, Install::SettingUp { .. }))
        .await;
    assert_eq!(view.install, Install::SettingUp { checked: true });
}

#[tokio::test]
async fn a_non_zero_setup_exit_is_a_failure() {
    let mut fx = fixture_with(FakeRunner::exits_with(3), true).await;
    write_good_repack(fx.game_dir.path());
    fx.launch_setup().await;
    let view = fx
        .view_where(|v| matches!(v.install, Install::SetupFailed { .. }))
        .await;
    assert_eq!(
        view.install,
        Install::SetupFailed {
            message: "Setup closed with code 3.".to_owned()
        }
    );
}

#[tokio::test]
async fn no_runner_is_a_setup_failure_with_the_plain_message() {
    let mut fx = fixture_with(FakeRunner::exits_with(0), false).await;
    write_good_repack(fx.game_dir.path());
    fx.launch_setup().await;
    let view = fx
        .view_where(|v| matches!(v.install, Install::SetupFailed { .. }))
        .await;
    assert_eq!(
        view.install,
        Install::SetupFailed {
            message: RunnerError::NoRunner.to_string()
        }
    );
    assert!(fx.runner.specs().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_second_launch_setup_while_one_runs_is_ignored() {
    let mut fx = fixture_with(
        FakeRunner::exits_with(3).after(Duration::from_secs(10)),
        true,
    )
    .await;
    write_good_repack(fx.game_dir.path());
    fx.launch_setup().await;
    fx.launch_setup().await;
    fx.view_where(|v| matches!(v.install, Install::SetupFailed { .. }))
        .await;
    assert_eq!(fx.runner.specs().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn i_finished_installing_wins_over_a_late_setup_report() {
    let mut fx = fixture_with(
        FakeRunner::exits_with(3).after(Duration::from_secs(60)),
        true,
    )
    .await;
    write_good_repack(fx.game_dir.path());
    fx.launch_setup().await;
    fx.view_where(|v| matches!(v.install, Install::SettingUp { .. }))
        .await;
    fx.handle.mark_installed(fx.game).await.unwrap();
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(fx.view().await.install, Install::Installed);
}

// ----- install folder and executable -----

#[tokio::test]
async fn set_install_folder_checks_the_folder() {
    let fx = fixture().await;
    let missing = fx
        .handle
        .set_install_folder(fx.game, fx.data.path().join("nope"), NAME.into());
    assert!(matches!(missing.await, Err(LibraryError::InvalidPath(_))));
    let file = fx.data.path().join("a-file");
    std::fs::write(&file, b"x").unwrap();
    let not_a_folder = fx.handle.set_install_folder(fx.game, file, NAME.into());
    assert!(matches!(
        not_a_folder.await,
        Err(LibraryError::InvalidPath(_))
    ));
    assert!(fx.handle.snapshot().await.unwrap().is_empty());
}

#[tokio::test]
async fn set_install_folder_installs_and_detects_the_executable() {
    let fx = fixture().await;
    let folder = fx.install_by_hand().await;
    let view = fx.view().await;
    assert_eq!(view.install, Install::Installed);
    assert_eq!(view.install_folder, Some(folder.clone()));
    assert_eq!(view.executable, Some(folder.join("game.exe")));
    assert!(!view.executable_chosen);
    assert_eq!(view.candidates, vec![folder.join("game.exe")]);
}

#[tokio::test]
async fn a_chosen_executable_survives_a_new_scan_until_cleared() {
    let fx = fixture().await;
    let folder = fx.install_by_hand().await;
    let other = folder.join("other.EXE");
    std::fs::write(&other, b"MZ").unwrap();

    fx.handle
        .set_executable(fx.game, other.clone())
        .await
        .unwrap();
    fx.probe().await;
    let view = fx.view().await;
    assert_eq!(view.executable, Some(other));
    assert!(view.executable_chosen);

    fx.handle
        .clear_executable(fx.game, NAME.into())
        .await
        .unwrap();
    let view = fx.view().await;
    assert!(!view.executable_chosen);
    assert!(view.executable.is_some());
}

#[tokio::test]
async fn set_executable_validates() {
    let fx = fixture().await;
    let unknown = fx
        .handle
        .set_executable(fx.game, PathBuf::from("/x/a.exe"))
        .await;
    assert_eq!(unknown, Err(LibraryError::UnknownGame));

    let folder = fx.install_by_hand().await;
    let text = folder.join("notes.txt");
    std::fs::write(&text, b"x").unwrap();
    let wrong_kind = fx.handle.set_executable(fx.game, text).await;
    assert!(matches!(wrong_kind, Err(LibraryError::InvalidPath(_))));
    let gone = fx
        .handle
        .set_executable(fx.game, folder.join("gone.exe"))
        .await;
    assert!(matches!(gone, Err(LibraryError::InvalidPath(_))));
}

// ----- play -----

#[tokio::test(start_paused = true)]
async fn play_counts_time_and_a_second_play_is_ignored() {
    let mut fx = fixture_with(
        FakeRunner::exits_with(0).after(Duration::from_secs(5)),
        true,
    )
    .await;
    let folder = fx.install_by_hand().await;
    fx.handle.play(fx.game).await.unwrap();
    fx.handle.play(fx.game).await.unwrap();
    let playing = fx.view_where(|v| v.playing).await;
    assert!(playing.last_error.is_none());
    let done = fx.view_where(|v| !v.playing).await;
    assert!(done.play_seconds >= 1, "{}", done.play_seconds);
    assert!(done.last_played.is_some());

    let specs = fx.runner.specs();
    assert_eq!(specs.len(), 1);
    assert_eq!(specs[0].args, vec![OsString::from(folder.join("game.exe"))]);
    let saved = load_library(fx.data.path()).unwrap();
    assert_eq!(saved[&fx.game].play_seconds, done.play_seconds);
}

#[tokio::test(start_paused = true)]
async fn shutdown_adds_the_time_of_a_running_game() {
    let mut fx = fixture_with(
        FakeRunner::exits_with(0).after(Duration::from_secs(3600)),
        true,
    )
    .await;
    fx.install_by_hand().await;
    fx.handle.play(fx.game).await.unwrap();
    fx.view_where(|v| v.playing).await;
    tokio::time::sleep(Duration::from_secs(90)).await;
    fx.handle.shutdown().await.unwrap();
    let saved = load_library(fx.data.path()).unwrap();
    assert!(
        saved[&fx.game].play_seconds >= 90,
        "{}",
        saved[&fx.game].play_seconds
    );
    assert!(saved[&fx.game].last_played.is_some());
    assert_eq!(fx.handle.snapshot().await, Err(LibraryError::Stopped));
}

#[tokio::test]
async fn play_without_a_runner_shows_the_plain_message_and_saves_nothing() {
    let mut fx = fixture_with(FakeRunner::exits_with(0), false).await;
    fx.install_by_hand().await;
    fx.handle.play(fx.game).await.unwrap();
    let view = fx.view_where(|v| v.last_error.is_some()).await;
    assert_eq!(view.last_error, Some(RunnerError::NoRunner.to_string()));
    assert!(!view.playing);
    assert_eq!(view.play_seconds, 0);
    let saved = std::fs::read_to_string(fx.data.path().join(LIBRARY_FILE)).unwrap();
    assert!(!saved.contains("last_error"));
}

#[tokio::test]
async fn play_needs_an_executable() {
    let mut fx = fixture().await;
    let empty = fx.data.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    fx.handle
        .set_install_folder(fx.game, empty, NAME.into())
        .await
        .unwrap();
    fx.handle.play(fx.game).await.unwrap();
    let view = fx.view_where(|v| v.last_error.is_some()).await;
    assert_eq!(
        view.last_error,
        Some(LibraryError::NoExecutable.to_string())
    );
    assert!(fx.runner.specs().is_empty());
}

// ----- launch settings -----

fn env_var(name: &str, value: &str) -> EnvVar {
    EnvVar {
        name: name.to_owned(),
        value: value.to_owned(),
    }
}

fn env_of(spec: &RunSpec, name: &str) -> Option<OsString> {
    spec.env
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.clone())
}

#[tokio::test]
async fn play_passes_the_games_arguments_and_environment() {
    let mut fx = fixture().await;
    let folder = fx.install_by_hand().await;
    let launch = LaunchSettings {
        args: "-windowed \"a b\"".to_owned(),
        env: vec![env_var("DXVK_HUD", "1")],
        ..LaunchSettings::default()
    };
    fx.handle.set_launch(fx.game, launch).await.unwrap();
    fx.handle.play(fx.game).await.unwrap();
    fx.view_where(|v| v.playing).await;
    let specs = fx.runner.specs();
    assert_eq!(specs.len(), 1);
    assert_eq!(
        specs[0].args,
        vec![
            OsString::from(folder.join("game.exe")),
            OsString::from("-windowed"),
            OsString::from("a b"),
        ]
    );
    assert_eq!(env_of(&specs[0], "DXVK_HUD"), Some(OsString::from("1")));
}

#[tokio::test]
async fn an_own_prefix_is_used_by_setup_and_play() {
    let mut fx = fixture().await;
    write_repack(fx.game_dir.path(), &[], None);
    fx.probe().await;
    let launch = LaunchSettings {
        own_prefix: true,
        ..LaunchSettings::default()
    };
    fx.handle.set_launch(fx.game, launch).await.unwrap();
    let expected: PathBuf = fx
        .data
        .path()
        .join("prefixes")
        .join(game_key(fx.game).unwrap());

    fx.launch_setup().await;
    fx.view_where(|v| matches!(v.install, Install::SettingUp { .. }))
        .await;
    fx.install_by_hand().await;
    fx.handle.play(fx.game).await.unwrap();
    fx.view_where(|v| v.playing).await;

    let specs = fx.runner.specs();
    assert_eq!(specs.len(), 2);
    for spec in &specs {
        assert_eq!(
            env_of(spec, "WINEPREFIX"),
            Some(expected.clone().into_os_string())
        );
        assert_eq!(spec.prepare, Some(expected.clone()));
    }
}

#[tokio::test]
async fn setup_ignores_the_games_arguments() {
    let mut fx = fixture().await;
    write_repack(fx.game_dir.path(), &[], None);
    fx.probe().await;
    let launch = LaunchSettings {
        args: "-windowed".to_owned(),
        env: vec![env_var("DXVK_HUD", "1")],
        ..LaunchSettings::default()
    };
    fx.handle.set_launch(fx.game, launch).await.unwrap();
    fx.launch_setup().await;
    fx.view_where(|v| matches!(v.install, Install::SettingUp { .. }))
        .await;
    let specs = fx.runner.specs();
    assert_eq!(specs.len(), 1);
    assert_eq!(specs[0].args.len(), 1);
    assert_eq!(env_of(&specs[0], "DXVK_HUD"), None);
}

#[tokio::test]
async fn a_wine_pick_overrides_a_configured_proton_folder() {
    let mut fx = fixture().await;
    let proton = fx.data.path().join("proton-dir");
    std::fs::create_dir_all(&proton).unwrap();
    std::fs::write(proton.join("proton"), b"").unwrap();
    fx.handle
        .set_options(LibraryOptions {
            proton_path: Some(proton),
            ..LibraryOptions::default()
        })
        .await
        .unwrap();
    fx.install_by_hand().await;
    let launch = LaunchSettings {
        runner: RunnerPick::Wine,
        ..LaunchSettings::default()
    };
    fx.handle.set_launch(fx.game, launch).await.unwrap();
    fx.handle.play(fx.game).await.unwrap();
    fx.view_where(|v| v.playing).await;
    let specs = fx.runner.specs();
    assert_eq!(specs[0].program, PathBuf::from("/fake/wine"));
}

#[tokio::test]
async fn a_proton_pick_without_a_proton_file_does_not_start() {
    let mut fx = fixture().await;
    fx.install_by_hand().await;
    // Saved by an older state of the disk: the folder had `proton` once.
    let proton = fx.data.path().join("proton-dir");
    std::fs::create_dir_all(&proton).unwrap();
    std::fs::write(proton.join("proton"), b"").unwrap();
    let launch = LaunchSettings {
        runner: RunnerPick::Proton {
            folder: proton.clone(),
        },
        ..LaunchSettings::default()
    };
    fx.handle.set_launch(fx.game, launch).await.unwrap();
    std::fs::remove_file(proton.join("proton")).unwrap();
    fx.handle.play(fx.game).await.unwrap();
    let view = fx.view_where(|v| v.last_error.is_some()).await;
    assert_eq!(
        view.last_error,
        Some(RunnerError::GameProtonMissing.to_string())
    );
    assert!(!view.playing);
    assert!(fx.runner.specs().is_empty());
}

#[tokio::test]
async fn an_invalid_launch_is_refused_and_changes_nothing() {
    let fx = fixture().await;
    fx.install_by_hand().await;
    let bad = LaunchSettings {
        args: "\"never closed".to_owned(),
        ..LaunchSettings::default()
    };
    let result = fx.handle.set_launch(fx.game, bad).await;
    assert!(matches!(result, Err(LibraryError::InvalidPath(_))));
    let saved = load_library(fx.data.path()).unwrap();
    assert!(saved[&fx.game].launch.is_default());
}

#[tokio::test]
async fn set_launch_on_an_unknown_game_is_refused() {
    let fx = fixture().await;
    let result = fx
        .handle
        .set_launch(fx.game, LaunchSettings::default())
        .await;
    assert_eq!(result, Err(LibraryError::UnknownGame));
}

#[tokio::test]
async fn a_saved_launch_survives_a_restart() {
    let fx = fixture().await;
    fx.install_by_hand().await;
    let launch = LaunchSettings {
        runner: RunnerPick::Wine,
        own_prefix: true,
        args: "-fullscreen".to_owned(),
        env: vec![env_var("A", "b")],
    };
    fx.handle.set_launch(fx.game, launch.clone()).await.unwrap();
    fx.handle.shutdown().await.unwrap();

    let again = spawn_in(fx.data.path(), fx.runner.clone(), true).await;
    let view = again
        .snapshot()
        .await
        .unwrap()
        .into_iter()
        .find(|view| view.game == fx.game)
        .unwrap();
    assert_eq!(view.launch, launch);
}

// ----- cover -----

#[tokio::test]
async fn a_cover_can_be_set_read_and_cleared() {
    let fx = fixture().await;
    fx.probe().await;
    let picture = fx.data.path().join("art.png");
    std::fs::write(&picture, b"not really a png").unwrap();

    fx.handle.set_cover(fx.game, picture).await.unwrap();
    assert!(fx.view().await.has_cover);
    let url = fx.handle.cover(fx.game).await.unwrap().unwrap();
    assert!(url.starts_with("data:image/png;base64,"), "{url}");
    let stored = fx.data.path().join("covers").read_dir().unwrap().count();
    assert_eq!(stored, 1);

    fx.handle.clear_cover(fx.game).await.unwrap();
    assert!(!fx.view().await.has_cover);
    assert_eq!(fx.handle.cover(fx.game).await.unwrap(), None);
    assert_eq!(fx.data.path().join("covers").read_dir().unwrap().count(), 0);
}

#[tokio::test]
async fn a_removed_cover_stays_removed_when_the_folder_is_scanned_again() {
    let fx = fixture().await;
    std::fs::write(fx.game_dir.path().join("Cover.PNG"), b"png").unwrap();
    fx.probe().await;
    assert!(fx.view().await.has_cover);
    let saved = std::fs::read_to_string(fx.data.path().join(LIBRARY_FILE)).unwrap();
    assert!(!saved.contains("cover_cleared"), "{saved}");

    fx.handle.clear_cover(fx.game).await.unwrap();
    fx.probe().await;
    assert!(!fx.view().await.has_cover);
    let saved = load_library(fx.data.path()).unwrap();
    assert!(saved[&fx.game].cover_cleared);

    // Picking a cover again lifts the block.
    let picture = fx.data.path().join("art.png");
    std::fs::write(&picture, b"not really a png").unwrap();
    fx.handle.set_cover(fx.game, picture).await.unwrap();
    let saved = load_library(fx.data.path()).unwrap();
    assert!(!saved[&fx.game].cover_cleared);
    assert!(saved[&fx.game].cover.is_some());
}

#[tokio::test]
async fn set_cover_refuses_other_files_and_unknown_games() {
    let fx = fixture().await;
    let text = fx.data.path().join("notes.txt");
    std::fs::write(&text, b"x").unwrap();
    let unknown = fx.handle.set_cover(fx.game, text.clone()).await;
    assert_eq!(unknown, Err(LibraryError::UnknownGame));
    fx.probe().await;
    let wrong = fx.handle.set_cover(fx.game, text).await;
    assert!(matches!(wrong, Err(LibraryError::InvalidPath(_))));
}

#[tokio::test]
async fn a_page_cover_is_taken_only_while_the_game_has_none() {
    let fx = fixture().await;
    fx.probe().await;
    assert!(fx.handle.cover_wanted(fx.game).await.unwrap());

    assert!(
        fx.handle
            .set_page_cover(fx.game, "png", b"page".to_vec())
            .await
            .unwrap()
    );
    assert!(fx.view().await.has_cover);
    assert!(!fx.handle.cover_wanted(fx.game).await.unwrap());
    let url = fx.handle.cover(fx.game).await.unwrap().unwrap();
    assert!(url.starts_with("data:image/png;base64,"), "{url}");

    // A cover that is there already is never replaced.
    assert!(
        !fx.handle
            .set_page_cover(fx.game, "jpg", b"late".to_vec())
            .await
            .unwrap()
    );
    let saved = load_library(fx.data.path()).unwrap();
    assert!(
        saved[&fx.game]
            .cover
            .as_deref()
            .is_some_and(|n| n.ends_with(".png"))
    );
}

#[tokio::test]
async fn a_downloading_game_gets_its_page_cover_and_a_removed_one_does_not() {
    let mut fx = fixture().await;
    // No probe: the game is still downloading and the library has no entry for it.
    assert!(fx.handle.cover_wanted(fx.game).await.unwrap());
    assert!(
        fx.handle
            .set_page_cover(fx.game, "png", b"page".to_vec())
            .await
            .unwrap()
    );
    let view = fx.view_where(|view| view.has_cover).await;
    assert_eq!(view.game, fx.game);

    // Removing the game drops the entry, and a late cover cannot bring it back.
    fx.handle.forget(fx.game).await.unwrap();
    assert!(!fx.handle.cover_wanted(fx.game).await.unwrap());
    assert_eq!(
        fx.handle
            .set_page_cover(fx.game, "png", b"late".to_vec())
            .await,
        Err(LibraryError::UnknownGame)
    );
    assert!(fx.handle.snapshot().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_cover_try_is_claimed_once_per_game() {
    let fx = fixture().await;
    let other = GameId::new();
    assert!(fx.handle.claim_cover_try(fx.game).await.unwrap());
    assert!(!fx.handle.claim_cover_try(fx.game).await.unwrap());
    assert!(fx.handle.claim_cover_try(other).await.unwrap());
}

#[tokio::test]
async fn a_removed_cover_is_not_replaced_by_a_page_cover() {
    let fx = fixture().await;
    fx.probe().await;
    fx.handle.clear_cover(fx.game).await.unwrap();
    assert!(!fx.handle.cover_wanted(fx.game).await.unwrap());
    assert!(
        !fx.handle
            .set_page_cover(fx.game, "png", b"page".to_vec())
            .await
            .unwrap()
    );
    assert!(!fx.view().await.has_cover);
    assert_eq!(
        fx.data
            .path()
            .join("covers")
            .read_dir()
            .map_or(0, |d| d.count()),
        0
    );
}

fn loopback_only(url: &url::Url) -> Result<(), crate::trust::Untrusted> {
    if url.scheme() == "http" && url.host_str() == Some("127.0.0.1") {
        Ok(())
    } else {
        Err(crate::trust::Untrusted {
            host: url.host_str().unwrap_or("(none)").to_owned(),
        })
    }
}

#[tokio::test]
async fn a_page_cover_is_fetched_stored_and_never_fetched_over_a_removed_one() {
    use super::super::page_cover::fetch_and_store;
    use crate::import::fetcher::PageFetcher;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    let png: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 7];
    Mock::given(method("GET"))
        .and(path("/game/"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(r#"<meta property="og:image" content="/box.png">"#),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/box.png"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(png.clone()))
        .mount(&server)
        .await;
    let pages = PageFetcher::with_checks(loopback_only, loopback_only).unwrap();
    let page = url::Url::parse(&format!("{}/game/", server.uri())).unwrap();

    let fx = fixture().await;
    fx.probe().await;
    assert!(fetch_and_store(&pages, &fx.handle, fx.game, &page).await);
    assert!(fx.view().await.has_cover);
    let saved = load_library(fx.data.path()).unwrap();
    let name = saved[&fx.game].cover.clone().unwrap();
    assert_eq!(
        std::fs::read(fx.data.path().join("covers").join(name)).unwrap(),
        png
    );

    // Removed by the user: nothing is fetched at all.
    fx.handle.clear_cover(fx.game).await.unwrap();
    let before = server.received_requests().await.unwrap().len();
    assert!(!fetch_and_store(&pages, &fx.handle, fx.game, &page).await);
    assert_eq!(server.received_requests().await.unwrap().len(), before);
}

#[tokio::test]
async fn forget_removes_the_entry_and_its_cover_file() {
    let mut fx = fixture().await;
    fx.probe().await;
    let picture = fx.data.path().join("art.jpg");
    std::fs::write(&picture, b"x").unwrap();
    fx.handle.set_cover(fx.game, picture).await.unwrap();
    fx.handle.forget(fx.game).await.unwrap();
    loop {
        if let LibraryEvent::Removed(_) = fx.events.recv().await.unwrap() {
            break;
        }
    }
    assert_eq!(fx.data.path().join("covers").read_dir().unwrap().count(), 0);
    assert!(load_library(fx.data.path()).unwrap().is_empty());
}

// ----- restart -----

#[tokio::test]
async fn running_states_come_back_as_their_stable_forms() {
    let data = TempDir::new().unwrap();
    let verifying = GameId::new();
    let setting_up = GameId::new();
    let mut games = serde_json::Map::new();
    games.insert(
        game_key(verifying).unwrap(),
        serde_json::json!({ "install": { "state": "verifying", "percent": 40 } }),
    );
    games.insert(
        game_key(setting_up).unwrap(),
        serde_json::json!({ "install": { "state": "setting_up", "checked": true } }),
    );
    let json = serde_json::json!({
        "schema_version": 1,
        "games": games,
    });
    std::fs::write(data.path().join(LIBRARY_FILE), json.to_string()).unwrap();
    let handle = spawn_in(data.path(), Arc::new(FakeRunner::exits_with(0)), true).await;
    let views = handle.snapshot().await.unwrap();
    let state_of = |game: GameId| {
        views
            .iter()
            .find(|v| v.game == game)
            .unwrap()
            .install
            .clone()
    };
    assert_eq!(state_of(verifying), Install::NotChecked);
    assert_eq!(state_of(setting_up), Install::Ready { checked: true });
}

// ----- guards: stale reports and the cancel flag (the actor's own methods, no loop) -----

/// A manager that is driven by calling its methods directly.
struct Bare {
    manager: Manager,
    /// Keeps the app data folder alive.
    data: TempDir,
}

fn bare_manager() -> Bare {
    let data = TempDir::new().unwrap();
    let (events, _receiver) = broadcast::channel(64);
    let (finished_sender, _finished) = mpsc::unbounded_channel();
    let manager = Manager {
        env: Env {
            data_dir: data.path().to_path_buf(),
            covers_dir: data.path().join("covers"),
            process: Arc::new(FakeRunner::exits_with(0)),
            options: LibraryOptions::default(),
            is_windows: false,
            lookup: Arc::new(|_| None),
            home: None,
            program_files: Vec::new(),
        },
        slots: HashMap::new(),
        cover_tried: std::collections::HashSet::new(),
        forgotten: std::collections::HashSet::new(),
        events,
        finished_sender,
        next_run: 0,
    };
    Bare { manager, data }
}

/// A running check as the slot holds it, and the cancel flag it was given.
fn running_verify(run: u64) -> (RunningVerify, Arc<AtomicBool>) {
    let cancel = Arc::new(AtomicBool::new(false));
    let running = RunningVerify {
        run,
        cancel: cancel.clone(),
        percent: Arc::new(AtomicU8::new(10)),
    };
    (running, cancel)
}

/// A result that would change the state if it were let through.
fn decoy_check() -> Result<CheckResult, LibraryError> {
    Ok(CheckResult::Done(VerifyOutcome {
        checked: 1,
        bad: vec![(PathBuf::from("decoy.bin"), CheckReason::Mismatch)],
        cancelled: false,
    }))
}

fn slot_of(bare: &Bare, game: GameId) -> &Slot {
    &bare.manager.slots[&game]
}

#[tokio::test]
async fn a_check_report_after_cancel_is_dropped() {
    let mut bare = bare_manager();
    let game = GameId::new();
    let (running, cancel) = running_verify(1);
    let slot = bare.manager.slots.entry(game).or_default();
    slot.verify = Some(running);
    slot.entry.install = Install::Verifying { percent: 10 };

    bare.manager.cancel_verify(game);
    assert!(cancel.load(Ordering::Relaxed));
    assert_eq!(slot_of(&bare, game).entry.install, Install::NotChecked);

    bare.manager.handle_finished(Finished::Verify {
        game,
        run: 1,
        result: decoy_check(),
    });
    assert_eq!(slot_of(&bare, game).entry.install, Install::NotChecked);
}

#[tokio::test]
async fn an_old_check_report_does_not_touch_a_newer_run() {
    let mut bare = bare_manager();
    let game = GameId::new();
    let (running, cancel) = running_verify(2);
    let slot = bare.manager.slots.entry(game).or_default();
    slot.verify = Some(running);
    slot.entry.install = Install::Verifying { percent: 10 };

    bare.manager.handle_finished(Finished::Verify {
        game,
        run: 1,
        result: decoy_check(),
    });
    let slot = slot_of(&bare, game);
    assert_eq!(slot.entry.install, Install::Verifying { percent: 10 });
    assert_eq!(slot.verify.as_ref().map(|v| v.run), Some(2));
    assert!(!cancel.load(Ordering::Relaxed));

    // The matching report is accepted.
    bare.manager.handle_finished(Finished::Verify {
        game,
        run: 2,
        result: decoy_check(),
    });
    assert!(matches!(
        slot_of(&bare, game).entry.install,
        Install::VerifyFailed { bad: 1, .. }
    ));
}

fn setup_report(game: GameId, run: u64, code: i32, folder: Option<PathBuf>) -> Finished {
    Finished::Setup {
        game,
        run,
        result: Ok(ExitInfo { code: Some(code) }),
        found: Detected {
            folder,
            candidates: Vec::new(),
        },
    }
}

#[tokio::test]
async fn an_old_setup_report_does_not_touch_a_newer_run() {
    let mut bare = bare_manager();
    let game = GameId::new();
    let slot = bare.manager.slots.entry(game).or_default();
    slot.setup = Some(2);
    slot.entry.install = Install::SettingUp { checked: false };

    let folder: PathBuf = bare.data.path().to_path_buf();
    bare.manager
        .handle_finished(setup_report(game, 1, 0, Some(folder)));
    let slot = slot_of(&bare, game);
    assert_eq!(slot.entry.install, Install::SettingUp { checked: false });
    assert_eq!(slot.entry.install_folder, None);
    assert_eq!(slot.setup, Some(2));
}

#[tokio::test]
async fn the_report_of_an_abandoned_setup_is_dropped_and_clears_the_orphan() {
    let mut bare = bare_manager();
    let game = GameId::new();
    let slot = bare.manager.slots.entry(game).or_default();
    slot.setup = Some(2);
    slot.entry.install = Install::SettingUp { checked: false };

    bare.manager.mark_installed(game);
    assert_eq!(slot_of(&bare, game).orphan_setup, Some(2));
    assert_eq!(slot_of(&bare, game).setup, None);

    bare.manager.handle_finished(setup_report(game, 2, 3, None));
    let slot = slot_of(&bare, game);
    assert_eq!(slot.entry.install, Install::Installed);
    assert_eq!(slot.orphan_setup, None);
}

#[tokio::test]
async fn an_abandoned_setup_that_succeeded_still_gives_the_install_folder() {
    let mut bare = bare_manager();
    let game = GameId::new();
    let slot = bare.manager.slots.entry(game).or_default();
    slot.setup = Some(2);
    slot.entry.install = Install::SettingUp { checked: false };
    bare.manager.mark_installed(game);

    let folder: PathBuf = bare.data.path().to_path_buf();
    bare.manager
        .handle_finished(setup_report(game, 2, 0, Some(folder.clone())));
    let slot = slot_of(&bare, game);
    assert_eq!(slot.entry.install, Install::Installed);
    assert_eq!(slot.entry.install_folder, Some(folder));
    assert_eq!(slot.orphan_setup, None);
}

#[tokio::test]
async fn a_chosen_executable_is_kept_while_its_folder_is_missing() {
    let data = TempDir::new().unwrap();
    let mut slot = Slot::default();
    slot.entry.executable_chosen = true;
    slot.entry.install_folder = Some(data.path().join("unmounted"));
    slot.entry.executable = Some(data.path().join("unmounted").join("game.exe"));
    apply_detection(&mut slot);
    assert!(slot.entry.executable_chosen);
    assert!(slot.entry.executable.is_some());

    // The folder is there but the executable is gone: the pick is dropped.
    slot.entry.install_folder = Some(data.path().to_path_buf());
    apply_detection(&mut slot);
    assert!(!slot.entry.executable_chosen);
    assert_eq!(slot.entry.executable, None);
}

#[tokio::test]
async fn an_old_play_report_does_not_end_a_newer_session() {
    let mut bare = bare_manager();
    let game = GameId::new();
    let slot = bare.manager.slots.entry(game).or_default();
    slot.entry.install = Install::Installed;
    slot.play = Some(Playing {
        run: 2,
        started: Instant::now(),
    });

    bare.manager.handle_finished(Finished::Play {
        game,
        run: 1,
        result: Ok(ExitInfo { code: Some(0) }),
    });
    let slot = slot_of(&bare, game);
    assert_eq!(slot.entry.play_seconds, 0);
    assert_eq!(slot.play.as_ref().map(|p| p.run), Some(2));
}

/// Every way a running check is given up sets the flag the hashing thread polls.
#[tokio::test]
async fn every_way_of_giving_up_a_check_sets_the_cancel_flag() {
    type Action = Box<dyn Fn(&mut Manager, GameId, &Path)>;
    let actions: Vec<(&str, Action)> = vec![
        ("cancel", Box::new(|m, g, _| m.cancel_verify(g))),
        ("forget", Box::new(|m, g, _| m.forget(g))),
        ("shutdown", Box::new(|m, _, _| m.shut_down())),
        ("mark installed", Box::new(|m, g, _| m.mark_installed(g))),
        (
            "install folder",
            Box::new(|m, g, dir| {
                m.set_install_folder(g, dir.to_path_buf(), NAME.into())
                    .unwrap();
            }),
        ),
    ];
    for (what, action) in actions {
        let mut bare = bare_manager();
        let game = GameId::new();
        let (running, cancel) = running_verify(1);
        bare.manager.slots.entry(game).or_default().verify = Some(running);
        let dir: PathBuf = bare.data.path().to_path_buf();
        action(&mut bare.manager, game, &dir);
        assert!(
            cancel.load(Ordering::Relaxed),
            "{what} did not set the flag"
        );
    }
}

// ----- the loop: runner failures, forget during a run, refused starts -----

/// A repack whose one file is big enough that hashing it takes a while.
/// (A sparse file: no disk space is used.)
fn write_big_repack(dir: &Path, mib: u64) {
    let line = format!("{}  big.bin", "0".repeat(32));
    write_repack(dir, &[], Some(vec![line]));
    let file = std::fs::File::create(dir.join("big.bin")).unwrap();
    file.set_len(mib << 20).unwrap();
}

#[tokio::test]
async fn a_cancel_that_arrives_mid_run_stops_the_check() {
    let mut fx = fixture().await;
    write_big_repack(fx.game_dir.path(), 512);
    fx.verify().await;
    // A progress event means the hashing thread is really reading.
    loop {
        match tokio::time::timeout(Duration::from_secs(30), fx.events.recv())
            .await
            .unwrap()
            .unwrap()
        {
            LibraryEvent::VerifyProgress { .. } => break,
            LibraryEvent::Changed(v) if matches!(v.install, Install::Ready { .. }) => {
                panic!("the check ended before it could be cancelled: make the file bigger")
            }
            _ => {}
        }
    }
    fx.handle.cancel_verify(fx.game).await.unwrap();
    let view = fx.view_where(|v| v.install == Install::NotChecked).await;
    assert_eq!(view.install, Install::NotChecked);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(fx.view().await.install, Install::NotChecked);
}

#[tokio::test]
async fn a_setup_program_that_cannot_start_is_a_failure() {
    let mut fx = fixture_with(FakeRunner::faulty(Fault::CannotStart), true).await;
    write_good_repack(fx.game_dir.path());
    fx.launch_setup().await;
    let view = fx
        .view_where(|v| matches!(v.install, Install::SetupFailed { .. }))
        .await;
    match view.install {
        Install::SetupFailed { message } => {
            assert!(
                message.starts_with("Setup could not be started"),
                "{message}"
            );
        }
        other => panic!("unexpected state {other:?}"),
    }
}

#[tokio::test]
async fn a_runner_that_panics_does_not_leave_setup_running() {
    let mut fx = fixture_with(FakeRunner::faulty(Fault::Panics), true).await;
    write_good_repack(fx.game_dir.path());
    fx.launch_setup().await;
    let view = fx
        .view_where(|v| matches!(v.install, Install::SetupFailed { .. }))
        .await;
    assert!(matches!(view.install, Install::SetupFailed { .. }));
}

#[tokio::test]
async fn a_game_that_cannot_start_shows_an_error_and_counts_no_time() {
    let mut fx = fixture_with(FakeRunner::faulty(Fault::CannotStart), true).await;
    fx.install_by_hand().await;
    fx.handle.play(fx.game).await.unwrap();
    let view = fx
        .view_where(|v| !v.playing && v.last_error.is_some())
        .await;
    let message = view.last_error.unwrap();
    assert!(
        message.starts_with("The game could not be started"),
        "{message}"
    );
    assert_eq!(view.play_seconds, 0);
}

#[tokio::test]
async fn a_runner_that_panics_does_not_leave_the_game_playing() {
    let mut fx = fixture_with(FakeRunner::faulty(Fault::Panics), true).await;
    fx.install_by_hand().await;
    fx.handle.play(fx.game).await.unwrap();
    let view = fx
        .view_where(|v| !v.playing && v.last_error.is_some())
        .await;
    assert_eq!(view.play_seconds, 0);
    // And it can be played again.
    fx.handle.play(fx.game).await.unwrap();
    fx.view_where(|v| v.last_error.is_none() && v.playing).await;
}

#[tokio::test(start_paused = true)]
async fn forgetting_during_play_drops_the_entry_and_the_late_report() {
    let mut fx = fixture_with(
        FakeRunner::exits_with(0).after(Duration::from_secs(10)),
        true,
    )
    .await;
    fx.install_by_hand().await;
    fx.handle.play(fx.game).await.unwrap();
    fx.view_where(|v| v.playing).await;
    fx.handle.forget(fx.game).await.unwrap();
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert!(fx.handle.snapshot().await.unwrap().is_empty());
    let later = drain(&mut fx.events);
    assert!(
        later.iter().any(|e| matches!(e, LibraryEvent::Removed(_))),
        "{later:?}"
    );
    assert!(load_library(fx.data.path()).unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn forgetting_during_setup_drops_the_entry_and_the_late_report() {
    let mut fx = fixture_with(
        FakeRunner::exits_with(3).after(Duration::from_secs(10)),
        true,
    )
    .await;
    write_good_repack(fx.game_dir.path());
    fx.launch_setup().await;
    fx.view_where(|v| matches!(v.install, Install::SettingUp { .. }))
        .await;
    fx.handle.forget(fx.game).await.unwrap();
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert!(fx.handle.snapshot().await.unwrap().is_empty());
    let later = drain(&mut fx.events);
    assert!(
        later.iter().all(|e| !matches!(
            e,
            LibraryEvent::Changed(v) if matches!(v.install, Install::SetupFailed { .. })
        )),
        "{later:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_new_setup_waits_for_the_abandoned_installer() {
    let mut fx = fixture_with(
        FakeRunner::exits_with(3).after(Duration::from_secs(10)),
        true,
    )
    .await;
    write_good_repack(fx.game_dir.path());
    fx.launch_setup().await;
    fx.view_where(|v| matches!(v.install, Install::SettingUp { .. }))
        .await;
    fx.handle.mark_installed(fx.game).await.unwrap();
    fx.launch_setup().await;
    assert_eq!(fx.view().await.install, Install::Installed);
    assert_eq!(fx.runner.specs().len(), 1);

    // Once the old installer has ended, a reinstall may start.
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!(fx.view().await.install, Install::Installed);
    fx.launch_setup().await;
    fx.view_where(|v| matches!(v.install, Install::SettingUp { .. }))
        .await;
    assert_eq!(fx.runner.specs().len(), 2);
}

#[tokio::test]
async fn mark_installed_during_a_check_wins() {
    let fx = fixture().await;
    write_big_repack(fx.game_dir.path(), 64);
    fx.verify().await;
    fx.handle.mark_installed(fx.game).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(fx.view().await.install, Install::Installed);
}

#[tokio::test]
async fn setting_the_install_folder_during_a_check_wins() {
    let fx = fixture().await;
    write_big_repack(fx.game_dir.path(), 64);
    fx.verify().await;
    fx.install_by_hand().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(fx.view().await.install, Install::Installed);
}

#[tokio::test]
async fn play_while_a_check_runs_is_refused_with_a_message() {
    let mut fx = fixture().await;
    write_big_repack(fx.game_dir.path(), 64);
    fx.verify().await;
    fx.handle.play(fx.game).await.unwrap();
    let view = fx.view_where(|v| v.last_error.is_some()).await;
    assert_eq!(
        view.last_error,
        Some(LibraryError::NotInstalled.to_string())
    );
    assert!(!view.playing);
    assert!(fx.runner.specs().is_empty());
}

#[tokio::test]
async fn verify_is_refused_for_an_installed_game() {
    let mut fx = fixture().await;
    write_good_repack(fx.game_dir.path());
    fx.install_by_hand().await;
    fx.verify().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fx.view().await.install, Install::Installed);
    let seen = drain(&mut fx.events);
    assert!(
        seen.iter().all(|e| !matches!(
            e,
            LibraryEvent::Changed(v) if matches!(v.install, Install::Verifying { .. })
        )),
        "{seen:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn verify_is_refused_while_the_game_runs() {
    let mut fx = fixture_with(
        FakeRunner::exits_with(0).after(Duration::from_secs(5)),
        true,
    )
    .await;
    write_good_repack(fx.game_dir.path());
    fx.install_by_hand().await;
    fx.handle.play(fx.game).await.unwrap();
    fx.view_where(|v| v.playing).await;
    fx.verify().await;
    let done = fx.view_where(|v| !v.playing).await;
    assert_eq!(done.install, Install::Installed);
}

#[tokio::test]
async fn runners_reports_wine_and_the_protons_of_the_home_folder() {
    let data = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let proton = home
        .path()
        .join(".local/share/Steam/compatibilitytools.d/GE-Proton9-20");
    std::fs::create_dir_all(&proton).unwrap();
    std::fs::write(proton.join("proton"), b"#!/usr/bin/env python3").unwrap();
    let lookup = |name: &str| (name == "wine").then(|| PathBuf::from("/fake/wine"));
    let handle = spawn_library(LibraryConfig {
        data_dir: data.path().to_path_buf(),
        runner: Arc::new(FakeRunner::exits_with(0)),
        options: LibraryOptions::default(),
        is_windows: false,
        lookup: Arc::new(lookup),
        home: Some(home.path().to_path_buf()),
        program_files: Vec::new(),
    })
    .await
    .unwrap();
    let report = handle.runners().await.unwrap();
    assert_eq!(report.wine, Some(PathBuf::from("/fake/wine")));
    // The machine-wide Proton folders may add more on a real host.
    assert!(report.protons.iter().any(|p| p.name == "GE-Proton9-20"));
}

// ----- adopting a game that is already installed -----

#[tokio::test]
async fn adopt_local_makes_a_playable_entry() {
    let mut fx = fixture().await;
    let folder: PathBuf = fx.data.path().join("Existing Game");
    std::fs::create_dir_all(folder.join("bin")).unwrap();
    let exe: PathBuf = folder.join("bin").join("existing.exe");
    std::fs::write(&exe, b"MZ").unwrap();
    std::fs::write(folder.join("other.exe"), b"MZ-bigger").unwrap();

    fx.handle
        .adopt_local(
            fx.game,
            "Existing Game".to_owned(),
            folder.clone(),
            exe.clone(),
        )
        .await
        .unwrap();

    let view = fx.view().await;
    assert_eq!(view.install, Install::Installed);
    assert_eq!(view.install_folder, Some(folder));
    assert_eq!(view.executable, Some(exe.clone()));
    assert!(view.executable_chosen);
    assert!(view.candidates.contains(&exe));

    fx.handle.play(fx.game).await.unwrap();
    fx.view_where(|v| v.playing).await;
    let specs = fx.runner.specs();
    assert_eq!(specs.len(), 1);
    assert_eq!(specs[0].args[0], OsString::from(&exe));
}

#[tokio::test]
async fn adopt_local_refuses_an_exe_outside_the_folder() {
    let fx = fixture().await;
    let folder: PathBuf = fx.data.path().join("Existing Game");
    std::fs::create_dir_all(&folder).unwrap();
    let outside: PathBuf = fx.data.path().join("elsewhere.exe");
    std::fs::write(&outside, b"MZ").unwrap();

    // A `..` escape.
    let escaping: PathBuf = folder.join("..").join("elsewhere.exe");
    let result = fx
        .handle
        .adopt_local(fx.game, "x".to_owned(), folder.clone(), escaping)
        .await;
    assert!(matches!(result, Err(LibraryError::InvalidPath(_))));

    // A symlink inside the folder that points outside it.
    #[cfg(unix)]
    {
        let link: PathBuf = folder.join("link.exe");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let result = fx
            .handle
            .adopt_local(fx.game, "x".to_owned(), folder.clone(), link)
            .await;
        assert!(matches!(result, Err(LibraryError::InvalidPath(_))));
    }

    // Nothing was adopted.
    let views = fx.handle.snapshot().await.unwrap();
    assert!(views.iter().all(|v| v.game != fx.game));
}

#[tokio::test]
async fn adopt_local_refuses_a_folder_that_is_not_a_directory() {
    let fx = fixture().await;
    let file: PathBuf = fx.data.path().join("a.exe");
    std::fs::write(&file, b"MZ").unwrap();
    let result = fx
        .handle
        .adopt_local(fx.game, "x".to_owned(), file.clone(), file)
        .await;
    assert!(matches!(result, Err(LibraryError::InvalidPath(_))));
}

// ----- moving the game's folder -----

#[tokio::test(start_paused = true)]
async fn set_moving_refused_while_playing() {
    let mut fx = fixture_with(
        FakeRunner::exits_with(0).after(Duration::from_secs(5)),
        true,
    )
    .await;
    fx.install_by_hand().await;
    fx.handle.play(fx.game).await.unwrap();
    fx.view_where(|v| v.playing).await;

    assert_eq!(
        fx.handle.set_moving(fx.game, true).await,
        Err(LibraryError::Busy)
    );

    // Once the game has ended the flag can be set, and cleared again.
    fx.view_where(|v| !v.playing).await;
    assert_eq!(fx.handle.set_moving(fx.game, true).await, Ok(()));
    assert_eq!(fx.handle.set_moving(fx.game, false).await, Ok(()));
}

#[tokio::test]
async fn set_moving_false_for_a_game_that_is_not_set_is_a_no_op() {
    let fx = fixture().await;
    assert_eq!(fx.handle.set_moving(fx.game, false).await, Ok(()));
    assert_eq!(fx.handle.set_moving(fx.game, false).await, Ok(()));
}

#[tokio::test]
async fn set_moving_refused_while_a_check_runs() {
    let fx = fixture().await;
    write_big_repack(fx.game_dir.path(), 64);
    fx.verify().await;
    assert_eq!(
        fx.handle.set_moving(fx.game, true).await,
        Err(LibraryError::Busy)
    );
}

#[tokio::test]
async fn play_refused_while_moving() {
    let mut fx = fixture().await;
    fx.install_by_hand().await;
    assert_eq!(fx.handle.set_moving(fx.game, true).await, Ok(()));

    fx.handle.play(fx.game).await.unwrap();
    let view = fx.view_where(|v| v.last_error.is_some()).await;
    assert_eq!(view.last_error, Some(LibraryError::Moving.to_string()));
    assert!(!view.playing);
    assert!(fx.runner.specs().is_empty());

    // After the move the game plays again.
    assert_eq!(fx.handle.set_moving(fx.game, false).await, Ok(()));
    fx.handle.play(fx.game).await.unwrap();
    fx.view_where(|v| v.last_played.is_some()).await;
    assert_eq!(fx.runner.specs().len(), 1);
}

#[tokio::test]
async fn verify_refused_while_moving() {
    // A game that is not installed, so only the moving flag can refuse the check.
    let mut fx = fixture().await;
    write_good_repack(fx.game_dir.path());
    fx.probe().await;
    assert_eq!(fx.handle.set_moving(fx.game, true).await, Ok(()));

    fx.verify().await;
    let view = fx.view_where(|v| v.last_error.is_some()).await;
    assert_eq!(view.last_error, Some(LibraryError::Moving.to_string()));
    assert_eq!(view.install, Install::NotChecked);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fx.view().await.install, Install::NotChecked);

    // Once the move is over the check starts.
    assert_eq!(fx.handle.set_moving(fx.game, false).await, Ok(()));
    fx.verify().await;
    fx.view_where(|v| matches!(v.install, Install::Ready { checked: true }))
        .await;
}

#[tokio::test]
async fn setup_refused_while_moving() {
    let mut fx = fixture().await;
    write_good_repack(fx.game_dir.path());
    fx.probe().await;
    assert_eq!(fx.handle.set_moving(fx.game, true).await, Ok(()));

    fx.launch_setup().await;
    let view = fx.view_where(|v| v.last_error.is_some()).await;
    assert_eq!(view.last_error, Some(LibraryError::Moving.to_string()));
    assert_eq!(view.install, Install::NotChecked);
    assert!(fx.runner.specs().is_empty());

    // Once the move is over setup starts.
    assert_eq!(fx.handle.set_moving(fx.game, false).await, Ok(()));
    fx.launch_setup().await;
    fx.view_where(|v| !matches!(v.install, Install::NotChecked | Install::SettingUp { .. }))
        .await;
    assert_eq!(fx.runner.specs().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn set_moving_refused_during_setup_and_during_an_orphan_setup() {
    let mut fx = fixture_with(
        FakeRunner::exits_with(3).after(Duration::from_secs(10)),
        true,
    )
    .await;
    write_good_repack(fx.game_dir.path());
    fx.launch_setup().await;
    fx.view_where(|v| matches!(v.install, Install::SettingUp { .. }))
        .await;
    assert_eq!(
        fx.handle.set_moving(fx.game, true).await,
        Err(LibraryError::Busy)
    );

    // "I installed it myself" abandons the run, but the installer may still be alive.
    fx.handle.mark_installed(fx.game).await.unwrap();
    assert_eq!(
        fx.handle.set_moving(fx.game, true).await,
        Err(LibraryError::Busy)
    );

    // Once the old installer has ended the game can be moved.
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!(fx.handle.set_moving(fx.game, true).await, Ok(()));
}

#[tokio::test]
async fn clearing_the_moving_flag_clears_the_moving_error_only() {
    let mut fx = fixture().await;
    fx.install_by_hand().await;
    assert_eq!(fx.handle.set_moving(fx.game, true).await, Ok(()));
    fx.handle.play(fx.game).await.unwrap();
    fx.view_where(|v| v.last_error.is_some()).await;

    assert_eq!(fx.handle.set_moving(fx.game, false).await, Ok(()));
    let view = fx.view_where(|v| v.last_error.is_none()).await;
    assert!(view.last_error.is_none());
    assert!(fx.view().await.last_error.is_none());

    // Another message is not the move's to clear.
    let empty = fx.data.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    fx.handle
        .set_install_folder(fx.game, empty, NAME.into())
        .await
        .unwrap();
    fx.handle.play(fx.game).await.unwrap();
    let shown = fx.view_where(|v| v.last_error.is_some()).await;
    assert_eq!(
        shown.last_error,
        Some(LibraryError::NoExecutable.to_string())
    );
    assert_eq!(fx.handle.set_moving(fx.game, false).await, Ok(()));
    assert_eq!(fx.view().await.last_error, shown.last_error);
}

#[tokio::test]
async fn rebase_paths_updates_entry_and_saves() {
    let mut fx = fixture().await;
    let folder: PathBuf = fx.install_by_hand().await;
    fx.handle
        .set_executable(fx.game, folder.join("game.exe"))
        .await
        .unwrap();
    // A Proton folder inside the game folder moves with it.
    let proton: PathBuf = folder.join("proton-ge");
    std::fs::create_dir_all(&proton).unwrap();
    std::fs::write(proton.join("proton"), b"#!/bin/sh").unwrap();
    let launch = LaunchSettings {
        runner: RunnerPick::Proton {
            folder: proton.clone(),
        },
        args: "-windowed".into(),
        ..LaunchSettings::default()
    };
    fx.handle.set_launch(fx.game, launch).await.unwrap();

    let target: PathBuf = fx.data.path().join("moved");
    fx.handle
        .rebase_paths(fx.game, folder.clone(), target.clone())
        .await
        .unwrap();

    let view = fx
        .view_where(|v| v.install_folder.as_deref() == Some(target.as_path()))
        .await;
    assert_eq!(view.executable, Some(target.join("game.exe")));
    assert_eq!(
        view.launch.runner,
        RunnerPick::Proton {
            folder: target.join("proton-ge")
        }
    );
    assert_eq!(view.launch.args, "-windowed");
    assert_eq!(view.install, Install::Installed);

    let saved = load_library(fx.data.path()).unwrap();
    let entry = &saved[&fx.game];
    assert_eq!(entry.install_folder, Some(target.clone()));
    assert_eq!(entry.executable, Some(target.join("game.exe")));
    assert_eq!(
        entry.launch.runner,
        RunnerPick::Proton {
            folder: target.join("proton-ge")
        }
    );
}

#[tokio::test]
async fn rebase_paths_keeps_outside_paths_and_ignores_unknown_games() {
    let fx = fixture().await;
    let folder: PathBuf = fx.install_by_hand().await;
    let before = load_library(fx.data.path()).unwrap();

    // The install folder is `<data>/installed`; `<data>/install` is not a parent of it.
    let other: PathBuf = fx.data.path().join("install");
    fx.handle
        .rebase_paths(fx.game, other, fx.data.path().join("elsewhere"))
        .await
        .unwrap();
    assert_eq!(load_library(fx.data.path()).unwrap(), before);

    // A game the library has no entry for has nothing to rebase.
    let stranger = GameId::new();
    fx.handle
        .rebase_paths(stranger, folder, fx.data.path().join("elsewhere"))
        .await
        .unwrap();
    let views = fx.handle.snapshot().await.unwrap();
    assert!(views.iter().all(|v| v.game != stranger));
}
