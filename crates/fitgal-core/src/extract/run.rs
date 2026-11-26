//! One extraction run over a game's files, in this order: pick a tool per
//! archive set, check the parts on disk, prepare the output (staging folder or
//! an in-place snapshot), check free space, unpack each set, publish, and only
//! then delete the archives. A failure or cancel removes what the run created
//! (staging, or the new top-level entries in place mode) and never an archive.

use std::io;
use std::path::PathBuf;

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::fs_ops::{self, Snapshot};
use super::output::failure_message;
use super::sets::{ArchiveSet, archive_sets};
use super::{
    ExtractError, ExtractFailure, ExtractJob, ExtractTarget, Extractor, Password, ToolRef,
};

/// Room kept free on top of the unpacked size.
const SPACE_MARGIN: u64 = 64 * 1024 * 1024;

/// One file the queue tracks for a game.
#[derive(Debug, Clone)]
pub struct TrackedFile {
    /// File name inside the game folder.
    pub name: String,
    /// Bytes the queue says the file has, when known.
    pub size: Option<u64>,
}

/// What to extract and how.
#[derive(Debug, Clone)]
pub struct RunRequest {
    /// The game folder (absolute).
    pub folder: PathBuf,
    /// Every file the queue tracks for the game.
    pub files: Vec<TrackedFile>,
    /// Where unpacked files go.
    pub target: ExtractTarget,
    /// Delete the archives once every set unpacked.
    pub delete_archives: bool,
    /// Password, if the user gave one.
    pub password: Option<Password>,
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunOutcome {
    /// Everything unpacked.
    Done {
        /// Whether the archives were deleted afterwards.
        archives_removed: bool,
    },
    /// Stopped by an error; nothing half-done is left behind.
    Failed {
        /// Machine-readable reason.
        reason: ExtractFailure,
        /// Plain-words text for the UI.
        message: String,
    },
    /// The user cancelled; nothing half-done is left behind.
    Cancelled,
}

/// Why a run stopped early.
enum Stop {
    Failed {
        reason: ExtractFailure,
        message: String,
    },
    Cancelled,
}

impl Stop {
    fn failed(reason: ExtractFailure, message: String) -> Stop {
        Stop::Failed { reason, message }
    }

    fn io(err: &io::Error) -> Stop {
        Stop::failed(
            ExtractFailure::Io,
            failure_message(ExtractFailure::Io, &err.to_string()),
        )
    }

    fn from_error(err: ExtractError, cancel: &CancellationToken) -> Stop {
        if cancel.is_cancelled() {
            Stop::Cancelled
        } else {
            Stop::failed(err.reason, err.message)
        }
    }
}

/// An archive set with the program that unpacks it.
struct Planned {
    set: ArchiveSet,
    tool: ToolRef,
}

/// Sends monotonic overall percentages.
struct Progress {
    tx: mpsc::UnboundedSender<u8>,
    last: u8,
}

impl Progress {
    /// Reports `percent` (0 to 100) of set `index` out of `count`.
    fn report(&mut self, index: usize, count: usize, percent: u8) {
        let overall = (index * 100 + usize::from(percent.min(100))) / count.max(1);
        let overall = u8::try_from(overall.min(100)).unwrap_or(100);
        if overall > self.last {
            self.last = overall;
            let _ = self.tx.send(overall);
        }
    }
}

/// Runs a file-system job off the async threads.
async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    match tokio::task::spawn_blocking(job).await {
        Ok(result) => result,
        Err(err) => Err(io::Error::other(err.to_string())),
    }
}

/// Bytes as MiB or GiB for a message.
fn human(bytes: u64) -> String {
    const GIB: u64 = 1024 * 1024 * 1024;
    if bytes >= GIB {
        format!("{:.1} GiB", bytes as f64 / GIB as f64)
    } else {
        format!("{} MiB", bytes.div_ceil(1024 * 1024))
    }
}

/// Runs one extraction. See the module docs for the order of steps.
pub async fn run_extraction(
    extractor: &dyn Extractor,
    request: RunRequest,
    progress: mpsc::UnboundedSender<u8>,
    cancel: CancellationToken,
) -> RunOutcome {
    let mut snapshot = None;
    let result = execute(extractor, &request, progress, &cancel, &mut snapshot).await;
    match result {
        Ok(archives_removed) => RunOutcome::Done { archives_removed },
        Err(stop) => {
            cleanup_after_stop(&request, snapshot).await;
            match stop {
                Stop::Failed { reason, message } => RunOutcome::Failed { reason, message },
                Stop::Cancelled => RunOutcome::Cancelled,
            }
        }
    }
}

/// Removes what a stopped run created. Best effort: the run's own outcome
/// matters more than a cleanup error, and nothing here touches an archive.
async fn cleanup_after_stop(request: &RunRequest, snapshot: Option<Snapshot>) {
    let folder = request.folder.clone();
    match request.target {
        ExtractTarget::Subfolder => {
            let _ = blocking(move || fs_ops::discard_staging(&folder)).await;
        }
        ExtractTarget::InPlace => {
            if let Some(before) = snapshot {
                let keep: Vec<String> = request.files.iter().map(|f| f.name.clone()).collect();
                let _ =
                    blocking(move || fs_ops::discard_new_entries(&folder, &before, &keep)).await;
            }
        }
    }
}

/// Steps 1 to 7; returns whether the archives were deleted.
async fn execute(
    extractor: &dyn Extractor,
    request: &RunRequest,
    progress: mpsc::UnboundedSender<u8>,
    cancel: &CancellationToken,
    snapshot: &mut Option<Snapshot>,
) -> Result<bool, Stop> {
    let plan = plan_sets(extractor, request)?;
    check_parts(request, &plan).await?;
    if cancel.is_cancelled() {
        return Err(Stop::Cancelled);
    }

    let folder = request.folder.clone();
    match request.target {
        ExtractTarget::Subfolder => {
            blocking(move || fs_ops::prepare_staging(&folder).map(drop))
                .await
                .map_err(|e| Stop::io(&e))?;
        }
        ExtractTarget::InPlace => {
            *snapshot = Some(
                blocking(move || fs_ops::snapshot(&folder))
                    .await
                    .map_err(|e| Stop::io(&e))?,
            );
        }
    }
    let output_dir = fs_ops::output_dir(&request.folder, request.target);

    check_space(extractor, request, &plan, cancel).await?;

    let count = plan.len();
    let mut reporter = Progress {
        tx: progress,
        last: 0,
    };
    for (index, planned) in plan.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(Stop::Cancelled);
        }
        let job = ExtractJob {
            tool: planned.tool.clone(),
            first_volume: request.folder.join(&planned.set.first),
            output_dir: output_dir.clone(),
            password: request.password.clone(),
        };
        let (ptx, mut prx) = mpsc::unbounded_channel();
        let fut = extractor.extract(job, ptx, cancel.clone());
        tokio::pin!(fut);
        let result = loop {
            tokio::select! {
                result = &mut fut => break result,
                Some(percent) = prx.recv() => reporter.report(index, count, percent),
            }
        };
        while let Ok(percent) = prx.try_recv() {
            reporter.report(index, count, percent);
        }
        result.map_err(|e| Stop::from_error(e, cancel))?;
        if cancel.is_cancelled() {
            return Err(Stop::Cancelled);
        }
        reporter.report(index, count, 100);
    }

    if request.target == ExtractTarget::Subfolder {
        let folder = request.folder.clone();
        blocking(move || fs_ops::publish_staging(&folder))
            .await
            .map_err(|e| Stop::io(&e))?;
    }
    reporter.report(count.saturating_sub(1), count, 100);

    // Only now, with every set unpacked and published, may archives go.
    let mut archives_removed = false;
    if request.delete_archives {
        let names: Vec<String> = plan
            .iter()
            .flat_map(|p| p.set.files.iter().cloned())
            .collect();
        let folder = request.folder.clone();
        archives_removed = blocking(move || fs_ops::delete_archives(&folder, &names))
            .await
            .is_ok();
    }
    Ok(archives_removed)
}

/// Steps 1 and 2 (names only): groups the files into sets and picks a tool
/// for each. A set missing a volume number fails before any tool runs.
fn plan_sets(extractor: &dyn Extractor, request: &RunRequest) -> Result<Vec<Planned>, Stop> {
    let names: Vec<String> = request.files.iter().map(|f| f.name.clone()).collect();
    let sets = archive_sets(&names);
    if sets.is_empty() {
        return Err(Stop::failed(
            ExtractFailure::Other,
            "No archives were found among the downloaded files.".to_string(),
        ));
    }
    let tools = extractor.tools();
    let mut plan = Vec::with_capacity(sets.len());
    for set in sets {
        let Some(tool) = tools.for_set(set.kind) else {
            return Err(Stop::failed(
                ExtractFailure::NoExtractor,
                failure_message(ExtractFailure::NoExtractor, ""),
            ));
        };
        plan.push(Planned { set, tool });
    }
    if plan.iter().any(|p| !p.set.missing.is_empty()) {
        return Err(Stop::failed(
            ExtractFailure::MissingParts,
            failure_message(ExtractFailure::MissingParts, ""),
        ));
    }
    Ok(plan)
}

/// Step 2 (disk): every volume exists and, when the queue knows its size, has
/// exactly that many bytes.
async fn check_parts(request: &RunRequest, plan: &[Planned]) -> Result<(), Stop> {
    let mut expected: Vec<(PathBuf, Option<u64>)> = Vec::new();
    for planned in plan {
        for name in &planned.set.files {
            let size = request
                .files
                .iter()
                .find(|f| &f.name == name)
                .and_then(|f| f.size);
            expected.push((request.folder.join(name), size));
        }
    }
    let complete = blocking(move || {
        Ok(expected.iter().all(|(path, size)| {
            std::fs::metadata(path)
                .map(|meta| size.is_none_or(|s| meta.len() == s))
                .unwrap_or(false)
        }))
    })
    .await
    .map_err(|e| Stop::io(&e))?;
    if complete {
        Ok(())
    } else {
        Err(Stop::failed(
            ExtractFailure::MissingParts,
            failure_message(ExtractFailure::MissingParts, ""),
        ))
    }
}

/// Step 4: the free space covers every set's unpacked size plus 5% and 64 MiB.
/// Skipped when any size is unknown; a listing that asks for a password stops
/// the run, any other listing error is left for the extract call to report.
async fn check_space(
    extractor: &dyn Extractor,
    request: &RunRequest,
    plan: &[Planned],
    cancel: &CancellationToken,
) -> Result<(), Stop> {
    let mut total: Option<u64> = Some(0);
    for planned in plan {
        let first = request.folder.join(&planned.set.first);
        let listing = extractor
            .unpacked_size(&planned.tool, &first, request.password.as_ref())
            .await;
        if cancel.is_cancelled() {
            return Err(Stop::Cancelled);
        }
        match listing {
            Ok(Some(size)) => total = total.map(|t| t.saturating_add(size)),
            Ok(None) => total = None,
            Err(err)
                if matches!(
                    err.reason,
                    ExtractFailure::NeedsPassword | ExtractFailure::WrongPassword
                ) =>
            {
                return Err(Stop::failed(err.reason, err.message));
            }
            Err(_) => total = None,
        }
    }
    let Some(total) = total else {
        return Ok(());
    };
    let needed = (total.saturating_mul(105) / 100).saturating_add(SPACE_MARGIN);
    match extractor.free_space(&request.folder) {
        Ok(free) if free < needed => Err(Stop::failed(
            ExtractFailure::NotEnoughSpace,
            format!(
                "{} {} is needed and {} is free.",
                failure_message(ExtractFailure::NotEnoughSpace, ""),
                human(needed),
                human(free)
            ),
        )),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::fake::FakeExtractor;
    use crate::extract::fs_ops::{OUTPUT_DIR, STAGING_DIR};
    use crate::extract::{ExtractFailure as F, Tools};
    use std::fs;
    use std::path::Path;
    use tempfile::TempDir;

    const MIB: u64 = 1024 * 1024;

    fn fake() -> FakeExtractor {
        FakeExtractor::with_tools(Tools {
            seven_zip: Some(PathBuf::from("7z")),
            unrar: None,
        })
    }

    /// Writes archive files of the given sizes and returns the request.
    fn setup(dir: &Path, files: &[(&str, usize)]) -> RunRequest {
        let mut tracked = Vec::new();
        for (name, len) in files {
            fs::write(dir.join(name), vec![0u8; *len]).unwrap();
            tracked.push(TrackedFile {
                name: (*name).to_string(),
                size: Some(*len as u64),
            });
        }
        RunRequest {
            folder: dir.to_path_buf(),
            files: tracked,
            target: ExtractTarget::Subfolder,
            delete_archives: false,
            password: None,
        }
    }

    async fn run(fake: &FakeExtractor, request: RunRequest) -> RunOutcome {
        let (tx, _rx) = mpsc::unbounded_channel();
        run_extraction(fake, request, tx, CancellationToken::new()).await
    }

    fn reason(outcome: &RunOutcome) -> F {
        match outcome {
            RunOutcome::Failed { reason, .. } => *reason,
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[tokio::test]
    async fn no_tool_found_is_no_extractor_and_creates_nothing() {
        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("a.7z", 4)]);
        let fake = FakeExtractor::new();
        let out = run(&fake, req).await;
        assert_eq!(reason(&out), F::NoExtractor);
        assert_eq!(entries(tmp.path()), vec!["a.7z"]);
        assert!(fake.calls().is_empty());
    }

    #[tokio::test]
    async fn no_archive_set_is_other_with_a_no_archives_message() {
        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("readme.txt", 4)]);
        let fake = fake();
        match run(&fake, req).await {
            RunOutcome::Failed { reason, message } => {
                assert_eq!(reason, F::Other);
                assert!(message.to_lowercase().contains("no archives"), "{message}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(entries(tmp.path()), vec!["readme.txt"]);
    }

    #[tokio::test]
    async fn missing_volume_number_is_missing_parts_before_any_tool_runs() {
        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("g.7z.001", 4), ("g.7z.003", 4)]);
        let fake = fake();
        let out = run(&fake, req).await;
        assert_eq!(reason(&out), F::MissingParts);
        assert!(fake.calls().is_empty());
        assert_eq!(entries(tmp.path()), vec!["g.7z.001", "g.7z.003"]);
    }

    #[tokio::test]
    async fn truncated_part_on_disk_is_missing_parts() {
        let tmp = TempDir::new().unwrap();
        let mut req = setup(tmp.path(), &[("a.7z", 4)]);
        req.files[0].size = Some(10);
        let fake = fake();
        assert_eq!(reason(&run(&fake, req).await), F::MissingParts);
        assert!(fake.calls().is_empty());

        let tmp = TempDir::new().unwrap();
        let mut req = setup(tmp.path(), &[("a.7z", 4)]);
        fs::remove_file(tmp.path().join("a.7z")).unwrap();
        req.files[0].size = None;
        assert_eq!(reason(&run(&fake, req).await), F::MissingParts);
    }

    #[tokio::test]
    async fn not_enough_space_is_checked_before_extracting() {
        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("a.7z", 4)]);
        let fake = fake();
        fake.set_free_space(10 * MIB);
        fake.set_unpacked_size(Some(1024 * MIB));
        let out = run(&fake, req).await;
        assert_eq!(reason(&out), F::NotEnoughSpace);
        assert!(fake.calls().is_empty());
        assert_eq!(entries(tmp.path()), vec!["a.7z"]);
    }

    #[tokio::test]
    async fn unknown_unpacked_size_skips_the_space_check() {
        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("a.7z", 4)]);
        let fake = fake();
        fake.set_free_space(0);
        fake.set_unpacked_size(None);
        assert_eq!(
            run(&fake, req).await,
            RunOutcome::Done {
                archives_removed: false
            }
        );
        assert_eq!(fake.calls().len(), 1);
    }

    #[tokio::test]
    async fn needs_password_from_listing_is_returned_without_extracting() {
        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("a.7z", 4)]);
        let fake = fake();
        fake.fail_listing(F::NeedsPassword);
        assert_eq!(reason(&run(&fake, req).await), F::NeedsPassword);
        assert!(fake.calls().is_empty());
        assert_eq!(entries(tmp.path()), vec!["a.7z"]);
    }

    #[tokio::test]
    async fn other_listing_error_skips_the_space_check() {
        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("a.7z", 4)]);
        let fake = fake();
        fake.fail_listing(F::Corrupt);
        fake.set_free_space(0);
        assert!(matches!(run(&fake, req).await, RunOutcome::Done { .. }));
    }

    #[tokio::test]
    async fn success_publishes_staging_as_extracted() {
        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("a.7z", 4)]);
        let fake = fake();
        fake.write_file_on_extract("game.bin");
        let out = run(&fake, req).await;
        assert_eq!(
            out,
            RunOutcome::Done {
                archives_removed: false
            }
        );
        assert!(tmp.path().join(OUTPUT_DIR).join("game.bin").exists());
        assert!(!tmp.path().join(STAGING_DIR).exists());
        assert!(tmp.path().join("a.7z").exists());
        assert_eq!(
            fake.calls()[0].output_dir,
            tmp.path().join(STAGING_DIR),
            "unpacks into staging"
        );
    }

    #[tokio::test]
    async fn failure_deletes_staging_and_keeps_an_old_extracted_folder() {
        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("a.7z", 4)]);
        let old = tmp.path().join(OUTPUT_DIR);
        fs::create_dir(&old).unwrap();
        fs::write(old.join("old.bin"), b"x").unwrap();
        let fake = fake();
        fake.write_file_on_extract("new.bin");
        fake.fail_with(F::Corrupt);
        assert_eq!(reason(&run(&fake, req).await), F::Corrupt);
        assert!(!tmp.path().join(STAGING_DIR).exists());
        assert!(old.join("old.bin").exists());
        assert!(!old.join("new.bin").exists());
    }

    #[tokio::test]
    async fn cancel_deletes_staging_and_returns_cancelled() {
        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("a.7z", 4)]);
        let fake = fake();
        fake.hold_until_cancelled();
        fake.write_file_on_extract("part.bin");
        let cancel = CancellationToken::new();
        let (tx, _rx) = mpsc::unbounded_channel();
        let c2 = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            c2.cancel();
        });
        let out = run_extraction(&fake, req, tx, cancel).await;
        assert_eq!(out, RunOutcome::Cancelled);
        assert_eq!(entries(tmp.path()), vec!["a.7z"]);
    }

    #[tokio::test]
    async fn in_place_failure_removes_only_new_entries_and_keeps_archives() {
        let tmp = TempDir::new().unwrap();
        let mut req = setup(tmp.path(), &[("a.7z", 4)]);
        req.target = ExtractTarget::InPlace;
        fs::write(tmp.path().join("before.txt"), b"x").unwrap();
        let fake = fake();
        fake.write_file_on_extract("new.bin");
        fake.fail_with(F::Corrupt);
        assert_eq!(reason(&run(&fake, req).await), F::Corrupt);
        assert_eq!(entries(tmp.path()), vec!["a.7z", "before.txt"]);
        assert_eq!(fake.calls()[0].output_dir, tmp.path());
    }

    #[tokio::test]
    async fn in_place_success_leaves_new_files_in_the_game_folder() {
        let tmp = TempDir::new().unwrap();
        let mut req = setup(tmp.path(), &[("a.7z", 4)]);
        req.target = ExtractTarget::InPlace;
        let fake = fake();
        fake.write_file_on_extract("new.bin");
        assert!(matches!(run(&fake, req).await, RunOutcome::Done { .. }));
        assert_eq!(entries(tmp.path()), vec!["a.7z", "new.bin"]);
    }

    #[tokio::test]
    async fn two_sets_run_in_order_and_percent_never_goes_down() {
        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("b.7z", 4), ("a.7z", 4)]);
        let fake = fake();
        fake.percents(vec![50, 100]);
        let (tx, mut rx) = mpsc::unbounded_channel();
        let out = run_extraction(&fake, req, tx, CancellationToken::new()).await;
        assert!(matches!(out, RunOutcome::Done { .. }));
        let calls = fake.calls();
        assert_eq!(calls[0].first_volume, tmp.path().join("a.7z"));
        assert_eq!(calls[1].first_volume, tmp.path().join("b.7z"));
        let mut got = Vec::new();
        while let Ok(p) = rx.try_recv() {
            got.push(p);
        }
        assert!(got.windows(2).all(|w| w[0] <= w[1]), "{got:?}");
        assert_eq!(*got.last().unwrap(), 100);
        assert!(got.contains(&25) && got.contains(&50) && got.contains(&75));
    }

    #[tokio::test]
    async fn cleanup_deletes_exactly_the_extracted_sets_files_when_enabled() {
        let tmp = TempDir::new().unwrap();
        let mut req = setup(
            tmp.path(),
            &[("g.7z.001", 4), ("g.7z.002", 4), ("notes.txt", 4)],
        );
        req.delete_archives = true;
        let fake = fake();
        let out = run(&fake, req).await;
        assert_eq!(
            out,
            RunOutcome::Done {
                archives_removed: true
            }
        );
        assert_eq!(entries(tmp.path()), vec!["extracted", "notes.txt"]);
    }

    #[tokio::test]
    async fn cleanup_is_skipped_when_a_later_set_fails() {
        let tmp = TempDir::new().unwrap();
        let mut req = setup(tmp.path(), &[("a.7z", 4), ("b.7z", 4)]);
        req.delete_archives = true;
        let fake = fake();
        fake.fail_with(F::Corrupt);
        fake.fail_from_call(1);
        assert_eq!(reason(&run(&fake, req).await), F::Corrupt);
        assert_eq!(fake.calls().len(), 2);
        assert_eq!(entries(tmp.path()), vec!["a.7z", "b.7z"]);
    }

    #[tokio::test]
    async fn no_cleanup_when_switch_off() {
        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("a.7z", 4)]);
        let fake = fake();
        assert_eq!(
            run(&fake, req).await,
            RunOutcome::Done {
                archives_removed: false
            }
        );
        assert!(tmp.path().join("a.7z").exists());
    }
}
