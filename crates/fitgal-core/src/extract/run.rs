//! One extraction run over a game's files, in this order: pick a tool per
//! archive set, check the parts on disk, prepare the output (staging folder or
//! an in-place snapshot), check free space, unpack each set, publish, and only
//! then delete the archives. A failure or cancel removes what the run created
//! (staging, or the new top-level entries in place mode) and never an archive.
//!
//! With the switch on and the mode `after_each_set` the run takes the path in
//! the `each_set` module instead: no staging, and each set's files are deleted
//! as soon as that set has unpacked.

mod each_set;

use std::io;
use std::path::{Component, Path, PathBuf};

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::fs_ops::{self, Scope, Snapshot};
use super::output::failure_message;
use super::sets::{ArchiveSet, archive_sets};
use super::{
    DeleteMode, ExtractError, ExtractFailure, ExtractJob, ExtractTarget, Extractor, Password,
    ToolRef,
};

/// Room kept free on top of the unpacked size.
const SPACE_MARGIN: u64 = 64 * 1024 * 1024;

/// Whether `name` is one plain path component: not empty, `.`, `..`, absolute
/// or holding `/`, `\` or NUL.
fn is_plain_name(name: &str) -> bool {
    if name.contains(['/', '\\', '\0']) {
        return false;
    }
    let mut parts = Path::new(name).components();
    matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    )
}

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
    /// Delete the archives once the run has unpacked them.
    pub delete_archives: bool,
    /// When the archives are deleted; only used with `delete_archives` on.
    pub delete_mode: DeleteMode,
    /// Password, if the user gave one.
    pub password: Option<Password>,
}

impl RunRequest {
    /// Whether this run deletes each set's files right after it unpacks: only
    /// when the switch is on and the mode asks for it.
    fn deletes_each_set(&self) -> bool {
        self.delete_archives && self.delete_mode == DeleteMode::AfterEachSet
    }
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunOutcome {
    /// Everything unpacked.
    Done {
        /// Whether the archives were deleted afterwards.
        archives_removed: bool,
    },
    /// Stopped by an error; cleanup was attempted (failures are logged).
    Failed {
        /// Machine-readable reason.
        reason: ExtractFailure,
        /// Plain-words text for the UI.
        message: String,
    },
    /// The user cancelled; cleanup was attempted (failures are logged).
    Cancelled,
}

/// Why a run stopped early.
enum Stop {
    /// An error, with the reason and text the UI shows.
    Failed {
        /// Machine-readable reason.
        reason: ExtractFailure,
        /// Plain-words text.
        message: String,
    },
    /// The token was cancelled.
    Cancelled,
}

impl Stop {
    fn failed(reason: ExtractFailure, message: String) -> Stop {
        Stop::Failed { reason, message }
    }

    /// A file-system error, or `Cancelled` when the token is cancelled.
    fn from_io(err: &io::Error, cancel: &CancellationToken) -> Stop {
        if cancel.is_cancelled() {
            return Stop::Cancelled;
        }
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
#[derive(Clone)]
struct Planned {
    /// The set of volumes.
    set: ArchiveSet,
    /// The program chosen for the set.
    tool: ToolRef,
    /// unrar, to try once when `tool` (a 7-Zip) cannot open a `.rar` set.
    fallback: Option<ToolRef>,
    /// What the set unpacks to, once its listing has said; used to clean up a
    /// stopped set in a folder shared with other programs.
    top_level: Option<Vec<String>>,
}

/// What an in-place run needs to undo itself: the folder before the run and
/// the top-level names the archives unpack to. The game folder may be shared
/// with other programs, so only those names may ever be removed.
struct InPlaceUndo {
    /// The top-level names present before the run.
    before: Snapshot,
    /// What every set unpacks to; `None` when a listing could not say.
    names: Option<Vec<String>>,
}

/// Sends monotonic overall percentages.
struct Progress {
    /// Where percentages go.
    tx: mpsc::UnboundedSender<u8>,
    /// The last percentage sent; only larger values are sent.
    last: u8,
    /// How many sets the run has, skipped ones included.
    count: usize,
}

impl Progress {
    /// Reports `percent` (0 to 100) of set `index`.
    fn report(&mut self, index: usize, percent: u8) {
        let overall = (index * 100 + usize::from(percent.min(100))) / self.count.max(1);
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
    let mut undo = None;
    let each_set = request.deletes_each_set();
    let result = if each_set {
        each_set::execute(extractor, &request, progress, &cancel).await
    } else {
        execute(extractor, &request, progress, &cancel, &mut undo).await
    };
    match result {
        Ok(archives_removed) => RunOutcome::Done { archives_removed },
        Err(stop) => {
            // The after-each-set path cleans up after the set that stopped.
            if !each_set {
                cleanup_after_stop(&request, undo).await;
            }
            match stop {
                Stop::Failed { reason, message } => RunOutcome::Failed { reason, message },
                Stop::Cancelled => RunOutcome::Cancelled,
            }
        }
    }
}

/// Removes what a stopped run created. Best effort: a cleanup error is logged
/// and never replaces the run's own outcome; nothing here touches an archive.
async fn cleanup_after_stop(request: &RunRequest, undo: Option<InPlaceUndo>) {
    let folder = request.folder.clone();
    let result = match request.target {
        ExtractTarget::Subfolder => blocking(move || fs_ops::discard_staging(&folder)).await,
        ExtractTarget::InPlace => match undo {
            Some(InPlaceUndo {
                before,
                names: Some(names),
            }) => {
                let keep = tracked_names(request);
                blocking(move || {
                    fs_ops::discard_new_entries(&folder, &before, &keep, Scope::Only(&names))
                })
                .await
            }
            Some(_) => {
                tracing::warn!(
                    "the archive listing did not name its files, so nothing was removed \
                     from the game folder after the stopped extraction"
                );
                Ok(())
            }
            None => Ok(()),
        },
    };
    if let Err(err) = result {
        tracing::warn!("cleanup after a stopped extraction failed: {err}");
    }
}

/// The names of every file the queue tracks, which no cleanup may remove.
fn tracked_names(request: &RunRequest) -> Vec<String> {
    request.files.iter().map(|f| f.name.clone()).collect()
}

/// Steps 1 to 7; returns whether the archives were deleted.
async fn execute(
    extractor: &dyn Extractor,
    request: &RunRequest,
    progress: mpsc::UnboundedSender<u8>,
    cancel: &CancellationToken,
    undo: &mut Option<InPlaceUndo>,
) -> Result<bool, Stop> {
    let plan = plan_sets(extractor, request)?;
    check_parts(request, &plan, cancel).await?;
    if cancel.is_cancelled() {
        return Err(Stop::Cancelled);
    }

    let folder = request.folder.clone();
    match request.target {
        ExtractTarget::Subfolder => {
            blocking(move || fs_ops::prepare_staging(&folder).map(drop))
                .await
                .map_err(|e| Stop::from_io(&e, cancel))?;
        }
        ExtractTarget::InPlace => {
            *undo = Some(InPlaceUndo {
                before: blocking(move || fs_ops::snapshot(&folder))
                    .await
                    .map_err(|e| Stop::from_io(&e, cancel))?,
                names: None,
            });
        }
    }
    let output_dir = fs_ops::output_dir(&request.folder, request.target);

    let listed = check_space(extractor, request, &plan, cancel).await?;
    if let Some(undo) = undo {
        undo.names = union_names(&listed);
    }

    let count = plan.len();
    let mut reporter = Progress {
        tx: progress,
        last: 0,
        count,
    };
    for (index, planned) in plan.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(Stop::Cancelled);
        }
        extract_set(
            extractor,
            request,
            planned,
            &output_dir,
            index,
            &mut reporter,
            cancel,
        )
        .await?;
    }

    if request.target == ExtractTarget::Subfolder {
        let folder = request.folder.clone();
        blocking(move || fs_ops::publish_staging(&folder))
            .await
            .map_err(|e| Stop::from_io(&e, cancel))?;
    }
    reporter.report(count.saturating_sub(1), 100);

    // Only now, with every set unpacked and published, may archives go.
    let mut archives_removed = false;
    if request.delete_archives {
        let names: Vec<String> = plan
            .iter()
            .flat_map(|p| p.set.files.iter().cloned())
            .collect();
        let folder = request.folder.clone();
        match blocking(move || fs_ops::delete_archives(&folder, &names)).await {
            Ok(_) => archives_removed = true,
            Err(err) => tracing::warn!("could not delete the unpacked archives: {err}"),
        }
    }
    Ok(archives_removed)
}

/// Whether a failed 7-Zip run means "this 7-Zip cannot read the archive type"
/// (a build without RAR support) rather than a real archive problem, so that
/// unrar is worth a try. Password and missing-part failures never qualify.
fn should_retry_with_unrar(reason: ExtractFailure, message: &str) -> bool {
    if !matches!(reason, ExtractFailure::Other | ExtractFailure::Corrupt) {
        return false;
    }
    let text = message.to_lowercase();
    ["open the file as", "as archive", "unsupported"]
        .iter()
        .any(|needle| text.contains(needle))
}

/// Unpacks one set into `output_dir`, relaying the tool's percentages as the
/// overall progress of set `index`. A cancel that arrives while the set was
/// unpacking wins over its result. A `.rar` set that 7-Zip cannot open is
/// tried once more with unrar, after removing what the first try left in an
/// output folder the app owns (in the game folder itself nothing is removed:
/// unrar overwrites).
async fn extract_set(
    extractor: &dyn Extractor,
    request: &RunRequest,
    planned: &Planned,
    output_dir: &Path,
    index: usize,
    reporter: &mut Progress,
    cancel: &CancellationToken,
) -> Result<(), Stop> {
    let job_for = |tool: &ToolRef| ExtractJob {
        tool: tool.clone(),
        first_volume: request.folder.join(&planned.set.first),
        output_dir: output_dir.to_path_buf(),
        password: request.password.clone(),
    };
    let owned_output = output_dir != request.folder;
    let before = match &planned.fallback {
        Some(_) if owned_output => {
            let dir = output_dir.to_path_buf();
            Some(
                blocking(move || fs_ops::snapshot(&dir))
                    .await
                    .map_err(|e| Stop::from_io(&e, cancel))?,
            )
        }
        _ => None,
    };
    let first = run_job(extractor, job_for(&planned.tool), index, reporter, cancel).await;
    let (Some(unrar), Err(Stop::Failed { reason, message })) = (&planned.fallback, &first) else {
        return first;
    };
    if !should_retry_with_unrar(*reason, message) {
        return first;
    }
    tracing::warn!("7-Zip could not open {}; trying unrar", planned.set.first);
    if let Some(before) = before {
        let dir = output_dir.to_path_buf();
        let cleaned =
            blocking(move || fs_ops::discard_new_entries(&dir, &before, &[], Scope::Everything))
                .await;
        if let Err(err) = cleaned {
            tracing::warn!("could not clear the output before trying unrar: {err}");
        }
    }
    run_job(extractor, job_for(unrar), index, reporter, cancel).await
}

/// Runs one extraction job, relaying its percentages as progress of set `index`.
async fn run_job(
    extractor: &dyn Extractor,
    job: ExtractJob,
    index: usize,
    reporter: &mut Progress,
    cancel: &CancellationToken,
) -> Result<(), Stop> {
    let (ptx, mut prx) = mpsc::unbounded_channel();
    let fut = extractor.extract(job, ptx, cancel.clone());
    tokio::pin!(fut);
    let result = loop {
        tokio::select! {
            result = &mut fut => break result,
            Some(percent) = prx.recv() => reporter.report(index, percent),
        }
    };
    while let Ok(percent) = prx.try_recv() {
        reporter.report(index, percent);
    }
    result.map_err(|e| Stop::from_error(e, cancel))?;
    if cancel.is_cancelled() {
        return Err(Stop::Cancelled);
    }
    reporter.report(index, 100);
    Ok(())
}

/// Steps 1 and 2 (names only): groups the files into sets and picks a tool
/// for each. A set missing a volume number fails before any tool runs.
fn plan_sets(extractor: &dyn Extractor, request: &RunRequest) -> Result<Vec<Planned>, Stop> {
    if request.files.iter().any(|f| !is_plain_name(&f.name)) {
        return Err(Stop::failed(
            ExtractFailure::Other,
            "A tracked file has an unsafe file name; nothing was unpacked.".to_string(),
        ));
    }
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
        let fallback = tools.unrar_fallback(set.kind, &tool);
        plan.push(Planned {
            set,
            tool,
            fallback,
            top_level: None,
        });
    }
    if plan.iter().any(|p| !p.set.missing.is_empty()) {
        return Err(Stop::failed(
            ExtractFailure::MissingParts,
            failure_message(ExtractFailure::MissingParts, ""),
        ));
    }
    Ok(plan)
}

/// The volumes of `planned` with the size the queue expects for each.
fn expected_parts(request: &RunRequest, planned: &Planned) -> Vec<(PathBuf, Option<u64>)> {
    planned
        .set
        .files
        .iter()
        .map(|name| {
            let size = request
                .files
                .iter()
                .find(|f| &f.name == name)
                .and_then(|f| f.size);
            (request.folder.join(name), size)
        })
        .collect()
}

/// Step 2 (disk): every volume exists and, when the queue knows its size, has
/// exactly that many bytes.
async fn check_parts(
    request: &RunRequest,
    plan: &[Planned],
    cancel: &CancellationToken,
) -> Result<(), Stop> {
    let expected: Vec<(PathBuf, Option<u64>)> = plan
        .iter()
        .flat_map(|planned| expected_parts(request, planned))
        .collect();
    let complete = blocking(move || {
        Ok(expected.iter().all(|(path, size)| {
            std::fs::metadata(path)
                .map(|meta| size.is_none_or(|s| meta.len() == s))
                .unwrap_or(false)
        }))
    })
    .await
    .map_err(|e| Stop::from_io(&e, cancel))?;
    if complete {
        Ok(())
    } else {
        Err(Stop::failed(
            ExtractFailure::MissingParts,
            failure_message(ExtractFailure::MissingParts, ""),
        ))
    }
}

/// Step 4: lists every set, then checks that the free space covers the
/// unpacked sizes plus 5% and 64 MiB. The check is skipped when any size is
/// unknown; a listing that asks for a password stops the run, any other
/// listing error is left for the extract call to report. The listing is raced
/// against `cancel` (dropping it kills the child). Returns, per set of `plan`,
/// the top-level names its listing gave (`None` when it gave none).
async fn check_space(
    extractor: &dyn Extractor,
    request: &RunRequest,
    plan: &[Planned],
    cancel: &CancellationToken,
) -> Result<Vec<Option<Vec<String>>>, Stop> {
    let mut total: Option<u64> = Some(0);
    let mut names = Vec::with_capacity(plan.len());
    for planned in plan {
        let first = request.folder.join(&planned.set.first);
        let listing = tokio::select! {
            listing = extractor.list_set(&planned.tool, &first, request.password.as_ref()) => listing,
            () = cancel.cancelled() => return Err(Stop::Cancelled),
        };
        if cancel.is_cancelled() {
            return Err(Stop::Cancelled);
        }
        match listing {
            Ok(listed) => {
                total = total
                    .zip(listed.unpacked_size)
                    .map(|(sum, size)| sum.saturating_add(size));
                names.push(listed.top_level);
            }
            Err(err)
                if matches!(
                    err.reason,
                    ExtractFailure::NeedsPassword | ExtractFailure::WrongPassword
                ) =>
            {
                return Err(Stop::failed(err.reason, err.message));
            }
            Err(_) => {
                total = None;
                names.push(None);
            }
        }
    }
    if let Some(total) = total {
        ensure_space(extractor, request, total)?;
    }
    Ok(names)
}

/// Every set's top-level names together, or `None` when any set's are unknown.
fn union_names(per_set: &[Option<Vec<String>>]) -> Option<Vec<String>> {
    let mut all: Vec<String> = Vec::new();
    for names in per_set {
        for name in names.as_ref()? {
            if !all.contains(name) {
                all.push(name.clone());
            }
        }
    }
    Some(all)
}

/// Fails with `NotEnoughSpace` when the disk holding the game folder cannot
/// take `total` bytes plus the margin. A failure to read the free space is
/// logged and skips the check, since the extract call then reports any real
/// disk problem.
fn ensure_space(extractor: &dyn Extractor, request: &RunRequest, total: u64) -> Result<(), Stop> {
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
        Ok(_) => Ok(()),
        Err(err) => {
            tracing::warn!("could not read the free disk space, skipping the check: {err}");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::fake::FakeExtractor;
    use crate::extract::fs_ops::{OUTPUT_DIR, STAGING_DIR};
    use crate::extract::{ExtractFailure as F, ToolKind, Tools};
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
            delete_mode: DeleteMode::default(),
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
        fake.set_top_level(&["new.bin"]);
        fake.fail_with(F::Corrupt);
        assert_eq!(reason(&run(&fake, req).await), F::Corrupt);
        assert_eq!(entries(tmp.path()), vec!["a.7z", "before.txt"]);
        assert_eq!(fake.calls()[0].output_dir, tmp.path());
    }

    #[tokio::test]
    async fn in_place_failure_leaves_a_foreign_new_file_alone() {
        let tmp = TempDir::new().unwrap();
        let mut req = setup(tmp.path(), &[("a.7z", 4)]);
        req.target = ExtractTarget::InPlace;
        let fake = fake();
        fake.write_file_on_extract("new.bin");
        fake.write_file_on_extract("download.crdownload");
        fake.set_top_level(&["new.bin"]);
        fake.fail_with(F::Corrupt);
        assert_eq!(reason(&run(&fake, req).await), F::Corrupt);
        assert_eq!(entries(tmp.path()), vec!["a.7z", "download.crdownload"]);
    }

    #[tokio::test]
    async fn in_place_failure_removes_nothing_when_the_listing_gave_no_names() {
        let tmp = TempDir::new().unwrap();
        let mut req = setup(tmp.path(), &[("a.7z", 4)]);
        req.target = ExtractTarget::InPlace;
        let fake = fake();
        fake.write_file_on_extract("new.bin");
        fake.fail_with(F::Corrupt);
        assert_eq!(reason(&run(&fake, req).await), F::Corrupt);
        assert_eq!(entries(tmp.path()), vec!["a.7z", "new.bin"]);
    }

    #[test]
    fn only_a_cannot_open_failure_of_7zip_is_retried_with_unrar() {
        let yes = [
            (
                F::Other,
                "Unpacking failed. ERROR: Can not open the file as archive",
            ),
            (
                F::Other,
                "Unpacking failed. Cannot open the file as [Rar] archive",
            ),
            (F::Corrupt, "The archive is damaged. Unsupported Method"),
        ];
        for (reason, message) in yes {
            assert!(should_retry_with_unrar(reason, message), "{message}");
        }
        let no = [
            (F::NeedsPassword, "Can not open the file as archive"),
            (F::MissingParts, "Unsupported"),
            (F::NotEnoughSpace, "as archive"),
            (F::Other, "Unpacking failed. Something odd"),
            (F::Corrupt, "The archive is damaged. CRC Failed : x"),
        ];
        for (reason, message) in no {
            assert!(!should_retry_with_unrar(reason, message), "{message}");
        }
    }

    fn rar_fake() -> FakeExtractor {
        FakeExtractor::with_tools(Tools {
            seven_zip: Some(PathBuf::from("7z")),
            unrar: Some(PathBuf::from("unrar")),
        })
    }

    #[tokio::test]
    async fn a_rar_set_7zip_cannot_open_is_cleaned_and_retried_with_unrar() {
        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("a.rar", 4)]);
        let fake = rar_fake();
        fake.write_file_on_call(0, "junk.bin");
        fake.write_file_on_call(1, "good.bin");
        fake.fail_tool(
            ToolKind::SevenZip,
            F::Other,
            "Unpacking failed. Can not open the file as archive",
        );
        assert_eq!(
            run(&fake, req).await,
            RunOutcome::Done {
                archives_removed: false
            }
        );
        let kinds: Vec<ToolKind> = fake.calls().iter().map(|c| c.tool.kind).collect();
        assert_eq!(kinds, vec![ToolKind::SevenZip, ToolKind::Unrar]);
        // The first try's leftovers were cleared before unrar ran.
        let out = tmp.path().join(OUTPUT_DIR);
        assert!(!out.join("junk.bin").exists());
        assert!(out.join("good.bin").exists());
    }

    #[tokio::test]
    async fn a_real_7zip_failure_or_a_missing_unrar_is_not_retried() {
        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("a.rar", 4)]);
        let fake = rar_fake();
        fake.fail_tool(ToolKind::SevenZip, F::Corrupt, "CRC Failed : x");
        assert_eq!(reason(&run(&fake, req).await), F::Corrupt);
        assert_eq!(fake.calls().len(), 1);

        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("a.rar", 4)]);
        let fake = FakeExtractor::with_tools(Tools {
            seven_zip: Some(PathBuf::from("7z")),
            unrar: None,
        });
        fake.fail_tool(
            ToolKind::SevenZip,
            F::Other,
            "Can not open the file as archive",
        );
        assert_eq!(reason(&run(&fake, req).await), F::Other);
        assert_eq!(fake.calls().len(), 1);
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

    #[tokio::test]
    async fn cancel_during_the_size_listing_is_cancelled_and_cleans_up() {
        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("a.7z", 4)]);
        let fake = fake();
        fake.hold_listing();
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
        assert!(fake.calls().is_empty());
    }

    #[tokio::test]
    async fn unsafe_tracked_names_fail_before_anything_runs() {
        for bad in ["", ".", "..", "/x.7z", "a/b.7z", "a\\b.7z", "a\0b.7z"] {
            let tmp = TempDir::new().unwrap();
            let mut req = setup(tmp.path(), &[("a.7z", 4)]);
            req.files.push(TrackedFile {
                name: bad.to_string(),
                size: None,
            });
            let fake = fake();
            match run(&fake, req).await {
                RunOutcome::Failed { reason, message } => {
                    assert_eq!(reason, F::Other, "{bad:?}");
                    assert!(message.contains("unsafe file name"), "{message}");
                }
                other => panic!("{bad:?}: {other:?}"),
            }
            assert!(fake.calls().is_empty());
            assert_eq!(entries(tmp.path()), vec!["a.7z"]);
        }
    }

    #[tokio::test]
    async fn free_space_exactly_needed_passes_and_one_byte_less_fails() {
        let needed = 100 * MIB * 105 / 100 + 64 * MIB;
        for (free, ok) in [(needed, true), (needed - 1, false)] {
            let tmp = TempDir::new().unwrap();
            let req = setup(tmp.path(), &[("a.7z", 4)]);
            let fake = fake();
            fake.set_unpacked_size(Some(100 * MIB));
            fake.set_free_space(free);
            let out = run(&fake, req).await;
            if ok {
                assert!(matches!(out, RunOutcome::Done { .. }), "{out:?}");
            } else {
                assert_eq!(reason(&out), F::NotEnoughSpace);
                assert!(fake.calls().is_empty());
            }
        }
    }

    #[tokio::test]
    async fn cancel_in_place_removes_only_new_entries() {
        let tmp = TempDir::new().unwrap();
        let mut req = setup(tmp.path(), &[("a.7z", 4)]);
        req.target = ExtractTarget::InPlace;
        fs::write(tmp.path().join("before.txt"), b"x").unwrap();
        let fake = fake();
        fake.hold_until_cancelled();
        fake.write_file_on_extract("part.bin");
        fake.set_top_level(&["part.bin"]);
        let cancel = CancellationToken::new();
        let (tx, _rx) = mpsc::unbounded_channel();
        let c2 = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            c2.cancel();
        });
        let out = run_extraction(&fake, req, tx, cancel).await;
        assert_eq!(out, RunOutcome::Cancelled);
        assert_eq!(entries(tmp.path()), vec!["a.7z", "before.txt"]);
    }

    #[tokio::test]
    async fn the_password_reaches_the_listing_and_the_extract_job() {
        let tmp = TempDir::new().unwrap();
        let mut req = setup(tmp.path(), &[("a.7z", 4)]);
        req.password = Some(Password::new("pw".into()));
        let fake = fake();
        fake.set_unpacked_size(Some(1));
        assert!(matches!(run(&fake, req).await, RunOutcome::Done { .. }));
        assert_eq!(fake.calls()[0].password, Some(Password::new("pw".into())));
        assert_eq!(
            fake.listing_passwords(),
            vec![Some(Password::new("pw".into()))]
        );
    }

    #[tokio::test]
    async fn a_successful_publish_replaces_an_old_extracted_folder() {
        let tmp = TempDir::new().unwrap();
        let req = setup(tmp.path(), &[("a.7z", 4)]);
        let old = tmp.path().join(OUTPUT_DIR);
        fs::create_dir(&old).unwrap();
        fs::write(old.join("old.bin"), b"x").unwrap();
        let fake = fake();
        fake.write_file_on_extract("new.bin");
        assert!(matches!(run(&fake, req).await, RunOutcome::Done { .. }));
        assert!(old.join("new.bin").exists());
        assert!(!old.join("old.bin").exists());
    }

    // ----- cleanup after each set (spec 4.8) -----

    /// A request with the switch on and the mode "after each set".
    fn each_set(dir: &Path, files: &[(&str, usize)]) -> RunRequest {
        let mut req = setup(dir, files);
        req.delete_archives = true;
        req.delete_mode = DeleteMode::AfterEachSet;
        req
    }

    const REMOVED: RunOutcome = RunOutcome::Done {
        archives_removed: true,
    };

    #[tokio::test]
    async fn each_set_mode_deletes_a_sets_files_right_after_it_extracts() {
        let tmp = TempDir::new().unwrap();
        let req = each_set(tmp.path(), &[("a.7z", 4), ("b.7z", 4)]);
        let fake = fake();
        fake.watch_paths(vec![tmp.path().join("a.7z"), tmp.path().join("b.7z")]);

        assert_eq!(run(&fake, req).await, REMOVED);

        // Set 1 still exists during its own extract; it is gone during set 2's.
        assert_eq!(fake.observed(), vec![vec![true, true], vec![false, true]]);
        assert_eq!(entries(tmp.path()), vec!["extracted"]);
    }

    #[tokio::test]
    async fn each_set_mode_keeps_earlier_output_and_deletes_nothing_for_the_failed_set() {
        let tmp = TempDir::new().unwrap();
        let req = each_set(tmp.path(), &[("a.7z", 4), ("b.7z", 4)]);
        let out = tmp.path().join(OUTPUT_DIR);
        fs::create_dir(&out).unwrap();
        fs::write(out.join("old.bin"), b"x").unwrap();
        let fake = fake();
        fake.write_file_on_call(0, "one.bin");
        fake.write_file_on_call(1, "partial.bin");
        fake.fail_with(F::Corrupt);
        fake.fail_from_call(1);

        assert_eq!(reason(&run(&fake, req).await), F::Corrupt);

        assert_eq!(entries(tmp.path()), vec!["b.7z", "extracted"]);
        assert_eq!(entries(&out), vec!["old.bin", "one.bin"]);
    }

    #[tokio::test]
    async fn each_set_mode_writes_into_extracted_directly_without_staging() {
        let tmp = TempDir::new().unwrap();
        let req = each_set(tmp.path(), &[("a.7z", 4)]);
        let out = tmp.path().join(OUTPUT_DIR);
        fs::create_dir(&out).unwrap();
        fs::write(out.join("old.bin"), b"x").unwrap();
        let fake = fake();
        fake.write_file_on_extract("new.bin");

        assert_eq!(run(&fake, req).await, REMOVED);

        assert_eq!(fake.calls()[0].output_dir, out);
        assert_eq!(entries(tmp.path()), vec!["extracted"]);
        assert_eq!(entries(&out), vec!["new.bin", "old.bin"], "never replaced");
    }

    #[tokio::test]
    async fn each_set_mode_creates_extracted_when_it_is_missing() {
        let tmp = TempDir::new().unwrap();
        let req = each_set(tmp.path(), &[("a.7z", 4)]);
        let fake = fake();
        fake.write_file_on_extract("new.bin");

        assert_eq!(run(&fake, req).await, REMOVED);

        assert_eq!(
            entries(&tmp.path().join(OUTPUT_DIR)),
            vec!["new.bin"],
            "created on demand"
        );
    }

    #[tokio::test]
    async fn each_set_mode_in_place_uses_the_game_folder() {
        let tmp = TempDir::new().unwrap();
        let mut req = each_set(tmp.path(), &[("a.7z", 4), ("b.7z", 4)]);
        req.target = ExtractTarget::InPlace;
        fs::write(tmp.path().join("before.txt"), b"x").unwrap();
        let fake = fake();
        fake.write_file_on_call(0, "one.bin");
        fake.write_file_on_call(1, "two.bin");

        assert_eq!(run(&fake, req).await, REMOVED);

        assert_eq!(fake.calls()[0].output_dir, tmp.path());
        assert_eq!(
            entries(tmp.path()),
            vec!["before.txt", "one.bin", "two.bin"]
        );
    }

    #[tokio::test]
    async fn each_set_mode_in_place_failure_removes_only_the_failed_sets_new_entries() {
        let tmp = TempDir::new().unwrap();
        let mut req = each_set(tmp.path(), &[("a.7z", 4), ("b.7z", 4)]);
        req.target = ExtractTarget::InPlace;
        fs::write(tmp.path().join("before.txt"), b"x").unwrap();
        let fake = fake();
        fake.set_top_level(&["one.bin", "partial.bin"]);
        fake.write_file_on_call(0, "one.bin");
        fake.write_file_on_call(1, "partial.bin");
        fake.fail_with(F::Corrupt);
        fake.fail_from_call(1);

        assert_eq!(reason(&run(&fake, req).await), F::Corrupt);

        assert_eq!(entries(tmp.path()), vec!["b.7z", "before.txt", "one.bin"]);
    }

    #[tokio::test]
    async fn retry_skips_a_set_whose_files_are_all_gone_and_extracts_the_rest() {
        let tmp = TempDir::new().unwrap();
        let req = each_set(tmp.path(), &[("a.7z", 4), ("b.7z", 4)]);
        fs::remove_file(tmp.path().join("a.7z")).unwrap();
        let fake = fake();

        assert_eq!(run(&fake, req).await, REMOVED);

        let calls = fake.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].first_volume, tmp.path().join("b.7z"));
        assert_eq!(entries(tmp.path()), vec!["extracted"]);
    }

    #[tokio::test]
    async fn retry_where_every_set_is_gone_extracts_nothing_and_is_done() {
        let tmp = TempDir::new().unwrap();
        let req = each_set(tmp.path(), &[("a.7z", 4)]);
        fs::remove_file(tmp.path().join("a.7z")).unwrap();
        let fake = fake();

        assert_eq!(run(&fake, req).await, REMOVED);

        assert!(fake.calls().is_empty());
    }

    #[tokio::test]
    async fn retry_with_some_files_of_a_set_missing_is_missing_parts() {
        let tmp = TempDir::new().unwrap();
        let req = each_set(tmp.path(), &[("g.7z.001", 4), ("g.7z.002", 4)]);
        fs::remove_file(tmp.path().join("g.7z.002")).unwrap();
        let fake = fake();

        assert_eq!(reason(&run(&fake, req).await), F::MissingParts);

        assert!(fake.calls().is_empty());
        assert_eq!(entries(tmp.path()), vec!["g.7z.001"]);
    }

    #[tokio::test]
    async fn skip_of_missing_sets_does_not_apply_when_delete_archives_is_off() {
        for (delete_archives, mode) in [
            (false, DeleteMode::AfterEachSet),
            (true, DeleteMode::AfterAll),
            (false, DeleteMode::AfterAll),
        ] {
            let tmp = TempDir::new().unwrap();
            let mut req = setup(tmp.path(), &[("a.7z", 4), ("b.7z", 4)]);
            req.delete_archives = delete_archives;
            req.delete_mode = mode;
            fs::remove_file(tmp.path().join("a.7z")).unwrap();
            let fake = fake();

            let out = run(&fake, req).await;

            assert_eq!(reason(&out), F::MissingParts, "{delete_archives} {mode:?}");
            assert!(fake.calls().is_empty());
            assert_eq!(entries(tmp.path()), vec!["b.7z"]);
        }
    }

    #[tokio::test]
    async fn each_set_mode_is_ignored_while_delete_archives_is_off() {
        let tmp = TempDir::new().unwrap();
        let mut req = each_set(tmp.path(), &[("a.7z", 4)]);
        req.delete_archives = false;
        let fake = fake();

        let out = run(&fake, req).await;

        assert_eq!(
            out,
            RunOutcome::Done {
                archives_removed: false
            }
        );
        assert_eq!(fake.calls()[0].output_dir, tmp.path().join(STAGING_DIR));
        assert_eq!(entries(tmp.path()), vec!["a.7z", "extracted"]);
    }

    #[tokio::test]
    async fn after_all_mode_still_deletes_nothing_when_a_later_set_fails() {
        let tmp = TempDir::new().unwrap();
        let mut req = setup(tmp.path(), &[("a.7z", 4), ("b.7z", 4)]);
        req.delete_archives = true;
        req.delete_mode = DeleteMode::AfterAll;
        let fake = fake();
        fake.write_file_on_call(1, "partial.bin");
        fake.fail_with(F::Corrupt);
        fake.fail_from_call(1);
        fake.watch_paths(vec![tmp.path().join("a.7z")]);

        assert_eq!(reason(&run(&fake, req).await), F::Corrupt);

        assert_eq!(fake.observed(), vec![vec![true], vec![true]]);
        assert_eq!(entries(tmp.path()), vec!["a.7z", "b.7z"]);
    }

    #[tokio::test]
    async fn output_is_never_deleted_by_cleanup() {
        for mode in [DeleteMode::AfterAll, DeleteMode::AfterEachSet] {
            for target in [ExtractTarget::Subfolder, ExtractTarget::InPlace] {
                let tmp = TempDir::new().unwrap();
                let mut req = setup(tmp.path(), &[("a.7z", 4), ("b.7z", 4)]);
                req.delete_archives = true;
                req.delete_mode = mode;
                req.target = target;
                let out = match target {
                    ExtractTarget::Subfolder => tmp.path().join(OUTPUT_DIR),
                    ExtractTarget::InPlace => tmp.path().to_path_buf(),
                };
                if mode == DeleteMode::AfterEachSet {
                    fs::create_dir_all(out.join("MD5")).unwrap();
                    fs::write(out.join("MD5").join("sums.txt"), b"x").unwrap();
                }
                let fake = fake();
                fake.write_file_on_extract("setup.exe");
                fake.write_file_on_call(0, "fg-01.bin");
                fake.write_file_on_call(1, "fg-02.bin");

                assert_eq!(run(&fake, req).await, REMOVED, "{mode:?} {target:?}");

                for kept in ["setup.exe", "fg-01.bin", "fg-02.bin"] {
                    assert!(out.join(kept).exists(), "{kept} {mode:?} {target:?}");
                }
                if mode == DeleteMode::AfterEachSet {
                    assert!(out.join("MD5").join("sums.txt").exists(), "{target:?}");
                }
                assert!(!tmp.path().join("a.7z").exists());
                assert!(!tmp.path().join("b.7z").exists());
            }
        }
    }

    #[tokio::test]
    async fn cancel_during_set_two_keeps_set_one_output_and_deletion() {
        let tmp = TempDir::new().unwrap();
        let req = each_set(tmp.path(), &[("a.7z", 4), ("b.7z", 4)]);
        let fake = fake();
        fake.write_file_on_call(0, "one.bin");
        fake.write_file_on_call(1, "part.bin");
        fake.hold_from_call(1);
        let cancel = CancellationToken::new();
        let (tx, _rx) = mpsc::unbounded_channel();
        let c2 = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            c2.cancel();
        });

        let out = run_extraction(&fake, req, tx, cancel).await;

        assert_eq!(out, RunOutcome::Cancelled);
        assert_eq!(entries(tmp.path()), vec!["b.7z", "extracted"]);
        assert_eq!(entries(&tmp.path().join(OUTPUT_DIR)), vec!["one.bin"]);
    }

    #[tokio::test]
    async fn percent_counts_skipped_sets_as_done() {
        let tmp = TempDir::new().unwrap();
        let req = each_set(tmp.path(), &[("a.7z", 4), ("b.7z", 4), ("c.7z", 4)]);
        fs::remove_file(tmp.path().join("a.7z")).unwrap();
        let fake = fake();
        let (tx, mut rx) = mpsc::unbounded_channel();

        let out = run_extraction(&fake, req, tx, CancellationToken::new()).await;

        assert_eq!(out, REMOVED);
        let mut got = Vec::new();
        while let Ok(p) = rx.try_recv() {
            got.push(p);
        }
        assert_eq!(got, vec![33, 66, 100]);
    }
}
