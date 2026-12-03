//! The real [`Extractor`]: runs 7-Zip or unrar as a child process.
//!
//! Safety rules for the child: it is started from an argument list (never a
//! shell), the password only travels over stdin, `kill_on_drop` is set, stdin
//! is always closed so a password prompt ends instead of hanging, and the
//! captured output is bounded.

use std::ffi::OsString;
use std::io;
use std::path::{MAIN_SEPARATOR_STR, Path};
use std::process::Stdio;

use futures::FutureExt;
use futures::future::BoxFuture;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use super::output::{
    classify, failure_message, last_lines, parse_percent, parse_top_level_names,
    parse_unpacked_size,
};
use super::{
    ExtractError, ExtractFailure, ExtractJob, Extractor, Password, SetListing, ToolKind, ToolRef,
    Tools, find_tools_on_system,
};
use crate::host_env::use_host_env;

/// How much of the end of an extraction's output is kept for `classify`.
const OUTPUT_TAIL: usize = 64 * 1024;
/// The most listing text read; a bigger listing means "size unknown".
const LISTING_LIMIT: usize = 32 * 1024 * 1024;
/// Size of one raw read from the child's pipes.
const READ_CHUNK: usize = 8 * 1024;
/// Lines of tool output appended to a failure message.
const MESSAGE_LINES: usize = 5;

/// Runs the system 7-Zip / unrar.
#[derive(Debug, Clone, Copy, Default)]
pub struct ToolExtractor;

impl ToolExtractor {
    /// A new extractor.
    pub fn new() -> ToolExtractor {
        ToolExtractor
    }
}

/// 7-Zip's extract arguments; `-o` and its path are one entry.
fn sevenzip_extract_args(job: &ExtractJob) -> Vec<OsString> {
    let mut out_arg = OsString::from("-o");
    out_arg.push(&job.output_dir);
    vec![
        "x".into(),
        "-bsp1".into(),
        "-bso1".into(),
        "-bse1".into(),
        "-y".into(),
        "-aoa".into(),
        out_arg,
        "--".into(),
        job.first_volume.clone().into_os_string(),
    ]
}

/// unrar's extract arguments. `-p-` makes it fail instead of asking; with a
/// password a bare `-p` makes it read the password from stdin.
fn unrar_extract_args(job: &ExtractJob) -> Vec<OsString> {
    let mut out_dir = job.output_dir.clone().into_os_string();
    if !out_dir.to_string_lossy().ends_with(['/', '\\']) {
        out_dir.push(MAIN_SEPARATOR_STR);
    }
    vec![
        "x".into(),
        "-y".into(),
        "-o+".into(),
        if job.password.is_some() { "-p" } else { "-p-" }.into(),
        job.first_volume.clone().into_os_string(),
        out_dir,
    ]
}

/// 7-Zip's technical listing arguments.
fn sevenzip_list_args(first_volume: &Path) -> Vec<OsString> {
    vec![
        "l".into(),
        "-slt".into(),
        "--".into(),
        first_volume.as_os_str().to_owned(),
    ]
}

/// Which end of the output to keep when it exceeds the limit.
enum Capture {
    /// Keep the last `n` bytes.
    Tail(usize),
    /// Keep the first `n` bytes and note that more came.
    Head(usize),
}

/// What a finished child left behind.
struct Finished {
    code: Option<i32>,
    output: Vec<u8>,
    overflowed: bool,
}

/// Pends forever when there is no token.
async fn cancelled(cancel: Option<&CancellationToken>) {
    match cancel {
        Some(token) => token.cancelled().await,
        None => std::future::pending().await,
    }
}

/// Reads `reader` to its end, sending each raw chunk.
fn spawn_reader<R>(tasks: &mut JoinSet<()>, mut reader: R, tx: mpsc::Sender<Vec<u8>>)
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tasks.spawn(async move {
        let mut buf = vec![0u8; READ_CHUNK];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
}

/// Runs `tool` with `args`, feeding the password (if any) to stdin and then
/// closing it. Every chunk of merged stdout/stderr goes to `on_chunk`. When
/// `cancel` fires the child is killed and awaited and the error says
/// `cancelled`.
async fn run_tool(
    tool: &ToolRef,
    args: Vec<OsString>,
    password: Option<&Password>,
    capture: Capture,
    cancel: Option<&CancellationToken>,
    mut on_chunk: impl FnMut(&[u8]),
) -> Result<Finished, ExtractError> {
    if cancel.is_some_and(CancellationToken::is_cancelled) {
        return Err(ExtractError::cancelled());
    }
    let mut command = Command::new(&tool.path);
    use_host_env(command.as_std_mut());
    command
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut child = command.spawn().map_err(|e| ExtractError {
        reason: ExtractFailure::NoExtractor,
        message: format!("Could not start {}: {e}", tool.path.display()),
    })?;

    let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let (Some(mut stdin), Some(stdout), Some(stderr)) = pipes else {
        let _ = child.kill().await;
        return Err(ExtractError {
            reason: ExtractFailure::Io,
            message: "Could not connect to the unpacking program.".to_string(),
        });
    };

    let mut tasks = JoinSet::new();
    match password {
        Some(password) => {
            let mut line = password.expose().as_bytes().to_vec();
            line.push(b'\n');
            tasks.spawn(async move {
                // The child may exit before reading; that is not an error here.
                let _ = stdin.write_all(&line).await;
                let _ = stdin.shutdown().await;
            });
        }
        None => drop(stdin),
    }
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(32);
    spawn_reader(&mut tasks, stdout, tx.clone());
    spawn_reader(&mut tasks, stderr, tx);

    let mut output: Vec<u8> = Vec::new();
    let mut overflowed = false;
    loop {
        tokio::select! {
            biased;
            () = cancelled(cancel) => return Err(kill_and_wait(&mut child).await),
            chunk = rx.recv() => {
                let Some(chunk) = chunk else { break };
                on_chunk(&chunk);
                match capture {
                    Capture::Tail(max) => {
                        output.extend_from_slice(&chunk);
                        if output.len() > max {
                            output.drain(..output.len() - max);
                        }
                    }
                    Capture::Head(max) => {
                        if overflowed || output.len() + chunk.len() > max {
                            overflowed = true;
                        } else {
                            output.extend_from_slice(&chunk);
                        }
                    }
                }
            }
        }
    }

    let status = tokio::select! {
        biased;
        () = cancelled(cancel) => return Err(kill_and_wait(&mut child).await),
        status = child.wait() => status.map_err(|e| ExtractError {
            reason: ExtractFailure::Io,
            message: format!("Waiting for the unpacking program failed: {e}"),
        })?,
    };
    Ok(Finished {
        code: status.code(),
        output,
        overflowed,
    })
}

/// Kills the child, reaps it and returns the `cancelled` error.
async fn kill_and_wait(child: &mut tokio::process::Child) -> ExtractError {
    let _ = child.kill().await;
    let _ = child.wait().await;
    ExtractError::cancelled()
}

async fn extract_set(
    job: ExtractJob,
    progress: mpsc::UnboundedSender<u8>,
    cancel: CancellationToken,
) -> Result<(), ExtractError> {
    let kind = job.tool.kind;
    let args = match kind {
        ToolKind::SevenZip => sevenzip_extract_args(&job),
        ToolKind::Unrar => unrar_extract_args(&job),
    };
    let mut last: Option<u8> = None;
    let finished = run_tool(
        &job.tool,
        args,
        job.password.as_ref(),
        Capture::Tail(OUTPUT_TAIL),
        Some(&cancel),
        |chunk| {
            if let Some(p) = parse_percent(&String::from_utf8_lossy(chunk))
                && last.is_none_or(|l| p > l)
            {
                last = Some(p);
                let _ = progress.send(p);
            }
        },
    )
    .await?;
    let text = String::from_utf8_lossy(&finished.output);
    match classify(kind, finished.code, &text, job.password.is_some()) {
        None => {
            if last != Some(100) {
                let _ = progress.send(100);
            }
            Ok(())
        }
        Some(reason) => Err(ExtractError {
            reason,
            message: failure_message(reason, &last_lines(&text, MESSAGE_LINES)),
        }),
    }
}

async fn list_set(
    tool: &ToolRef,
    first_volume: &Path,
    password: Option<&Password>,
) -> Result<SetListing, ExtractError> {
    if tool.kind != ToolKind::SevenZip {
        return Ok(SetListing::default());
    }
    let finished = run_tool(
        tool,
        sevenzip_list_args(first_volume),
        password,
        Capture::Head(LISTING_LIMIT),
        None,
        |_| {},
    )
    .await?;
    let text = String::from_utf8_lossy(&finished.output);
    if let Some(reason) = classify(tool.kind, finished.code, &text, password.is_some()) {
        return Err(ExtractError {
            reason,
            message: failure_message(reason, &last_lines(&text, MESSAGE_LINES)),
        });
    }
    if finished.overflowed {
        return Ok(SetListing::default());
    }
    Ok(SetListing {
        unpacked_size: parse_unpacked_size(&text),
        top_level: parse_top_level_names(&text),
    })
}

impl Extractor for ToolExtractor {
    fn tools(&self) -> Tools {
        find_tools_on_system()
    }

    fn list_set<'a>(
        &'a self,
        tool: &'a ToolRef,
        first_volume: &'a Path,
        password: Option<&'a Password>,
    ) -> BoxFuture<'a, Result<SetListing, ExtractError>> {
        list_set(tool, first_volume, password).boxed()
    }

    fn extract(
        &self,
        job: ExtractJob,
        progress: mpsc::UnboundedSender<u8>,
        cancel: CancellationToken,
    ) -> BoxFuture<'_, Result<(), ExtractError>> {
        extract_set(job, progress, cancel).boxed()
    }

    fn free_space(&self, path: &Path) -> io::Result<u64> {
        fs4::available_space(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::ToolKind;
    use std::path::PathBuf;

    fn job(kind: ToolKind, password: Option<&str>) -> ExtractJob {
        ExtractJob {
            tool: ToolRef {
                kind,
                path: PathBuf::from("/usr/bin/tool"),
            },
            first_volume: PathBuf::from("/games/My Game/a.7z.001"),
            output_dir: PathBuf::from("/games/My Game/extracted.partial"),
            password: password.map(|p| Password::new(p.to_string())),
        }
    }

    fn strs(args: &[OsString]) -> Vec<&str> {
        args.iter().map(|a| a.to_str().unwrap()).collect()
    }

    #[test]
    fn sevenzip_extract_args_are_one_entry_per_argument() {
        let args = sevenzip_extract_args(&job(ToolKind::SevenZip, None));
        assert_eq!(
            strs(&args),
            [
                "x",
                "-bsp1",
                "-bso1",
                "-bse1",
                "-y",
                "-aoa",
                "-o/games/My Game/extracted.partial",
                "--",
                "/games/My Game/a.7z.001"
            ]
        );
    }

    #[test]
    fn unrar_args_use_minus_p_minus_without_password() {
        let args = unrar_extract_args(&job(ToolKind::Unrar, None));
        assert_eq!(
            strs(&args),
            [
                "x",
                "-y",
                "-o+",
                "-p-",
                "/games/My Game/a.7z.001",
                "/games/My Game/extracted.partial/"
            ]
        );
        let with = unrar_extract_args(&job(ToolKind::Unrar, Some("pw")));
        assert!(strs(&with).contains(&"-p"));
        assert!(!strs(&with).contains(&"-p-"));
    }

    #[test]
    fn password_is_never_in_args() {
        for kind in [ToolKind::SevenZip, ToolKind::Unrar] {
            let j = job(kind, Some("SECRET"));
            let args = match kind {
                ToolKind::SevenZip => sevenzip_extract_args(&j),
                ToolKind::Unrar => unrar_extract_args(&j),
            };
            assert!(!args.is_empty());
            assert!(args.iter().all(|a| !a.to_str().unwrap().contains("SECRET")));
        }
    }
}
