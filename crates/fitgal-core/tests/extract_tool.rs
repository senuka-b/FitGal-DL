//! Runs the real `ToolExtractor` against the system 7-Zip. Every test skips
//! when no `7z` is installed.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use fitgal_core::extract::{
    ExtractFailure, ExtractJob, Extractor, Password, ToolExtractor, ToolKind, ToolRef,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

fn which_7z() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join("7z"))
        .find(|p| p.is_file())
}

fn tool() -> ToolRef {
    ToolRef {
        kind: ToolKind::SevenZip,
        path: which_7z().expect("7z present"),
    }
}

/// Deterministic, poorly compressible bytes.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        out.extend_from_slice(&(state >> 16).to_le_bytes());
    }
    out.truncate(len);
    out
}

/// `<root>/src/dir/{a.bin 3 MiB, b.bin 2 MiB}`; returns `<root>/src`.
fn make_source(root: &Path) -> PathBuf {
    let src = root.join("src");
    std::fs::create_dir_all(src.join("dir")).unwrap();
    std::fs::write(src.join("dir/a.bin"), noise(3 << 20, 1)).unwrap();
    std::fs::write(src.join("dir/b.bin"), noise(2 << 20, 2)).unwrap();
    src
}

fn sevenzip(cwd: &Path, args: &[&str]) {
    let status = Command::new(which_7z().unwrap())
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "7z {args:?} failed");
}

fn job(first: PathBuf, out: PathBuf, password: Option<&str>) -> ExtractJob {
    ExtractJob {
        tool: tool(),
        first_volume: first,
        output_dir: out,
        password: password.map(|p| Password::new(p.to_string())),
    }
}

async fn run(job: ExtractJob) -> (Result<(), fitgal_core::extract::ExtractError>, Vec<u8>) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let result = ToolExtractor::new()
        .extract(job, tx, CancellationToken::new())
        .await;
    let mut seen = Vec::new();
    while let Some(p) = rx.recv().await {
        seen.push(p);
    }
    (result, seen)
}

fn assert_extracted(out: &Path) {
    assert_eq!(
        std::fs::read(out.join("dir/a.bin")).unwrap(),
        noise(3 << 20, 1)
    );
    assert_eq!(
        std::fs::read(out.join("dir/b.bin")).unwrap(),
        noise(2 << 20, 2)
    );
}

#[tokio::test]
async fn extracts_a_multi_volume_7z_and_reports_increasing_percent_ending_at_100() {
    if which_7z().is_none() {
        eprintln!("skipped: no 7z");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let src = make_source(tmp.path());
    let arch = tmp.path().join("arch");
    std::fs::create_dir(&arch).unwrap();
    sevenzip(
        &src,
        &[
            "a",
            "-v1m",
            "-mx=0",
            arch.join("game.7z").to_str().unwrap(),
            "dir",
        ],
    );
    assert!(arch.join("game.7z.002").exists());
    let out = tmp.path().join("out");
    let (result, seen) = run(job(arch.join("game.7z.001"), out.clone(), None)).await;
    result.unwrap();
    assert_extracted(&out);
    assert!(!seen.is_empty());
    assert!(
        seen.windows(2).all(|w| w[0] < w[1]),
        "not increasing: {seen:?}"
    );
    assert_eq!(seen.last(), Some(&100));
}

#[tokio::test]
async fn extracts_a_zip() {
    if which_7z().is_none() {
        eprintln!("skipped: no 7z");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let src = make_source(tmp.path());
    let zip = tmp.path().join("game.zip");
    sevenzip(&src, &["a", zip.to_str().unwrap(), "dir"]);
    let out = tmp.path().join("out");
    let (result, _) = run(job(zip, out.clone(), None)).await;
    result.unwrap();
    assert_extracted(&out);
}

fn encrypted(tmp: &Path) -> PathBuf {
    let src = make_source(tmp);
    let arch = tmp.join("enc.7z");
    sevenzip(&src, &["a", "-pSECRET", arch.to_str().unwrap(), "dir"]);
    arch
}

#[tokio::test]
async fn encrypted_archive_without_password_is_needs_password() {
    if which_7z().is_none() {
        eprintln!("skipped: no 7z");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let arch = encrypted(tmp.path());
    let started = Instant::now();
    let (result, _) = tokio::time::timeout(
        Duration::from_secs(10),
        run(job(arch, tmp.path().join("out"), None)),
    )
    .await
    .expect("must not hang on the password prompt");
    assert_eq!(result.unwrap_err().reason, ExtractFailure::NeedsPassword);
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[tokio::test]
async fn encrypted_archive_with_wrong_password_is_wrong_password() {
    if which_7z().is_none() {
        eprintln!("skipped: no 7z");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let arch = encrypted(tmp.path());
    let (result, _) = tokio::time::timeout(
        Duration::from_secs(10),
        run(job(arch, tmp.path().join("out"), Some("nope"))),
    )
    .await
    .expect("must not hang");
    assert_eq!(result.unwrap_err().reason, ExtractFailure::WrongPassword);
}

#[tokio::test]
async fn encrypted_archive_with_right_password_extracts() {
    if which_7z().is_none() {
        eprintln!("skipped: no 7z");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let arch = encrypted(tmp.path());
    let out = tmp.path().join("out");
    let (result, _) = run(job(arch, out.clone(), Some("SECRET"))).await;
    result.unwrap();
    assert_extracted(&out);
}

#[tokio::test]
async fn missing_volume_is_missing_parts() {
    if which_7z().is_none() {
        eprintln!("skipped: no 7z");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let src = make_source(tmp.path());
    let arch = tmp.path().join("arch");
    std::fs::create_dir(&arch).unwrap();
    sevenzip(
        &src,
        &[
            "a",
            "-v1m",
            "-mx=0",
            arch.join("game.7z").to_str().unwrap(),
            "dir",
        ],
    );
    std::fs::remove_file(arch.join("game.7z.003")).unwrap();
    let (result, _) = run(job(arch.join("game.7z.001"), tmp.path().join("out"), None)).await;
    assert_eq!(result.unwrap_err().reason, ExtractFailure::MissingParts);
}

#[tokio::test]
async fn unpacked_size_matches_the_files() {
    if which_7z().is_none() {
        eprintln!("skipped: no 7z");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let src = make_source(tmp.path());
    let arch = tmp.path().join("game.7z");
    sevenzip(&src, &["a", arch.to_str().unwrap(), "dir"]);
    let listing = ToolExtractor::new()
        .list_set(&tool(), &arch, None)
        .await
        .unwrap();
    assert_eq!(listing.unpacked_size, Some(5_242_880));
    assert_eq!(listing.top_level, Some(vec!["dir".to_string()]));
}

#[tokio::test]
async fn cancel_kills_the_child_and_returns_quickly() {
    if which_7z().is_none() {
        eprintln!("skipped: no 7z");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("big.bin"), noise(40 << 20, 7)).unwrap();
    let arch = tmp.path().join("big.7z");
    sevenzip(&src, &["a", "-mx=9", arch.to_str().unwrap(), "big.bin"]);
    let out = tmp.path().join("unique-out-dir-for-cancel-test");

    let (tx, mut rx) = mpsc::unbounded_channel();
    let cancel = CancellationToken::new();
    let extractor = ToolExtractor::new();
    let task = {
        let cancel = cancel.clone();
        let job = job(arch, out.clone(), None);
        tokio::spawn(async move { extractor.extract(job, tx, cancel).await })
    };
    tokio::time::timeout(Duration::from_secs(10), rx.recv())
        .await
        .expect("progress arrives")
        .expect("channel open");
    let started = Instant::now();
    cancel.cancel();
    let result = task.await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(result.unwrap_err().message, "cancelled");

    let found = Command::new("pgrep")
        .args(["-f", out.to_str().unwrap()])
        .output();
    if let Ok(found) = found {
        assert!(
            found.stdout.is_empty(),
            "child still running: {}",
            String::from_utf8_lossy(&found.stdout)
        );
    }
}

#[test]
fn free_space_of_a_temp_dir_is_positive() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(ToolExtractor::new().free_space(tmp.path()).unwrap() > 0);
}
