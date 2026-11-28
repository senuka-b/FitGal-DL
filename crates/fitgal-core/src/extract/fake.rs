//! A scriptable [`Extractor`] for tests: no child process, just recorded
//! calls and canned results.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures::FutureExt;
use futures::future::BoxFuture;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::output::failure_message;
use super::{
    ExtractError, ExtractFailure, ExtractJob, Extractor, Password, SetListing, ToolKind, ToolRef,
    Tools,
};

/// What the fake was asked to extract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExtractJobRecord {
    pub tool: ToolRef,
    pub first_volume: PathBuf,
    pub output_dir: PathBuf,
    pub password: Option<Password>,
}

#[derive(Default)]
struct Script {
    tools: Tools,
    failure: Option<ExtractFailure>,
    free_space: Option<u64>,
    unpacked_size: Option<u64>,
    top_level: Option<Vec<String>>,
    tool_failure: Option<(ToolKind, ExtractFailure, String)>,
    listing_failure: Option<ExtractFailure>,
    hold_listing: bool,
    listing_passwords: Vec<Option<Password>>,
    fail_from_call: usize,
    writes: Vec<String>,
    call_writes: Vec<(usize, String)>,
    watched: Vec<PathBuf>,
    observed: Vec<Vec<bool>>,
    hold_from: Option<usize>,
    panic_on_extract: bool,
    failure_message: Option<String>,
    percents: Vec<u8>,
    calls: Vec<ExtractJobRecord>,
}

/// A fake extractor; clones share their script and call log.
#[derive(Clone, Default)]
pub(crate) struct FakeExtractor {
    script: Arc<Mutex<Script>>,
}

impl FakeExtractor {
    /// A fake with no tools, plenty of free space and no scripted failure.
    pub fn new() -> Self {
        Self::default()
    }

    /// A fake whose `tools()` returns `tools`.
    pub fn with_tools(tools: Tools) -> Self {
        let fake = Self::new();
        fake.lock().tools = tools;
        fake
    }

    /// Makes every `extract` fail with `reason`.
    pub fn fail_with(&self, reason: ExtractFailure) {
        self.lock().failure = Some(reason);
    }

    /// Makes every `unpacked_size` listing wait forever.
    pub fn hold_listing(&self) {
        self.lock().hold_listing = true;
    }

    /// The password of every `unpacked_size` call so far, in order.
    pub fn listing_passwords(&self) -> Vec<Option<Password>> {
        self.lock().listing_passwords.clone()
    }

    /// Makes `extract` fail only from the call with this zero-based index on.
    pub fn fail_from_call(&self, index: usize) {
        self.lock().fail_from_call = index;
    }

    /// Makes every `unpacked_size` listing fail with `reason`.
    pub fn fail_listing(&self, reason: ExtractFailure) {
        self.lock().listing_failure = Some(reason);
    }

    /// Makes every `extract` write a file called `name` into its output folder.
    pub fn write_file_on_extract(&self, name: &str) {
        self.lock().writes.push(name.to_string());
    }

    /// Makes only the `extract` call with this zero-based index write a file
    /// called `name` into its output folder.
    pub fn write_file_on_call(&self, index: usize, name: &str) {
        self.lock().call_writes.push((index, name.to_string()));
    }

    /// Makes every `extract` note which of `paths` exist when it is called.
    pub fn watch_paths(&self, paths: Vec<PathBuf>) {
        self.lock().watched = paths;
    }

    /// For every `extract` call so far, whether each watched path existed at
    /// the moment of the call.
    pub fn observed(&self) -> Vec<Vec<bool>> {
        self.lock().observed.clone()
    }

    /// Sets what `free_space` reports.
    pub fn set_free_space(&self, bytes: u64) {
        self.lock().free_space = Some(bytes);
    }

    /// Sets what `unpacked_size` reports.
    pub fn set_unpacked_size(&self, size: Option<u64>) {
        self.lock().unpacked_size = size;
    }

    /// Sets the top-level names every listing reports (default: unknown).
    pub fn set_top_level(&self, names: &[&str]) {
        self.lock().top_level = Some(names.iter().map(|n| (*n).to_string()).collect());
    }

    /// Makes every `extract` run with a `kind` tool fail with `reason` and
    /// exactly `message`; runs with another tool are not affected.
    pub fn fail_tool(&self, kind: ToolKind, reason: ExtractFailure, message: &str) {
        self.lock().tool_failure = Some((kind, reason, message.to_string()));
    }

    /// Every `extract` call so far, in order.
    pub fn calls(&self) -> Vec<ExtractJobRecord> {
        self.lock().calls.clone()
    }

    /// Makes every `extract` panic.
    pub fn panic_on_extract(&self) {
        self.lock().panic_on_extract = true;
    }

    /// Makes a scripted `extract` failure carry this exact message.
    pub fn failure_message(&self, message: &str) {
        self.lock().failure_message = Some(message.to_string());
    }

    /// Makes `extract` wait for its token, then fail with `cancelled`.
    pub fn hold_until_cancelled(&self) {
        self.lock().hold_from = Some(0);
    }

    /// Makes `extract` wait for its token only from the call with this
    /// zero-based index on; earlier calls succeed.
    pub fn hold_from_call(&self, index: usize) {
        self.lock().hold_from = Some(index);
    }

    /// The percentages every `extract` sends before it finishes.
    pub fn percents(&self, percents: Vec<u8>) {
        self.lock().percents = percents;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Script> {
        // A poisoned script only means another test thread panicked.
        self.script.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Extractor for FakeExtractor {
    fn tools(&self) -> Tools {
        self.lock().tools.clone()
    }

    fn list_set<'a>(
        &'a self,
        _tool: &'a ToolRef,
        _first_volume: &'a Path,
        password: Option<&'a Password>,
    ) -> BoxFuture<'a, Result<SetListing, ExtractError>> {
        let (listing, failure, hold) = {
            let mut script = self.lock();
            script.listing_passwords.push(password.cloned());
            (
                SetListing {
                    unpacked_size: script.unpacked_size,
                    top_level: script.top_level.clone(),
                },
                script.listing_failure,
                script.hold_listing,
            )
        };
        async move {
            if hold {
                std::future::pending::<()>().await;
            }
            match failure {
                Some(reason) => Err(ExtractError {
                    reason,
                    message: failure_message(reason, ""),
                }),
                None => Ok(listing),
            }
        }
        .boxed()
    }

    fn extract(
        &self,
        job: ExtractJob,
        progress: mpsc::UnboundedSender<u8>,
        cancel: CancellationToken,
    ) -> BoxFuture<'_, Result<(), ExtractError>> {
        let (percents, hold, failure, writes, panics, message, tool_failure) = {
            let mut script = self.lock();
            let index = script.calls.len();
            script.calls.push(ExtractJobRecord {
                tool: job.tool.clone(),
                first_volume: job.first_volume.clone(),
                output_dir: job.output_dir.clone(),
                password: job.password.clone(),
            });
            let present: Vec<bool> = script.watched.iter().map(|path| path.exists()).collect();
            script.observed.push(present);
            let failure = script.failure.filter(|_| index >= script.fail_from_call);
            let mut writes = script.writes.clone();
            writes.extend(
                script
                    .call_writes
                    .iter()
                    .filter(|(call, _)| *call == index)
                    .map(|(_, name)| name.clone()),
            );
            (
                script.percents.clone(),
                script.hold_from.is_some_and(|from| index >= from),
                failure,
                writes,
                script.panic_on_extract,
                script.failure_message.clone(),
                script
                    .tool_failure
                    .clone()
                    .filter(|(kind, _, _)| *kind == job.tool.kind),
            )
        };
        let output_dir = job.output_dir;
        async move {
            assert!(!panics, "scripted panic in the fake extractor");
            for name in &writes {
                let _ = std::fs::write(output_dir.join(name), b"x");
            }
            for p in percents {
                let _ = progress.send(p);
            }
            if hold {
                cancel.cancelled().await;
                return Err(ExtractError::cancelled());
            }
            if let Some((_, reason, text)) = tool_failure {
                return Err(ExtractError {
                    reason,
                    message: text,
                });
            }
            match failure {
                Some(reason) => Err(ExtractError {
                    reason,
                    message: message.unwrap_or_else(|| failure_message(reason, "")),
                }),
                None => Ok(()),
            }
        }
        .boxed()
    }

    fn free_space(&self, _path: &Path) -> io::Result<u64> {
        Ok(self.lock().free_space.unwrap_or(u64::MAX))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> ExtractJob {
        ExtractJob {
            tool: ToolRef {
                kind: ToolKind::SevenZip,
                path: PathBuf::from("7z"),
            },
            first_volume: PathBuf::from("/g/a.7z.001"),
            output_dir: PathBuf::from("/g/out"),
            password: Some(Password::new("pw".into())),
        }
    }

    #[tokio::test]
    async fn fake_records_jobs_and_emits_scripted_percents() {
        let fake = FakeExtractor::new();
        fake.percents(vec![10, 60, 100]);
        fake.set_free_space(777);
        fake.set_unpacked_size(Some(42));
        let (tx, mut rx) = mpsc::unbounded_channel();
        fake.extract(job(), tx, CancellationToken::new())
            .await
            .unwrap();
        let mut got = Vec::new();
        while let Some(p) = rx.recv().await {
            got.push(p);
        }
        assert_eq!(got, vec![10, 60, 100]);
        let calls = fake.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].first_volume, PathBuf::from("/g/a.7z.001"));
        assert_eq!(fake.free_space(Path::new("/")).unwrap(), 777);
        let tool = job().tool;
        assert_eq!(
            fake.list_set(&tool, Path::new("x"), None).await,
            Ok(SetListing {
                unpacked_size: Some(42),
                top_level: None
            })
        );

        let failing = FakeExtractor::with_tools(Tools::default());
        failing.fail_with(ExtractFailure::Corrupt);
        let (tx, _rx) = mpsc::unbounded_channel();
        let err = failing
            .extract(job(), tx, CancellationToken::new())
            .await
            .unwrap_err();
        assert_eq!(err.reason, ExtractFailure::Corrupt);

        let held = FakeExtractor::new();
        held.hold_until_cancelled();
        let cancel = CancellationToken::new();
        let (tx, _rx) = mpsc::unbounded_channel();
        let c2 = cancel.clone();
        tokio::spawn(async move { c2.cancel() });
        let err = held.extract(job(), tx, cancel).await.unwrap_err();
        assert_eq!(err, ExtractError::cancelled());
    }
}
