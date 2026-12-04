//! Running Windows programs: directly on Windows, through Wine or Proton
//! elsewhere. Spec building is pure; only [`TokioRunner`] touches processes.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use futures::future::BoxFuture;

use super::{LaunchSettings, RunnerPick};
use crate::host_env::use_host_env;

/// The runner-related settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunnerOptions {
    /// Wine prefix; `None` uses the app-owned default.
    pub wine_prefix: Option<PathBuf>,
    /// A Proton folder (the one holding the `proton` script).
    pub proton_path: Option<PathBuf>,
}

/// How a Windows program is started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Runner {
    /// Run the program itself (Windows).
    Direct,
    /// Run through `wine`, with its prefix folder.
    Wine { wine: PathBuf, prefix: PathBuf },
    /// Run through a Proton folder's `proton` script, with its compat folder.
    Proton { proton: PathBuf, prefix: PathBuf },
}

/// Why no runner could be chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RunnerError {
    /// Neither Proton nor Wine is available.
    #[error("To run Windows programs on Linux, install Wine, or set a Proton folder in Settings.")]
    NoRunner,
    /// The Proton folder in Settings has no `proton` file.
    #[error(
        "The Proton folder in Settings has no \"proton\" file. Pick the folder that contains it."
    )]
    ProtonMissing,
    /// The Proton folder chosen in a game's Run settings has no `proton` file.
    #[error(
        "The Proton folder chosen in this game's Run settings has no \"proton\" file. Pick another runner there."
    )]
    GameProtonMissing,
    /// A game is set to Wine and Wine is not installed.
    #[error(
        "This game is set to run with Wine, but Wine was not found. Install Wine, or change the runner in this game's Run settings."
    )]
    NoWine,
}

/// The prefix folder for a game: its own under `<data>/prefixes/<key>`, else
/// the `wine_prefix` option, else `<data>/wine-prefix`.
pub fn prefix_for(
    options: &RunnerOptions,
    own_prefix: bool,
    data_dir: &Path,
    game_key: &str,
) -> PathBuf {
    if own_prefix {
        return data_dir.join("prefixes").join(game_key);
    }
    options
        .wine_prefix
        .clone()
        .unwrap_or_else(|| data_dir.join("wine-prefix"))
}

/// Pick how to run Windows programs. `lookup` finds a program on `PATH`;
/// `prefix` comes from [`prefix_for`]. `options.proton_path` is used by
/// [`RunnerPick::Auto`] only.
pub fn choose_runner(
    options: &RunnerOptions,
    pick: &RunnerPick,
    is_windows: bool,
    lookup: &dyn Fn(&str) -> Option<PathBuf>,
    prefix: &Path,
) -> Result<Runner, RunnerError> {
    if is_windows {
        return Ok(Runner::Direct);
    }
    let prefix = prefix.to_path_buf();
    let proton_folder = match pick {
        RunnerPick::Auto => options.proton_path.as_ref(),
        RunnerPick::Wine => None,
        RunnerPick::Proton { folder } => Some(folder),
    };
    let per_game = !matches!(pick, RunnerPick::Auto);
    if let Some(folder) = proton_folder {
        let proton = folder.join("proton");
        if !proton.is_file() {
            return Err(if per_game {
                RunnerError::GameProtonMissing
            } else {
                RunnerError::ProtonMissing
            });
        }
        return Ok(Runner::Proton { proton, prefix });
    }
    match lookup("wine64").or_else(|| lookup("wine")) {
        Some(wine) => Ok(Runner::Wine { wine, prefix }),
        None if per_game => Err(RunnerError::NoWine),
        None => Err(RunnerError::NoRunner),
    }
}

/// Why launch arguments could not be split.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ArgsError {
    /// A quote was opened and never closed.
    #[error("a quote in the arguments is never closed")]
    UnterminatedQuote,
}

/// Split typed arguments into a list, like a shell would for quotes only:
/// whitespace separates, `'…'` is literal, `"…"` allows `\"` and `\\`. A
/// backslash elsewhere is literal, so Windows paths survive.
pub fn split_args(text: &str) -> Result<Vec<String>, ArgsError> {
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        Outside,
        Single,
        Double,
    }
    let mut items = Vec::new();
    let mut current = String::new();
    let mut pending = false;
    let mut state = State::Outside;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match state {
            State::Outside => match c {
                '\'' => {
                    state = State::Single;
                    pending = true;
                }
                '"' => {
                    state = State::Double;
                    pending = true;
                }
                c if c.is_whitespace() => {
                    if pending {
                        items.push(std::mem::take(&mut current));
                        pending = false;
                    }
                }
                c => {
                    current.push(c);
                    pending = true;
                }
            },
            State::Single => match c {
                '\'' => state = State::Outside,
                c => current.push(c),
            },
            State::Double => match c {
                '"' => state = State::Outside,
                '\\' if matches!(chars.peek(), Some('"' | '\\')) => {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                }
                c => current.push(c),
            },
        }
    }
    if state != State::Outside {
        return Err(ArgsError::UnterminatedQuote);
    }
    if pending {
        items.push(current);
    }
    Ok(items)
}

/// The longest accepted argument text or environment value, in characters.
const MAX_TEXT: usize = 1024;
/// The most environment variables accepted per game.
const MAX_ENV: usize = 32;

/// Check a game's launch settings; the error is a plain-language sentence.
pub fn validate_launch(launch: &LaunchSettings) -> Result<(), String> {
    if launch.args.chars().count() > MAX_TEXT {
        return Err(format!(
            "The arguments are too long (at most {MAX_TEXT} characters)."
        ));
    }
    if split_args(&launch.args).is_err() {
        return Err("A quote in the arguments is never closed.".to_string());
    }
    if launch.env.len() > MAX_ENV {
        return Err(format!(
            "Too many environment variables (at most {MAX_ENV})."
        ));
    }
    for var in &launch.env {
        let mut chars = var.name.chars();
        let valid = chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid {
            return Err(format!(
                "\"{}\" is not a valid variable name. Use letters, digits and underscores, not starting with a digit.",
                var.name
            ));
        }
        if var.value.contains('\0') {
            return Err(format!(
                "The value of {} contains an invalid character.",
                var.name
            ));
        }
        if var.value.chars().count() > MAX_TEXT {
            return Err(format!(
                "The value of {} is too long (at most {MAX_TEXT} characters).",
                var.name
            ));
        }
    }
    if let RunnerPick::Proton { folder } = &launch.runner
        && !folder.join("proton").is_file()
    {
        return Err(
            "The Proton folder chosen here has no \"proton\" file. Pick another runner in this game's Run settings."
                .to_string(),
        );
    }
    Ok(())
}

/// Extra arguments and environment for one run, from [`LaunchSettings`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunArgs {
    /// Arguments after the program.
    pub args: Vec<OsString>,
    /// Extra environment variables; the runner's own come after and win.
    pub env: Vec<(String, OsString)>,
}

/// The run arguments for `launch`. Call only after [`validate_launch`]
/// passed; text that does not split yields no arguments.
pub fn run_args_of(launch: &LaunchSettings) -> RunArgs {
    RunArgs {
        args: split_args(&launch.args)
            .unwrap_or_default()
            .into_iter()
            .map(OsString::from)
            .collect(),
        env: launch
            .env
            .iter()
            .map(|v| (v.name.clone(), OsString::from(&v.value)))
            .collect(),
    }
}

/// Everything needed to start one process. Arguments are a list, never a shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSpec {
    /// The program to start.
    pub program: PathBuf,
    /// Arguments, one list entry each (never split by a shell).
    pub args: Vec<OsString>,
    /// Extra environment variables.
    pub env: Vec<(String, OsString)>,
    /// Working directory.
    pub cwd: PathBuf,
    /// A directory to create before starting (the Wine/Proton prefix).
    pub prepare: Option<PathBuf>,
}

impl RunSpec {
    /// The spec that runs `exe` under `runner`. `home` locates the Steam client
    /// for Proton; without it that variable is left out.
    pub fn for_program(
        runner: &Runner,
        exe: &Path,
        home: Option<&Path>,
        extra: &RunArgs,
    ) -> RunSpec {
        let cwd = exe
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        let debug = ("WINEDEBUG".to_string(), OsString::from("-all"));
        let mut spec = Self::base(runner, exe, home, cwd, debug);
        spec.args.extend(extra.args.iter().cloned());
        let mut env = extra.env.clone();
        env.append(&mut spec.env);
        spec.env = env;
        spec
    }

    fn base(
        runner: &Runner,
        exe: &Path,
        home: Option<&Path>,
        cwd: PathBuf,
        debug: (String, OsString),
    ) -> RunSpec {
        match runner {
            Runner::Direct => RunSpec {
                program: exe.to_path_buf(),
                args: Vec::new(),
                env: Vec::new(),
                cwd,
                prepare: None,
            },
            Runner::Wine { wine, prefix } => RunSpec {
                program: wine.clone(),
                args: vec![exe.as_os_str().to_owned()],
                env: vec![
                    ("WINEPREFIX".to_string(), prefix.as_os_str().to_owned()),
                    debug,
                ],
                cwd,
                prepare: Some(prefix.clone()),
            },
            Runner::Proton { proton, prefix } => {
                let mut env = vec![(
                    "STEAM_COMPAT_DATA_PATH".to_string(),
                    prefix.as_os_str().to_owned(),
                )];
                if let Some(home) = home {
                    let dot_steam = home.join(".steam").join("steam");
                    let client = if dot_steam.exists() {
                        dot_steam
                    } else {
                        home.join(".local").join("share").join("Steam")
                    };
                    env.push((
                        "STEAM_COMPAT_CLIENT_INSTALL_PATH".to_string(),
                        client.into_os_string(),
                    ));
                }
                env.push(debug);
                RunSpec {
                    program: proton.clone(),
                    args: vec![OsString::from("run"), exe.as_os_str().to_owned()],
                    env,
                    cwd,
                    prepare: Some(prefix.clone()),
                }
            }
        }
    }
}

/// Folders where an installer is likely to put a game. `program_files` are the
/// Windows `%ProgramFiles%` folders (used for [`Runner::Direct`] only).
pub fn install_roots(runner: &Runner, program_files: &[PathBuf]) -> Vec<PathBuf> {
    let under = |drive_c: PathBuf| {
        ["Program Files", "Program Files (x86)", "Games"]
            .iter()
            .map(|n| drive_c.join(n))
            .collect::<Vec<_>>()
    };
    match runner {
        Runner::Direct => {
            let mut roots = program_files.to_vec();
            roots.push(PathBuf::from("C:\\Games"));
            roots
        }
        Runner::Wine { prefix, .. } => under(prefix.join("drive_c")),
        Runner::Proton { prefix, .. } => under(prefix.join("pfx").join("drive_c")),
    }
}

/// How a process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitInfo {
    /// `None` when the process was ended by a signal.
    pub code: Option<i32>,
}

/// The seam the manager tests replace with a fake.
pub trait ProcessRunner: Send + Sync {
    /// Start the process and resolve with how it ended; an `Err` means it
    /// could not be started or waited on.
    fn run(&self, spec: RunSpec) -> BoxFuture<'static, io::Result<ExitInfo>>;
}

/// Starts real processes with `tokio::process`.
#[derive(Debug, Clone, Copy, Default)]
pub struct TokioRunner;

impl ProcessRunner for TokioRunner {
    fn run(&self, spec: RunSpec) -> BoxFuture<'static, io::Result<ExitInfo>> {
        Box::pin(async move {
            if let Some(dir) = &spec.prepare {
                tokio::fs::create_dir_all(dir).await?;
            }
            let mut command = tokio::process::Command::new(&spec.program);
            // The user's environment first, so the spec's own variables win.
            use_host_env(command.as_std_mut());
            // No kill_on_drop: a game or installer outlives the app's handle.
            let status = command
                .args(&spec.args)
                .envs(spec.env.iter().map(|(k, v)| (k, v)))
                .current_dir(&spec.cwd)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?
                .wait()
                .await?;
            Ok(ExitInfo {
                code: status.code(),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::EnvVar;

    fn none(_: &str) -> Option<PathBuf> {
        None
    }

    fn auto(
        o: &RunnerOptions,
        win: bool,
        lookup: &dyn Fn(&str) -> Option<PathBuf>,
    ) -> Result<Runner, RunnerError> {
        choose_runner(o, &RunnerPick::Auto, win, lookup, Path::new("/p"))
    }

    #[test]
    fn windows_is_direct() {
        assert_eq!(
            auto(&RunnerOptions::default(), true, &none),
            Ok(Runner::Direct)
        );
        let pick = RunnerPick::Proton {
            folder: "/nope".into(),
        };
        let r = choose_runner(
            &RunnerOptions::default(),
            &pick,
            true,
            &none,
            Path::new("/p"),
        );
        assert_eq!(r, Ok(Runner::Direct));
    }

    #[test]
    fn proton_set_uses_folder_and_prefix() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("proton"), "").unwrap();
        let o = RunnerOptions {
            wine_prefix: Some("/my/prefix".into()),
            proton_path: Some(d.path().to_path_buf()),
        };
        let r = choose_runner(&o, &RunnerPick::Auto, false, &none, Path::new("/my/prefix"));
        assert_eq!(
            r,
            Ok(Runner::Proton {
                proton: d.path().join("proton"),
                prefix: "/my/prefix".into()
            })
        );
    }

    #[test]
    fn proton_folder_without_proton_file_errors() {
        let d = tempfile::tempdir().unwrap();
        let o = RunnerOptions {
            wine_prefix: None,
            proton_path: Some(d.path().to_path_buf()),
        };
        let r = auto(&o, false, &|_| Some("/usr/bin/wine".into()));
        assert_eq!(r, Err(RunnerError::ProtonMissing));
    }

    #[test]
    fn wine64_comes_before_wine() {
        let both = |n: &str| Some(PathBuf::from(format!("/bin/{n}")));
        let r = auto(&RunnerOptions::default(), false, &both);
        assert_eq!(
            r,
            Ok(Runner::Wine {
                wine: "/bin/wine64".into(),
                prefix: "/p".into()
            })
        );
        let only_wine = |n: &str| (n == "wine").then(|| PathBuf::from("/bin/wine"));
        let r = auto(&RunnerOptions::default(), false, &only_wine);
        assert_eq!(
            r,
            Ok(Runner::Wine {
                wine: "/bin/wine".into(),
                prefix: "/p".into()
            })
        );
    }

    #[test]
    fn no_runner_message() {
        let r = auto(&RunnerOptions::default(), false, &none);
        assert_eq!(r, Err(RunnerError::NoRunner));
        assert_eq!(
            RunnerError::NoRunner.to_string(),
            "To run Windows programs on Linux, install Wine, or set a Proton folder in Settings."
        );
    }

    #[test]
    fn wine_pick_ignores_app_proton() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("proton"), "").unwrap();
        let o = RunnerOptions {
            wine_prefix: None,
            proton_path: Some(d.path().to_path_buf()),
        };
        let r = choose_runner(
            &o,
            &RunnerPick::Wine,
            false,
            &|_| Some("/bin/wine".into()),
            Path::new("/p"),
        );
        assert!(matches!(r, Ok(Runner::Wine { prefix, .. }) if prefix == Path::new("/p")));
        let r = choose_runner(&o, &RunnerPick::Wine, false, &none, Path::new("/p"));
        assert_eq!(r, Err(RunnerError::NoWine));
        assert!(
            RunnerError::NoWine
                .to_string()
                .contains("this game's Run settings")
        );
    }

    #[test]
    fn game_proton_missing_message_names_run_settings() {
        let text = RunnerError::GameProtonMissing.to_string();
        assert!(text.contains("\"proton\"") && text.contains("this game's Run settings"));
    }

    #[test]
    fn proton_pick_uses_its_folder_and_given_prefix() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("proton"), "").unwrap();
        let pick = RunnerPick::Proton {
            folder: d.path().to_path_buf(),
        };
        let r = choose_runner(
            &RunnerOptions::default(),
            &pick,
            false,
            &none,
            Path::new("/own"),
        );
        assert_eq!(
            r,
            Ok(Runner::Proton {
                proton: d.path().join("proton"),
                prefix: "/own".into()
            })
        );
        let empty = tempfile::tempdir().unwrap();
        let pick = RunnerPick::Proton {
            folder: empty.path().to_path_buf(),
        };
        let r = choose_runner(
            &RunnerOptions::default(),
            &pick,
            false,
            &none,
            Path::new("/own"),
        );
        assert_eq!(r, Err(RunnerError::GameProtonMissing));
    }

    #[test]
    fn prefix_choice() {
        let data = Path::new("/data");
        let none_set = RunnerOptions::default();
        assert_eq!(
            prefix_for(&none_set, false, data, "k"),
            Path::new("/data/wine-prefix")
        );
        let set = RunnerOptions {
            wine_prefix: Some("/mine".into()),
            proton_path: None,
        };
        assert_eq!(prefix_for(&set, false, data, "k"), Path::new("/mine"));
        assert_eq!(
            prefix_for(&set, true, data, "k"),
            Path::new("/data/prefixes/k")
        );
        assert_eq!(
            prefix_for(&none_set, true, data, "k"),
            Path::new("/data/prefixes/k")
        );
    }

    #[test]
    fn split_args_cases() {
        assert_eq!(
            split_args("-windowed -w 1920").unwrap(),
            ["-windowed", "-w", "1920"]
        );
        assert_eq!(
            split_args("--name 'a b' \"c d\"").unwrap(),
            ["--name", "a b", "c d"]
        );
        assert_eq!(split_args("\"say \\\"hi\\\"\"").unwrap(), ["say \"hi\""]);
        assert_eq!(split_args(r"C:\x").unwrap(), [r"C:\x"]);
        assert!(split_args("").unwrap().is_empty());
        assert!(split_args("   ").unwrap().is_empty());
        assert_eq!(split_args("a \"\" b").unwrap(), ["a", "", "b"]);
        assert_eq!(split_args("'open"), Err(ArgsError::UnterminatedQuote));
        assert_eq!(split_args("\"open"), Err(ArgsError::UnterminatedQuote));
    }

    #[test]
    fn validate_launch_rules() {
        assert!(validate_launch(&LaunchSettings::default()).is_ok());
        let bad_args = |args: String| LaunchSettings {
            args,
            ..Default::default()
        };
        assert!(validate_launch(&bad_args("a".repeat(1024))).is_ok());
        assert!(validate_launch(&bad_args("a".repeat(1025))).is_err());
        assert!(validate_launch(&bad_args("'open".into())).is_err());
        let with_env = |name: &str, value: &str| LaunchSettings {
            env: vec![EnvVar {
                name: name.into(),
                value: value.into(),
            }],
            ..Default::default()
        };
        assert!(validate_launch(&with_env("GOOD_1", "v")).is_ok());
        assert!(validate_launch(&with_env("1BAD", "v")).is_err());
        assert!(validate_launch(&with_env("A=B", "v")).is_err());
        assert!(validate_launch(&with_env("", "v")).is_err());
        assert!(validate_launch(&with_env("A", "x\0y")).is_err());
        assert!(validate_launch(&with_env("A", &"v".repeat(1024))).is_ok());
        assert!(validate_launch(&with_env("A", &"v".repeat(1025))).is_err());
        let many = |n: usize| LaunchSettings {
            env: (0..n)
                .map(|i| EnvVar {
                    name: format!("V{i}"),
                    value: String::new(),
                })
                .collect(),
            ..Default::default()
        };
        assert!(validate_launch(&many(32)).is_ok());
        assert!(validate_launch(&many(33)).is_err());
        let d = tempfile::tempdir().unwrap();
        let proton = LaunchSettings {
            runner: RunnerPick::Proton {
                folder: d.path().to_path_buf(),
            },
            ..Default::default()
        };
        let msg = validate_launch(&proton).unwrap_err();
        assert!(msg.contains("proton"), "{msg}");
    }

    #[test]
    fn run_args_of_splits_and_collects_env() {
        let l = LaunchSettings {
            args: "-a 'b c'".into(),
            env: vec![EnvVar {
                name: "X".into(),
                value: "1".into(),
            }],
            ..Default::default()
        };
        let r = run_args_of(&l);
        assert_eq!(r.args, vec![OsString::from("-a"), OsString::from("b c")]);
        assert_eq!(r.env, vec![("X".to_string(), OsString::from("1"))]);
        let bad = LaunchSettings {
            args: "'x".into(),
            ..Default::default()
        };
        assert!(run_args_of(&bad).args.is_empty());
    }

    fn extra() -> RunArgs {
        RunArgs {
            args: vec![OsString::from("-x")],
            env: vec![("WINEPREFIX".to_string(), OsString::from("/evil"))],
        }
    }

    #[test]
    fn extra_args_per_runner() {
        let exe = Path::new("/g/a.exe");
        let s = RunSpec::for_program(&Runner::Direct, exe, None, &extra());
        assert_eq!(s.args, vec![OsString::from("-x")]);
        let w = Runner::Wine {
            wine: "/w".into(),
            prefix: "/pre".into(),
        };
        let s = RunSpec::for_program(&w, exe, None, &extra());
        assert_eq!(
            s.args,
            vec![OsString::from("/g/a.exe"), OsString::from("-x")]
        );
        let p = Runner::Proton {
            proton: "/p/proton".into(),
            prefix: "/pre".into(),
        };
        let s = RunSpec::for_program(&p, exe, None, &extra());
        assert_eq!(
            s.args,
            vec![
                OsString::from("run"),
                OsString::from("/g/a.exe"),
                OsString::from("-x")
            ]
        );
    }

    #[test]
    fn user_env_comes_before_runner_env() {
        let w = Runner::Wine {
            wine: "/w".into(),
            prefix: "/pre".into(),
        };
        let s = RunSpec::for_program(&w, Path::new("/g/a.exe"), None, &extra());
        assert_eq!(
            s.env[0],
            ("WINEPREFIX".to_string(), OsString::from("/evil"))
        );
        let last = s.env.iter().rev().find(|(k, _)| k == "WINEPREFIX").unwrap();
        assert_eq!(last.1, OsString::from("/pre"));
    }

    #[test]
    fn direct_spec() {
        let s = RunSpec::for_program(
            &Runner::Direct,
            Path::new("/g/game.exe"),
            None,
            &RunArgs::default(),
        );
        assert_eq!(s.program, Path::new("/g/game.exe"));
        assert!(s.args.is_empty() && s.env.is_empty() && s.prepare.is_none());
        assert_eq!(s.cwd, Path::new("/g"));
    }

    #[test]
    fn wine_spec_keeps_spaces_in_one_argument() {
        let r = Runner::Wine {
            wine: "/usr/bin/wine64".into(),
            prefix: "/pre fix".into(),
        };
        let s = RunSpec::for_program(
            &r,
            Path::new("/My Games/a b/setup.exe"),
            None,
            &RunArgs::default(),
        );
        assert_eq!(s.program, Path::new("/usr/bin/wine64"));
        assert_eq!(s.args, vec![OsString::from("/My Games/a b/setup.exe")]);
        assert_eq!(
            s.env,
            vec![
                ("WINEPREFIX".to_string(), OsString::from("/pre fix")),
                ("WINEDEBUG".to_string(), OsString::from("-all")),
            ]
        );
        assert_eq!(s.cwd, Path::new("/My Games/a b"));
        assert_eq!(s.prepare, Some(PathBuf::from("/pre fix")));
    }

    #[test]
    fn wine_spec_with_non_ascii_exe_path() {
        let r = Runner::Wine {
            wine: "/usr/bin/wine".into(),
            prefix: "/pre fix".into(),
        };
        let exe = Path::new("/Spiele/Ünï cödé/spiel.exe");
        let s = RunSpec::for_program(&r, exe, None, &RunArgs::default());
        assert_eq!(s.args, vec![exe.as_os_str().to_owned()]);
        assert_eq!(s.cwd, Path::new("/Spiele/Ünï cödé"));
    }

    #[test]
    fn proton_spec_with_spaces_and_non_ascii_paths() {
        let r = Runner::Proton {
            proton: "/pr oton/proton".into(),
            prefix: "/my prefix/Ünï".into(),
        };
        let exe = Path::new("/My Games/Ünï cödé/x.exe");
        let s = RunSpec::for_program(&r, exe, None, &RunArgs::default());
        assert_eq!(
            s.args,
            vec![OsString::from("run"), exe.as_os_str().to_owned()]
        );
        assert_eq!(
            s.env[0],
            (
                "STEAM_COMPAT_DATA_PATH".to_string(),
                OsString::from("/my prefix/Ünï")
            )
        );
        assert_eq!(s.prepare, Some(PathBuf::from("/my prefix/Ünï")));
        assert_eq!(s.cwd, Path::new("/My Games/Ünï cödé"));
    }

    #[test]
    fn proton_spec_with_and_without_home() {
        let home = tempfile::tempdir().unwrap();
        let r = Runner::Proton {
            proton: "/pr/proton".into(),
            prefix: "/pfx".into(),
        };
        let exe = Path::new("/g/x.exe");

        let s = RunSpec::for_program(&r, exe, Some(home.path()), &RunArgs::default());
        assert_eq!(s.program, Path::new("/pr/proton"));
        assert_eq!(
            s.args,
            vec![OsString::from("run"), OsString::from("/g/x.exe")]
        );
        assert_eq!(
            s.env[0],
            ("STEAM_COMPAT_DATA_PATH".to_string(), "/pfx".into())
        );
        assert_eq!(
            s.env[1],
            (
                "STEAM_COMPAT_CLIENT_INSTALL_PATH".to_string(),
                home.path().join(".local/share/Steam").into_os_string()
            )
        );
        assert_eq!(s.env[2], ("WINEDEBUG".to_string(), "-all".into()));
        assert_eq!(s.prepare, Some(PathBuf::from("/pfx")));

        std::fs::create_dir_all(home.path().join(".steam/steam")).unwrap();
        let s = RunSpec::for_program(&r, exe, Some(home.path()), &RunArgs::default());
        assert_eq!(
            s.env[1].1,
            home.path().join(".steam/steam").into_os_string()
        );

        let s = RunSpec::for_program(&r, exe, None, &RunArgs::default());
        assert_eq!(s.env.len(), 2);
        assert!(
            s.env
                .iter()
                .all(|(k, _)| k != "STEAM_COMPAT_CLIENT_INSTALL_PATH")
        );
    }

    #[test]
    fn install_roots_per_runner() {
        let pf = vec![PathBuf::from("C:\\Program Files")];
        let direct = install_roots(&Runner::Direct, &pf);
        assert_eq!(
            direct,
            vec![
                PathBuf::from("C:\\Program Files"),
                PathBuf::from("C:\\Games")
            ]
        );
        let wine = install_roots(
            &Runner::Wine {
                wine: "w".into(),
                prefix: "/p".into(),
            },
            &pf,
        );
        assert_eq!(
            wine,
            vec![
                PathBuf::from("/p/drive_c/Program Files"),
                PathBuf::from("/p/drive_c/Program Files (x86)"),
                PathBuf::from("/p/drive_c/Games"),
            ]
        );
        let proton = install_roots(
            &Runner::Proton {
                proton: "x".into(),
                prefix: "/p".into(),
            },
            &pf,
        );
        assert_eq!(proton[0], Path::new("/p/pfx/drive_c/Program Files"));
        assert_eq!(proton[2], Path::new("/p/pfx/drive_c/Games"));
    }

    #[cfg(unix)]
    mod process {
        use super::*;

        /// Write a shell script; tests run it as `/bin/sh <script>` so the
        /// fresh file is never exec'd (avoids ETXTBSY under parallel forks).
        fn script(dir: &Path, body: &str) -> PathBuf {
            let p = dir.join("prog.sh");
            std::fs::write(&p, format!("{body}\n")).unwrap();
            p
        }

        #[tokio::test]
        async fn argument_with_space_and_non_ascii_is_one_argument() {
            let d = tempfile::tempdir().unwrap();
            let prog = script(
                d.path(),
                "printf '%s' \"$1\" > arg.txt\nprintf '%s' \"$#\" > count.txt",
            );
            let tricky = "/My Games/Ünï cödé/x.exe";
            let spec = RunSpec {
                program: "/bin/sh".into(),
                args: vec![prog.into_os_string(), OsString::from(tricky)],
                env: vec![],
                cwd: d.path().to_path_buf(),
                prepare: None,
            };
            // "$1" is the tricky path because the script is `$0`.
            let info = TokioRunner.run(spec).await.unwrap();
            assert_eq!(info.code, Some(0));
            assert_eq!(
                std::fs::read_to_string(d.path().join("arg.txt")).unwrap(),
                tricky
            );
            assert_eq!(
                std::fs::read_to_string(d.path().join("count.txt")).unwrap(),
                "1"
            );
        }

        #[tokio::test]
        async fn returns_exit_code_and_respects_cwd_env_and_prepare() {
            let d = tempfile::tempdir().unwrap();
            let work = d.path().join("work");
            std::fs::create_dir(&work).unwrap();
            let prog = script(
                d.path(),
                "pwd > out.txt\necho \"$FG_TEST\" >> out.txt\nexit 3",
            );
            let prepare = d.path().join("made/prefix");
            let spec = RunSpec {
                program: "/bin/sh".into(),
                args: vec![prog.into_os_string()],
                env: vec![("FG_TEST".into(), "hello".into())],
                cwd: work.clone(),
                prepare: Some(prepare.clone()),
            };
            let info = TokioRunner.run(spec).await.unwrap();
            assert_eq!(info.code, Some(3));
            assert!(prepare.is_dir());
            let out = std::fs::read_to_string(work.join("out.txt")).unwrap();
            let mut lines = out.lines();
            assert_eq!(
                std::fs::canonicalize(lines.next().unwrap()).unwrap(),
                std::fs::canonicalize(&work).unwrap()
            );
            assert_eq!(lines.next(), Some("hello"));
        }

        #[tokio::test]
        async fn spawn_failure_is_an_error() {
            let d = tempfile::tempdir().unwrap();
            let spec = RunSpec {
                program: d.path().join("missing"),
                args: vec![],
                env: vec![],
                cwd: d.path().to_path_buf(),
                prepare: None,
            };
            assert!(TokioRunner.run(spec).await.is_err());
        }
    }
}
