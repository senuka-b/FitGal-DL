//! The run for "delete after each set" (spec 4.8).
//!
//! An earlier set's archives are already gone when a later set fails, so the
//! staging design (throw the whole output away on failure) cannot be used. The
//! output is written straight into the target folder instead (`extracted`,
//! created if missing and never replaced, or the game folder in place mode).
//! Before each set the run notes the folder's top-level names; when that set
//! fails or is cancelled only the entries that appeared since then (and are
//! not tracked archives) are removed, so the earlier sets' output stays.
//!
//! The only files this path ever deletes are the volumes of a set that has just
//! unpacked successfully, through [`fs_ops::delete_archives`].

use std::path::{Path, PathBuf};

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{
    Planned, Progress, RunRequest, Stop, blocking, check_space, expected_parts, extract_set,
    plan_sets, tracked_names,
};
use crate::extract::fs_ops::{self, Scope, Snapshot};
use crate::extract::output::failure_message;
use crate::extract::{ExtractFailure, Extractor};

/// What a set looks like on disk at the start of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetState {
    /// Every volume is there with the expected size: unpack it.
    Present,
    /// Every volume is gone: an earlier run unpacked and deleted it.
    Gone,
}

/// Runs every set in order, deleting each set's files as soon as it unpacked;
/// returns whether every set's files are gone afterwards (sets that were
/// already gone count as removed).
pub(super) async fn execute(
    extractor: &dyn Extractor,
    request: &RunRequest,
    progress: mpsc::UnboundedSender<u8>,
    cancel: &CancellationToken,
) -> Result<bool, Stop> {
    let mut plan = plan_sets(extractor, request)?;
    let states = classify_sets(request, &plan, cancel).await?;
    if cancel.is_cancelled() {
        return Err(Stop::Cancelled);
    }

    let folder = request.folder.clone();
    let target = request.target;
    let output_dir = blocking(move || fs_ops::prepare_direct_output(&folder, target))
        .await
        .map_err(|e| Stop::from_io(&e, cancel))?;

    let pending: Vec<Planned> = plan
        .iter()
        .zip(&states)
        .filter(|(_, state)| **state == SetState::Present)
        .map(|(planned, _)| planned.clone())
        .collect();
    let mut listed = if pending.is_empty() {
        Vec::new()
    } else {
        check_space(extractor, request, &pending, cancel).await?
    }
    .into_iter();
    // Hand each set the names its listing gave (`None` for a set that is gone
    // or whose listing gave none).
    for (planned, state) in plan.iter_mut().zip(&states) {
        if *state == SetState::Present {
            planned.top_level = listed.next().flatten();
        }
    }

    let count = plan.len();
    let mut reporter = Progress {
        tx: progress,
        last: 0,
        count,
    };
    let mut all_removed = true;
    for (index, (planned, state)) in plan.iter().zip(&states).enumerate() {
        if cancel.is_cancelled() {
            return Err(Stop::Cancelled);
        }
        match state {
            SetState::Gone => reporter.report(index, 100),
            SetState::Present => {
                unpack_set(
                    extractor,
                    request,
                    planned,
                    &output_dir,
                    index,
                    &mut reporter,
                    cancel,
                )
                .await?;
                all_removed &= delete_set_files(request, planned).await;
            }
        }
    }
    reporter.report(count.saturating_sub(1), 100);
    Ok(all_removed)
}

/// Looks at every set on disk. A set with all volumes (right sizes) is
/// `Present`, one with no volume at all is `Gone`, anything in between is
/// `MissingParts`. A volume that cannot be read for another reason than being
/// absent counts as damaged, never as gone.
async fn classify_sets(
    request: &RunRequest,
    plan: &[Planned],
    cancel: &CancellationToken,
) -> Result<Vec<SetState>, Stop> {
    let expected: Vec<Vec<(PathBuf, Option<u64>)>> = plan
        .iter()
        .map(|planned| expected_parts(request, planned))
        .collect();
    let states: Option<Vec<SetState>> = blocking(move || {
        Ok(expected
            .iter()
            .map(|parts| classify(parts))
            .collect::<Option<Vec<SetState>>>())
    })
    .await
    .map_err(|e| Stop::from_io(&e, cancel))?;
    states.ok_or_else(|| {
        Stop::failed(
            ExtractFailure::MissingParts,
            failure_message(ExtractFailure::MissingParts, ""),
        )
    })
}

/// The state of one set's volumes, or `None` when some are absent or damaged.
fn classify(parts: &[(PathBuf, Option<u64>)]) -> Option<SetState> {
    let mut present = 0;
    let mut gone = 0;
    for (path, size) in parts {
        match std::fs::metadata(path) {
            Ok(meta) if size.is_none_or(|s| meta.len() == s) => present += 1,
            Ok(_) => return None,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => gone += 1,
            Err(_) => return None,
        }
    }
    match (present, gone) {
        (_, 0) => Some(SetState::Present),
        (0, _) => Some(SetState::Gone),
        _ => None,
    }
}

/// Unpacks one set. When it fails or is cancelled, removes what it left behind
/// in the output folder (only entries new since just before this set).
/// The set's `top_level` is what its listing says it unpacks to.
async fn unpack_set(
    extractor: &dyn Extractor,
    request: &RunRequest,
    planned: &Planned,
    output_dir: &Path,
    index: usize,
    reporter: &mut Progress,
    cancel: &CancellationToken,
) -> Result<(), Stop> {
    let dir = output_dir.to_path_buf();
    let before = blocking(move || fs_ops::snapshot(&dir))
        .await
        .map_err(|e| Stop::from_io(&e, cancel))?;
    let result = extract_set(
        extractor, request, planned, output_dir, index, reporter, cancel,
    )
    .await;
    if result.is_err() {
        discard_set_output(request, output_dir, before, planned.top_level.as_deref()).await;
    }
    result
}

/// Removes the entries a stopped set added to the output folder. Best effort:
/// an error is logged and never replaces the run's own outcome. Tracked
/// archive names are kept, and nothing that existed before the set is touched.
/// The game folder itself may be shared with other programs, so there only
/// the entries `names` lists are removed (and nothing when it is unknown);
/// `extracted` is the app's own folder.
async fn discard_set_output(
    request: &RunRequest,
    output_dir: &Path,
    before: Snapshot,
    names: Option<&[String]>,
) {
    let dir = output_dir.to_path_buf();
    let keep = tracked_names(request);
    let shared = output_dir == request.folder;
    let only: Vec<String> = match (shared, names) {
        (true, Some(names)) => names.to_vec(),
        (true, None) => {
            tracing::warn!(
                "the archive listing did not name its files, so nothing was removed \
                 from the game folder after the stopped set"
            );
            return;
        }
        (false, _) => Vec::new(),
    };
    let result = blocking(move || {
        let scope = if shared {
            Scope::Only(&only)
        } else {
            Scope::Everything
        };
        fs_ops::discard_new_entries(&dir, &before, &keep, scope)
    })
    .await;
    if let Err(err) = result {
        tracing::warn!("cleanup after a stopped set failed: {err}");
    }
}

/// Deletes the files of a set that just unpacked; returns whether it worked.
/// A failure is logged and leaves the files, the run goes on.
async fn delete_set_files(request: &RunRequest, planned: &Planned) -> bool {
    let folder = request.folder.clone();
    let names = planned.set.files.clone();
    match blocking(move || fs_ops::delete_archives(&folder, &names)).await {
        Ok(_) => true,
        Err(err) => {
            tracing::warn!("could not delete the unpacked archives of a set: {err}");
            false
        }
    }
}
