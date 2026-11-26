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

use super::super::store::LIBRARY_FILE;
use super::*;

// ----- fakes and fixtures -----

/// A process runner that records what it was asked to start.
struct FakeRunner {
    specs: Mutex<Vec<RunSpec>>,
    code: Option<i32>,
    delay: Duration,
    /// A folder (with `game.exe`) to create when the process runs, like an installer.
    install_into: Option<PathBuf>,
}

impl FakeRunner {
    fn exits_with(code: i32) -> FakeRunner {
        FakeRunner {
            specs: Mutex::new(Vec::new()),
            code: Some(code),
            delay: Duration::ZERO,
            install_into: None,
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
        let install_into: Option<PathBuf> = self.install_into.clone();
        Box::pin(async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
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
        game_key(verifying),
        serde_json::json!({ "install": { "state": "verifying", "percent": 40 } }),
    );
    games.insert(
        game_key(setting_up),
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
