//! The in-app updater: look for a new version at start, download it on
//! request, and install it through the clean shutdown.
//!
//! One task owns everything that changes: the [`Machine`] (which step the
//! update is in), the plugin's `Update` and the downloaded bytes. Commands and
//! the check and download jobs only send it messages, so nothing is behind a
//! lock. The page learns of every change through the `update-event` event and
//! can ask for the current state with `update_status`.
//!
//! Releases are signed; the plugin checks the signature against the public key
//! in `tauri.conf.json` before it installs anything. A release build always
//! asks the address in that file. Only a debug build may be pointed elsewhere,
//! with `FITGAL_UPDATE_ENDPOINT`, so a shipped app can never be redirected.

use std::ffi::{OsStr, OsString};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::{Update, UpdaterExt};
use thiserror::Error;
use tokio::sync::{mpsc, oneshot};
use url::Url;

use crate::shutdown::{Installer, ShutdownTrigger};

/// The event the page listens to; its payload is an [`UpdateView`].
pub const UPDATE_EVENT: &str = "update-event";

/// The page where every release can be downloaded by hand.
pub const RELEASE_PAGE: &str = "https://github.com/senuka-b/FitGal-DL/releases/latest";

/// The debug-only variable that replaces the update address.
const ENDPOINT_VARIABLE: &str = "FITGAL_UPDATE_ENDPOINT";

/// The least time between two progress messages.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

/// Where the update is in its life.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum UpdatePhase {
    /// No update is known.
    None,
    /// A newer version exists and has not been downloaded.
    Available,
    /// The download is running.
    Downloading,
    /// The download finished; the update can be installed.
    Ready,
    /// The download failed; it may be tried again.
    Failed,
    /// The app is closing to install the update.
    Installing,
}

/// Whether this install can replace itself.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum InstallKind {
    /// The app can download and install the update itself.
    InPlace,
    /// The user must install the new version by hand (for example a `.deb`).
    Manual,
}

/// Decides how this install updates. Windows installs always can. On Linux
/// only an AppImage can (it sets `APPIMAGE`); any other package cannot.
pub fn install_kind(windows: bool, appimage_env: Option<&OsStr>) -> InstallKind {
    let is_appimage: bool = appimage_env.is_some_and(|value| !value.is_empty());
    if windows || is_appimage {
        InstallKind::InPlace
    } else {
        InstallKind::Manual
    }
}

/// What the page sees of the update.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateView {
    /// Where the update is.
    pub state: UpdatePhase,
    /// The new version, once one is known.
    pub version: Option<String>,
    /// The release notes, if the release has any.
    pub notes: Option<String>,
    /// Whether the app can install the update itself.
    pub kind: InstallKind,
    /// Bytes downloaded so far.
    pub received: u64,
    /// Bytes in the whole download, if the server said.
    pub total: Option<u64>,
    /// Why the last download failed.
    pub message: Option<String>,
}

/// A step the machine does not allow right now.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("{0}")]
pub struct Refused(&'static str);

/// The steps of an update, with no I/O. The task keeps the plugin's `Update`
/// and the downloaded bytes beside it; the machine holds neither.
pub struct Machine {
    view: UpdateView,
}

impl Machine {
    /// A machine that knows of no update.
    pub fn new(kind: InstallKind) -> Machine {
        Machine {
            view: UpdateView {
                state: UpdatePhase::None,
                version: None,
                notes: None,
                kind,
                received: 0,
                total: None,
                message: None,
            },
        }
    }

    /// What the page should show.
    pub fn view(&self) -> &UpdateView {
        &self.view
    }

    /// The start-up check finished. A failed or empty check changes nothing:
    /// an update is only worth a message when there is one.
    pub fn on_check(&mut self, result: Result<Option<(String, Option<String>)>, String>) {
        if let Ok(Some((version, notes))) = result {
            self.view.state = UpdatePhase::Available;
            self.view.version = Some(version);
            self.view.notes = notes;
        }
    }

    /// Starts the download. Allowed from `Available` or `Failed`, and only
    /// when the app can install the update itself.
    pub fn begin_download(&mut self) -> Result<(), Refused> {
        if self.view.kind == InstallKind::Manual {
            return Err(Refused("This install is updated by hand."));
        }
        match self.view.state {
            UpdatePhase::Available | UpdatePhase::Failed => {}
            UpdatePhase::Downloading => return Err(Refused("The update is already downloading.")),
            _ => return Err(Refused("There is no update to download.")),
        }
        self.view.state = UpdatePhase::Downloading;
        self.view.received = 0;
        self.view.total = None;
        self.view.message = None;
        Ok(())
    }

    /// The download got further. Ignored outside a download.
    pub fn on_progress(&mut self, received: u64, total: Option<u64>) {
        if self.view.state == UpdatePhase::Downloading {
            self.view.received = received;
            self.view.total = total;
        }
    }

    /// The download ended, with a user-facing message if it failed. Ignored
    /// outside a download.
    pub fn on_downloaded(&mut self, result: Result<(), String>) {
        if self.view.state != UpdatePhase::Downloading {
            return;
        }
        match result {
            Ok(()) => self.view.state = UpdatePhase::Ready,
            Err(message) => {
                self.view.state = UpdatePhase::Failed;
                self.view.message = Some(message);
            }
        }
    }

    /// Starts the install. Allowed only from `Ready`.
    pub fn begin_install(&mut self) -> Result<(), Refused> {
        if self.view.state != UpdatePhase::Ready {
            return Err(Refused("The update is not ready to install."));
        }
        self.view.state = UpdatePhase::Installing;
        Ok(())
    }

    /// Goes back from `Installing` to `Ready`, when the app could not start closing.
    pub fn abort_install(&mut self) {
        if self.view.state == UpdatePhase::Installing {
            self.view.state = UpdatePhase::Ready;
        }
    }
}

/// Where a check should look.
#[derive(Debug, PartialEq, Eq)]
enum CheckPlan {
    /// Use the address in `tauri.conf.json`.
    Configured,
    /// Use this address instead (debug builds only).
    Override(Url),
    /// Do not check at all.
    Skip,
}

/// Chooses where to check. A release build always uses the configured
/// address and ignores the variable. A debug build checks only when the
/// variable holds a valid address, so a plain `pnpm tauri dev` makes no
/// request.
fn check_plan(debug_build: bool, variable: Option<&OsStr>) -> CheckPlan {
    if !debug_build {
        return CheckPlan::Configured;
    }
    let Some(text) = variable.and_then(OsStr::to_str) else {
        return CheckPlan::Skip;
    };
    match Url::parse(text) {
        Ok(url) => CheckPlan::Override(url),
        Err(_) => CheckPlan::Skip,
    }
}

/// A short name for what went wrong. The plugin's own messages can contain
/// the address, so only this name is logged and nothing else is shown.
fn error_kind(error: &tauri_plugin_updater::Error) -> &'static str {
    use tauri_plugin_updater::Error;
    match error {
        Error::Reqwest(_) | Error::Network(_) | Error::ReleaseNotFound => "network",
        Error::Minisign(_)
        | Error::Base64(_)
        | Error::SignatureUtf8(_)
        | Error::SignedVersionMismatch { .. }
        | Error::MissingSignedVersion => "signature",
        Error::Io(_) | Error::TempDirNotFound | Error::TempDirNotOnSameMountPoint => "disk",
        _ => "other",
    }
}

/// What the commands and jobs send the task.
enum UpdaterMessage {
    /// A command: reply with the current view.
    Status(oneshot::Sender<UpdateView>),
    /// A command: start the download.
    Download(oneshot::Sender<Result<(), String>>),
    /// A command: close the app and install.
    Install(oneshot::Sender<Result<(), String>>),
    /// The start-up check finished.
    Checked(Result<Option<Box<Update>>, String>),
    /// The download got further.
    Progress { received: u64, total: Option<u64> },
    /// The download ended, with the bytes or a user-facing message.
    Downloaded(Result<Vec<u8>, String>),
}

/// Talks to the updater task. Cheap to clone.
#[derive(Clone)]
pub struct UpdaterHandle {
    sender: mpsc::UnboundedSender<UpdaterMessage>,
}

impl UpdaterHandle {
    /// Sends the message `make` builds and waits for the task's reply.
    async fn ask<T>(
        &self,
        make: impl FnOnce(oneshot::Sender<T>) -> UpdaterMessage,
    ) -> Result<T, String> {
        let (reply, answer) = oneshot::channel();
        self.sender
            .send(make(reply))
            .map_err(|_| "The updater is not running.".to_string())?;
        answer
            .await
            .map_err(|_| "The updater is not running.".to_string())
    }

    /// The current update state.
    pub async fn status(&self) -> Result<UpdateView, String> {
        self.ask(UpdaterMessage::Status).await
    }

    /// Starts the download, or says why it cannot start.
    pub async fn download(&self) -> Result<(), String> {
        self.ask(UpdaterMessage::Download).await?
    }

    /// Starts the install, or says why it cannot start.
    pub async fn install(&self) -> Result<(), String> {
        self.ask(UpdaterMessage::Install).await?
    }
}

/// Starts the updater task and, where allowed, the check for a new version.
pub fn spawn_updater(app: AppHandle, shutdown: ShutdownTrigger) -> UpdaterHandle {
    let (sender, mut messages) = mpsc::unbounded_channel();
    let kind: InstallKind = install_kind(cfg!(windows), std::env::var_os("APPIMAGE").as_deref());
    let variable: Option<OsString> = std::env::var_os(ENDPOINT_VARIABLE);
    let plan: CheckPlan = check_plan(cfg!(debug_assertions), variable.as_deref());
    if plan != CheckPlan::Skip {
        spawn_check(app.clone(), plan, sender.clone());
    }
    let mut task = UpdaterTask {
        app,
        shutdown,
        sender: sender.clone(),
        machine: Machine::new(kind),
        update: None,
        bytes: None,
    };
    tauri::async_runtime::spawn(async move {
        while let Some(message) = messages.recv().await {
            task.handle(message);
        }
    });
    UpdaterHandle { sender }
}

/// Asks the update address in the background and reports back to the task.
fn spawn_check(app: AppHandle, plan: CheckPlan, sender: mpsc::UnboundedSender<UpdaterMessage>) {
    tauri::async_runtime::spawn(async move {
        let result: Result<Option<Box<Update>>, String> = check(&app, plan).await;
        // A closed channel means the app is ending.
        let _ = sender.send(UpdaterMessage::Checked(result));
    });
}

/// One check for a new version. The error is only a short kind name.
async fn check(app: &AppHandle, plan: CheckPlan) -> Result<Option<Box<Update>>, String> {
    let mut builder = app.updater_builder();
    if let CheckPlan::Override(url) = plan {
        builder = builder
            .endpoints(vec![url])
            .map_err(|error| error_kind(&error).to_string())?;
    }
    let updater = builder
        .build()
        .map_err(|error| error_kind(&error).to_string())?;
    updater
        .check()
        .await
        .map(|found| found.map(Box::new))
        .map_err(|error| error_kind(&error).to_string())
}

/// Downloads the update, sending progress at most every [`PROGRESS_INTERVAL`]
/// plus the final value, then the bytes (or a user-facing failure).
fn spawn_download(update: Update, sender: mpsc::UnboundedSender<UpdaterMessage>) {
    tauri::async_runtime::spawn(async move {
        let mut received: u64 = 0;
        let mut total: Option<u64> = None;
        let mut last_sent: Option<Instant> = None;
        let progress_sender = sender.clone();
        let result = update
            .download(
                |chunk, content_length| {
                    received += chunk as u64;
                    total = content_length;
                    if last_sent.is_none_or(|sent| sent.elapsed() >= PROGRESS_INTERVAL) {
                        last_sent = Some(Instant::now());
                        let _ = progress_sender.send(UpdaterMessage::Progress { received, total });
                    }
                },
                || {},
            )
            .await;
        let outcome: Result<Vec<u8>, String> = match result {
            Ok(bytes) => {
                let _ = sender.send(UpdaterMessage::Progress { received, total });
                Ok(bytes)
            }
            Err(error) => {
                tracing::warn!(kind = error_kind(&error), "the update download failed");
                Err("The update could not be downloaded.".to_string())
            }
        };
        let _ = sender.send(UpdaterMessage::Downloaded(outcome));
    });
}

/// The state the updater task owns.
struct UpdaterTask {
    app: AppHandle,
    shutdown: ShutdownTrigger,
    /// Lets the jobs this task starts report back to it.
    sender: mpsc::UnboundedSender<UpdaterMessage>,
    machine: Machine,
    /// The release the check found.
    update: Option<Update>,
    /// The downloaded installer, once the download is done.
    bytes: Option<Vec<u8>>,
}

impl UpdaterTask {
    /// Handles one message and tells the page when the view changed.
    fn handle(&mut self, message: UpdaterMessage) {
        match message {
            UpdaterMessage::Status(reply) => {
                let _ = reply.send(self.machine.view().clone());
                return;
            }
            UpdaterMessage::Download(reply) => {
                let outcome = self.download();
                let changed = outcome.is_ok();
                let _ = reply.send(outcome);
                if !changed {
                    return;
                }
            }
            UpdaterMessage::Install(reply) => {
                let outcome = self.install();
                let changed = outcome.is_ok();
                let _ = reply.send(outcome);
                if !changed {
                    return;
                }
            }
            UpdaterMessage::Checked(result) => self.on_checked(result),
            UpdaterMessage::Progress { received, total } => {
                self.machine.on_progress(received, total);
            }
            UpdaterMessage::Downloaded(result) => self.on_downloaded(result),
        }
        self.emit();
    }

    /// Sends the current view to the page.
    fn emit(&self) {
        if let Err(error) = self.app.emit(UPDATE_EVENT, self.machine.view()) {
            tracing::warn!(%error, "could not send the update state to the page");
        }
    }

    fn on_checked(&mut self, result: Result<Option<Box<Update>>, String>) {
        match result {
            Ok(Some(update)) => {
                tracing::info!(version = %update.version, "an update is available");
                self.machine
                    .on_check(Ok(Some((update.version.clone(), update.body.clone()))));
                self.update = Some(*update);
            }
            Ok(None) => {
                tracing::info!("the app is up to date");
                self.machine.on_check(Ok(None));
            }
            Err(kind) => {
                tracing::info!(kind, "the update check did not finish");
                self.machine.on_check(Err(kind));
            }
        }
    }

    fn download(&mut self) -> Result<(), String> {
        self.machine.begin_download().map_err(|r| r.to_string())?;
        let Some(update) = self.update.clone() else {
            // The machine says Available only after a check found an update.
            self.machine
                .on_downloaded(Err("There is no update.".into()));
            return Err("There is no update to download.".into());
        };
        spawn_download(update, self.sender.clone());
        Ok(())
    }

    fn on_downloaded(&mut self, result: Result<Vec<u8>, String>) {
        match result {
            Ok(bytes) => {
                self.bytes = Some(bytes);
                self.machine.on_downloaded(Ok(()));
            }
            Err(message) => self.machine.on_downloaded(Err(message)),
        }
    }

    /// Asks the shutdown task to close the app and then run the installer.
    fn install(&mut self) -> Result<(), String> {
        self.machine.begin_install().map_err(|r| r.to_string())?;
        let (Some(update), Some(bytes)) = (self.update.take(), self.bytes.take()) else {
            self.machine.abort_install();
            return Err("The update is not ready to install.".into());
        };
        #[cfg(target_os = "linux")]
        let app: AppHandle = self.app.clone();
        let installer: Installer = Box::new(move || {
            update.install(bytes).map_err(|error| {
                tracing::error!(kind = error_kind(&error), "the update did not install");
                "The update did not install.".to_string()
            })?;
            // An AppImage is replaced in place; start the new one. Windows
            // starts it from the installer.
            #[cfg(target_os = "linux")]
            app.restart();
            #[cfg(not(target_os = "linux"))]
            Ok(())
        });
        if self.shutdown.request_install(installer) {
            Ok(())
        } else {
            // The app is already closing; the installer was dropped unused.
            self.machine.abort_install();
            Err("The app is already closing.".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A machine that found version 1.2.3.
    fn available(kind: InstallKind) -> Machine {
        let mut machine = Machine::new(kind);
        machine.on_check(Ok(Some(("1.2.3".into(), Some("Fixes".into())))));
        machine
    }

    #[test]
    fn check_none_stays_none() {
        let mut machine = Machine::new(InstallKind::InPlace);
        machine.on_check(Ok(None));
        assert_eq!(machine.view().state, UpdatePhase::None);
        assert_eq!(machine.view().version, None);
    }

    #[test]
    fn check_error_leaves_state_none() {
        let mut machine = Machine::new(InstallKind::InPlace);
        machine.on_check(Err("network".into()));
        assert_eq!(machine.view().state, UpdatePhase::None);
        assert_eq!(machine.view().message, None);
    }

    #[test]
    fn check_found_is_available_with_version_and_notes() {
        let machine = available(InstallKind::InPlace);
        assert_eq!(machine.view().state, UpdatePhase::Available);
        assert_eq!(machine.view().version.as_deref(), Some("1.2.3"));
        assert_eq!(machine.view().notes.as_deref(), Some("Fixes"));
    }

    #[test]
    fn download_refused_when_manual() {
        let mut machine = available(InstallKind::Manual);
        assert!(machine.begin_download().is_err());
        assert_eq!(machine.view().state, UpdatePhase::Available);
    }

    #[test]
    fn download_error_goes_failed_then_retry_allowed() {
        let mut machine = available(InstallKind::InPlace);
        machine.begin_download().unwrap();
        assert!(machine.begin_download().is_err(), "already downloading");
        machine.on_downloaded(Err("The update could not be downloaded.".into()));
        assert_eq!(machine.view().state, UpdatePhase::Failed);
        assert_eq!(
            machine.view().message.as_deref(),
            Some("The update could not be downloaded.")
        );
        machine.begin_download().unwrap();
        assert_eq!(machine.view().state, UpdatePhase::Downloading);
        assert_eq!(machine.view().message, None);
        assert_eq!(machine.view().received, 0);
    }

    #[test]
    fn progress_updates_received_and_total() {
        let mut machine = available(InstallKind::InPlace);
        machine.on_progress(10, Some(100));
        assert_eq!(machine.view().received, 0, "ignored before the download");
        machine.begin_download().unwrap();
        machine.on_progress(40, Some(100));
        assert_eq!(machine.view().received, 40);
        assert_eq!(machine.view().total, Some(100));
    }

    #[test]
    fn install_refused_unless_ready() {
        let mut machine = available(InstallKind::InPlace);
        assert!(machine.begin_install().is_err());
        machine.begin_download().unwrap();
        assert!(machine.begin_install().is_err());
        machine.on_downloaded(Err("x".into()));
        assert!(machine.begin_install().is_err());
        assert_eq!(machine.view().state, UpdatePhase::Failed);
    }

    #[test]
    fn ready_then_install_goes_installing() {
        let mut machine = available(InstallKind::InPlace);
        machine.begin_download().unwrap();
        machine.on_downloaded(Ok(()));
        assert_eq!(machine.view().state, UpdatePhase::Ready);
        machine.begin_install().unwrap();
        assert_eq!(machine.view().state, UpdatePhase::Installing);
        machine.abort_install();
        assert_eq!(machine.view().state, UpdatePhase::Ready);
    }

    #[test]
    fn install_kind_windows_and_appimage_are_in_place_else_manual() {
        assert_eq!(install_kind(true, None), InstallKind::InPlace);
        assert_eq!(
            install_kind(false, Some(OsStr::new("/a/App.AppImage"))),
            InstallKind::InPlace
        );
        assert_eq!(
            install_kind(false, Some(OsStr::new(""))),
            InstallKind::Manual
        );
        assert_eq!(install_kind(false, None), InstallKind::Manual);
    }

    #[test]
    fn a_release_build_ignores_the_endpoint_variable() {
        let variable = OsStr::new("https://example.test/latest.json");
        assert_eq!(check_plan(false, Some(variable)), CheckPlan::Configured);
        assert_eq!(check_plan(false, None), CheckPlan::Configured);
    }

    #[test]
    fn a_debug_build_checks_only_with_a_valid_variable() {
        assert_eq!(check_plan(true, None), CheckPlan::Skip);
        assert_eq!(
            check_plan(true, Some(OsStr::new("not a url"))),
            CheckPlan::Skip
        );
        let url = "https://example.test/latest.json";
        assert_eq!(
            check_plan(true, Some(OsStr::new(url))),
            CheckPlan::Override(Url::parse(url).unwrap())
        );
    }

    #[test]
    fn the_view_serializes_in_camel_case() {
        let view = available(InstallKind::InPlace).view().clone();
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(json["state"], "available");
        assert_eq!(json["kind"], "inPlace");
        assert_eq!(json["received"], 0);
    }
}
