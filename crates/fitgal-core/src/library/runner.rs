//! Running Windows programs: directly on Windows, through Wine or Proton
//! elsewhere. Spec building is pure; only [`TokioRunner`] touches processes.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use futures::future::BoxFuture;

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
}

/// Pick how to run Windows programs. `lookup` finds a program on `PATH`.
pub fn choose_runner(
    options: &RunnerOptions,
    is_windows: bool,
    lookup: &dyn Fn(&str) -> Option<PathBuf>,
    default_prefix: &Path,
) -> Result<Runner, RunnerError> {
    if is_windows {
        return Ok(Runner::Direct);
    }
    let prefix = options
        .wine_prefix
        .clone()
        .unwrap_or_else(|| default_prefix.to_path_buf());
    if let Some(folder) = &options.proton_path {
        let proton = folder.join("proton");
        if !proton.is_file() {
            return Err(RunnerError::ProtonMissing);
        }
        return Ok(Runner::Proton { proton, prefix });
    }
    match lookup("wine64").or_else(|| lookup("wine")) {
        Some(wine) => Ok(Runner::Wine { wine, prefix }),
        None => Err(RunnerError::NoRunner),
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
    pub fn for_program(runner: &Runner, exe: &Path, home: Option<&Path>) -> RunSpec {
        let cwd = exe
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        let debug = ("WINEDEBUG".to_string(), OsString::from("-all"));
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
            // No kill_on_drop: a game or installer outlives the app's handle.
            let status = tokio::process::Command::new(&spec.program)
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

    fn none(_: &str) -> Option<PathBuf> {
        None
    }

    #[test]
    fn windows_is_direct() {
        let r = choose_runner(&RunnerOptions::default(), true, &none, Path::new("/p"));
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
        let r = choose_runner(&o, false, &none, Path::new("/p"));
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
        let r = choose_runner(
            &o,
            false,
            &|_| Some("/usr/bin/wine".into()),
            Path::new("/p"),
        );
        assert_eq!(r, Err(RunnerError::ProtonMissing));
    }

    #[test]
    fn wine64_comes_before_wine() {
        let both = |n: &str| Some(PathBuf::from(format!("/bin/{n}")));
        let r = choose_runner(&RunnerOptions::default(), false, &both, Path::new("/p"));
        assert_eq!(
            r,
            Ok(Runner::Wine {
                wine: "/bin/wine64".into(),
                prefix: "/p".into()
            })
        );
        let only_wine = |n: &str| (n == "wine").then(|| PathBuf::from("/bin/wine"));
        let r = choose_runner(
            &RunnerOptions::default(),
            false,
            &only_wine,
            Path::new("/p"),
        );
        assert_eq!(
            r,
            Ok(Runner::Wine {
                wine: "/bin/wine".into(),
                prefix: "/p".into()
            })
        );
    }

    #[test]
    fn no_runner_and_default_prefix() {
        let r = choose_runner(&RunnerOptions::default(), false, &none, Path::new("/p"));
        assert_eq!(r, Err(RunnerError::NoRunner));
        assert_eq!(
            RunnerError::NoRunner.to_string(),
            "To run Windows programs on Linux, install Wine, or set a Proton folder in Settings."
        );
        let o = RunnerOptions {
            wine_prefix: Some("/mine".into()),
            proton_path: None,
        };
        let r = choose_runner(&o, false, &|_| Some("/bin/wine".into()), Path::new("/p"));
        assert!(matches!(r, Ok(Runner::Wine { prefix, .. }) if prefix == Path::new("/mine")));
    }

    #[test]
    fn direct_spec() {
        let s = RunSpec::for_program(&Runner::Direct, Path::new("/g/game.exe"), None);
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
        let s = RunSpec::for_program(&r, Path::new("/My Games/a b/setup.exe"), None);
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
        let s = RunSpec::for_program(&r, exe, None);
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
        let s = RunSpec::for_program(&r, exe, None);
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

        let s = RunSpec::for_program(&r, exe, Some(home.path()));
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
        let s = RunSpec::for_program(&r, exe, Some(home.path()));
        assert_eq!(
            s.env[1].1,
            home.path().join(".steam/steam").into_os_string()
        );

        let s = RunSpec::for_program(&r, exe, None);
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
