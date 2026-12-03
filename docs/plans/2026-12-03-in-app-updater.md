# In-app updater (B16) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** At every start a release build checks GitHub for a newer signed release, offers it in a dialog, downloads it alongside game downloads, and installs it only after the queue and library are saved. Files that were running or queued start again after the update restart.

**Architecture:** Rust owns everything. A new updater task in `src-tauri/src/updater.rs` holds a pure state machine and talks to `tauri-plugin-updater`. Install is handed to the existing shutdown task as a boxed closure, and that task runs it only after `stop_all` has saved. The queue's shutdown reports the files it interrupted. `fitgal_core::store::resume_note` writes them to `update-resume.json`, and setup reads the note back once at the next start.

**Tech Stack:** Rust (tokio, serde, thiserror, tracing), Tauri 2 + `tauri-plugin-updater` 2, Svelte 5 + TS, vitest.

**Spec:** `docs/specs/2026-12-03-in-app-updater-design.md`

## Global Constraints

- Endpoint: `https://github.com/senuka-b/FitGal-DL/releases/latest/download/latest.json`. Manual-download page: `https://github.com/senuka-b/FitGal-DL/releases/latest`.
- Public key (text for `plugins.updater.pubkey`): `dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEE3NTIwQjhFRkE0M0IyNEUKUldST3NrUDZqZ3RTcDZRMmRsdFo4a1JvNi9TY1p3Q29jNlZCUmR3amRpL0dhcmxYekhQRXVtVHcK`.
- The check runs only when `cfg(not(debug_assertions))`, or in debug builds when `FITGAL_UPDATE_ENDPOINT` is set (and then it uses that endpoint). A release build can never be redirected.
- No schema change to `state.json`, `settings.json` or `library.json`. The only new file is `<app data>/update-resume.json`.
- The resume note is honoured only if it is under 3600 s old, and it is deleted on every read.
- The installer never runs after `QueueError::SaveFailed` or a shutdown timeout.
- The webview gets no `updater:*` permission. It gets only the commands `update_status`, `download_update` and `install_update`, and each one needs the three wiring edits: `build.rs` `COMMANDS`, `generate_handler!` in `main.rs`, and `capabilities/default.json`.
- Owner data is off limits. Never run the app against `~/.local/share/FitGal-DL`. The end-to-end run uses `XDG_DATA_HOME=<tmp>` inside a loopback-only network namespace.
- Repo rules: `//!` doc on every new module and `///` on public items; no `unwrap`/`expect` outside tests and startup; `thiserror`, `tracing`. Before every commit run `cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`, plus `pnpm check && pnpm test`. After every commit append one line to `.superpowers/guide-backlog.md` (date · commit · files/symbols · what to teach · guide section). Never commit agent files. Never name the private reference.
- Disk: if a build fails with ENOSPC, use `CARGO_INCREMENTAL=0` or `cargo clean -p fitgal-dl`.

## Review Focus

1. **A window close racing Restart now.** Whichever request comes first wins. If the close won, the app exits with no install and no note. Covered by a Task 3 test: `first_request_wins_exit_then_install`.
2. **A paused file must never auto-start after an update**, and a file in a scheduled game must not be started by the note (the scheduled-game path already brings it back). Covered by Task 2 tests (`shutdown_reports_only_unscheduled_running_or_queued`) and the Task 3 startup test (`resume_starts_only_paused_listed_files`).
3. **An offline start.** The check fails, the state stays `none`, no dialog or header mark appears, and start-up is not delayed. Covered by the Task 4 test `check_error_leaves_state_none`.
4. **A failed or corrupt update download** (signature mismatch, network drop) goes to `failed` with a message, Retry works, and nothing installs. Covered by the Task 4 tests `download_error_goes_failed_then_retry_allowed` and `install_refused_unless_ready`.
5. **A resume note left by a failed install** and read days later starts nothing. Covered by the Task 2 test `take_ignores_stale_note_and_deletes_it`.

---

### Task 1: Requirements amendments

**Files:**
- Modify: `docs/requirements/2026-11-21-fitgal-dl-requirements.md`, at line 35 (non-goals), FR-2a (lines 114-122), FR-23 (§5.4), FR-58 (line 239), NFR-7 (line 273), §5 (new FR-71 after FR-70), and §11.1 (new B16 before line 438).

- [ ] **Step 1:** Apply each change listed in spec §6.1, with the exact meaning given there. FR-71 summarises spec §6.3 to §6.6, including the resume rule, the 1-hour limit, deb/rpm going manual, and no install after a failed save.
- [ ] **Step 2:** Check with `grep -n "auto-update" docs/requirements/2026-11-21-fitgal-dl-requirements.md`. Expected: line 35 no longer lists it; only B16 or FR-71 mention updates.
- [ ] **Step 3:** Commit `docs: requirements for the in-app updater (B16)`, together with the spec and this plan.

### Task 2: Queue reports interrupted files; resume note store

**Review:** per-task — persisted format

**Files:**
- Modify: `crates/fitgal-core/src/queue/api.rs:193-195,637-643` (the `Shutdown` command and `QueueHandle::shutdown`).
- Modify: `crates/fitgal-core/src/queue/manager.rs:1057-1091` (`begin_shutdown`, `finish_shutdown`, and the `shutdown_replies` field type).
- Create: `crates/fitgal-core/src/store/resume_note.rs`. Modify `store/mod.rs` to add `pub mod resume_note;`.
- Test: in-module `#[cfg(test)]` in `resume_note.rs`, and the manager's existing test module (or a sibling `manager/shutdown_tests.rs` if that is the pattern there).

**Interfaces:**
- Produces: `QueueHandle::shutdown(&self) -> Result<Vec<FileId>, QueueError>`. The vector holds the files of **unscheduled** games whose status was active (`FileStatus::is_active()`) or `Queued` at the moment `begin_shutdown` ran, captured before they were paused. The capture is done once, by the first `Shutdown`, and every reply gets the same vector.
- Produces: `resume_note::RESUME_FILE: &str = "update-resume.json"`, `pub const MAX_AGE_SECS: u64 = 3600`, `pub fn save_resume_note(dir: &Path, files: &[FileId], now_secs: u64) -> Result<(), StoreError>` (uses `write_atomic`; writes nothing and returns Ok when `files` is empty), and `pub fn take_resume_note(dir: &Path, now_secs: u64) -> Vec<FileId>` (reads, always removes the file, and returns empty on a missing, corrupt or stale note, logging each case at `info`/`warn`). The JSON is `{"written_at": u64, "files": [FileId…]}`, with `FileId` using its existing serde form.

- [ ] **Step 1: Failing tests (queue):** `shutdown_reports_only_unscheduled_running_or_queued` builds a queue with an unscheduled game holding files in each of Downloading, Queued, Paused, Done and Failed, plus a scheduled game with a Queued file. It asserts `shutdown()` returns exactly {Downloading id, Queued id} from the unscheduled game. Update every existing call site of `shutdown()` to the new return type. Use LSP references; the known callers are `src-tauri/src/shutdown.rs` `stop_with` and the core tests.
- [ ] **Step 2: Failing tests (note):** these go in `resume_note.rs`:
  - `save_then_take_returns_files_and_deletes_note`.
  - `take_ignores_stale_note_and_deletes_it` (written_at = now − 3601).
  - `take_ignores_corrupt_note_and_deletes_it`.
  - `take_without_note_returns_empty`.
  - `save_with_no_files_writes_nothing`.
- [ ] **Step 3:** Run `cd src-tauri && cargo test -p fitgal-core resume_note shutdown_reports`. Expected: FAIL (does not compile).
- [ ] **Step 4:** Implement. In `begin_shutdown`, collect ids from `self.file_ids(Target::All)` where the game is not scheduled and the status is active or `Queued`, **before** the pause loop, and store them in a new field `interrupted: Vec<FileId>`. `finish_shutdown` sends `result.map(|()| self.interrupted.clone())`.
- [ ] **Step 5:** Run the same tests, then `cargo test --workspace`. Expected: PASS.
- [ ] **Step 6:** Run the checks, commit `feat(core): queue shutdown reports interrupted files; update resume note`, and add a backlog line.

### Task 3: Shutdown hand-off to install; resume at start

**Review:** per-task — concurrency

**Files:**
- Modify: `src-tauri/src/shutdown.rs` (whole module).
- Modify: `src-tauri/src/setup.rs:87-103`.
- Test: `shutdown.rs` tests module (it already has a fake browser), and `setup.rs` tests.

**Interfaces:**
- Consumes: Task 2's `QueueHandle::shutdown() -> Result<Vec<FileId>, QueueError>`, `save_resume_note` and `take_resume_note`.
- Produces:
  - `pub type Installer = Box<dyn FnOnce() -> Result<(), String> + Send>`. It installs and, where needed, restarts; it returns only on failure or on Windows (where the process is ending anyway).
  - `pub enum ShutdownThen { Exit, InstallUpdate(Installer) }`.
  - `ShutdownTrigger::request(&self)` is unchanged in meaning (sends `Exit`).
  - `ShutdownTrigger::request_install(&self, installer: Installer) -> bool` returns false if a shutdown was already requested.
  - `stop_all(..) -> Result<Vec<FileId>, QueueError>`.
  - A pure decision function `fn after_stop(wants_install: bool, stop: &StopOutcome) -> AfterStop`, where `enum StopOutcome { Saved(Vec<FileId>), SaveFailed, OtherError, TimedOut }` and `enum AfterStop { Exit, WarnSaveThenExit, WriteNoteAndInstall }`.
  - In `setup.rs`: `async fn resume_after_update(queue: &QueueHandle, files: Vec<FileId>)`. It takes one `snapshot()`, then calls `queue.start(Target::File(id))` for each listed id whose current status is `FileStatus::Paused`. Errors are logged.

- [ ] **Step 1: Failing tests:**
  - `after_stop_installs_only_after_a_clean_save`: `(true, Saved)` gives `WriteNoteAndInstall`; `(true, SaveFailed)` gives `WarnSaveThenExit`; `(true, TimedOut)` gives `Exit`; `(true, OtherError)` gives `Exit`; `(false, Saved)` gives `Exit`; `(false, SaveFailed)` gives `WarnSaveThenExit`. That last case keeps today's behaviour.
  - `first_request_wins_exit_then_install`: after `request()`, `request_install(..)` returns false and the receiver yields `Exit` once.
  - `resume_starts_only_paused_listed_files`: this uses a real queue, as the core tests build one, through `fitgal_core` test support if exposed; otherwise put the function's filtering in a pure `fn files_to_resume(snapshot: &QueueSnapshot, listed: &[FileId]) -> Vec<FileId>` and test that. Listed = {paused A, done B, unknown C, waiting-for-schedule D}; the result is {A}.
- [ ] **Step 2:** Run `cargo test -p fitgal-dl shutdown after_stop resume`. Expected: FAIL.
- [ ] **Step 3: Implement the shutdown task.** The channel becomes `mpsc::Sender<ShutdownThen>`. Map the `timeout(SHUTDOWN_CAP, stop_all(..))` result to a `StopOutcome`, then act on `after_stop`:
  - `WriteNoteAndInstall`: `spawn_blocking(save_resume_note(&data_dir, &files, now))`; log a failure and carry on. Then `bridge.abort()` and run the installer in `spawn_blocking`. On `Err(msg)`, log it, show a blocking dialog with the exact text `The update could not be installed. FitGal-DL will close; start it again to keep using the current version.`, then `app.exit(0)`.
  - Other outcomes: as today.
  - `spawn_shutdown` gains a `data_dir: PathBuf` parameter.
- [ ] **Step 4: Implement the resume at start.** In `setup.rs`, right after `start_core` succeeds, call `take_resume_note(&data_dir, now)`; do it **before** `data_dir` is moved into `spawn_settings_owner` (clone it). If the list is non-empty, `tauri::async_runtime::spawn(resume_after_update(core.queue.clone(), files))`.
- [ ] **Step 5:** Run the tests, then the full checks. Expected: PASS.
- [ ] **Step 6:** Commit `feat: shutdown installs an update only after a clean save; resume interrupted files`, and add a backlog line.

### Task 4: Updater plugin, state machine, task and commands

**Review:** per-task — security

**Files:**
- Modify: `src-tauri/Cargo.toml` to add `tauri-plugin-updater = "2"` under `[target.'cfg(not(any(target_os = "android", target_os = "ios")))'.dependencies]`.
- Modify: `src-tauri/tauri.conf.json` to add `"plugins": {"updater": {"pubkey": <Global Constraints>, "endpoints": [<endpoint>], "windows": {"installMode": "passive"}}}`. Do **not** set `createUpdaterArtifacts` here.
- Create: `src-tauri/src/updater.rs` (`//!` doc).
- Modify: `src-tauri/src/main.rs` (`mod updater;`, plugin registration `.plugin(tauri_plugin_updater::Builder::new().build())` after `clipboard_manager`, and 3 commands in `generate_handler!`), `src-tauri/build.rs` `COMMANDS`, `src-tauri/capabilities/default.json` (`allow-update-status`, `allow-download-update`, `allow-install-update`), `src-tauri/src/state.rs` (`pub updater: UpdaterHandle`), `src-tauri/src/setup.rs` (spawn after the shutdown trigger), and `src-tauri/src/commands.rs`.

**Interfaces:**
- Consumes: Task 3's `ShutdownTrigger::request_install(Installer) -> bool`.
- Produces:
  - `#[derive(Serialize, Clone, Debug, PartialEq)] #[serde(rename_all = "camelCase")] pub struct UpdateView { state: UpdatePhase, version: Option<String>, notes: Option<String>, kind: InstallKind, received: u64, total: Option<u64>, message: Option<String> }`.
  - `#[serde(rename_all = "camelCase")] pub enum UpdatePhase { None, Available, Downloading, Ready, Failed, Installing }`.
  - `pub enum InstallKind { InPlace, Manual }` (camelCase).
  - Event name `"update-event"`, with payload `UpdateView`.
  - Commands: `update_status() -> UpdateView`, `download_update() -> Result<(), String>` and `install_update() -> Result<(), String>`, each returning `Err` with a short message when the state refuses.
  - `pub fn install_kind(windows: bool, appimage_env: Option<&OsStr>) -> InstallKind`. Windows gives InPlace; a non-empty `APPIMAGE` gives InPlace; anything else gives Manual.
  - A pure `struct Machine` with `view()`, `on_check(Result<Option<(version, notes)>, String>)`, `begin_download() -> Result<(), Refused>` (allowed only from Available or Failed, and only with InPlace), `on_progress(received, total)`, `on_downloaded(Result<(), String>)`, and `begin_install() -> Result<(), Refused>` (only from Ready). The task keeps the plugin `Update` and the `Vec<u8>` beside the machine. The machine holds no bytes.

- [ ] **Step 1: Failing tests** (in `updater.rs`):
  - `check_none_stays_none` and `check_error_leaves_state_none`.
  - `check_found_is_available_with_version_and_notes`.
  - `download_refused_when_manual`.
  - `download_error_goes_failed_then_retry_allowed`.
  - `progress_updates_received_and_total`.
  - `install_refused_unless_ready`.
  - `ready_then_install_goes_installing`.
  - `install_kind_windows_and_appimage_are_in_place_else_manual`.
- [ ] **Step 2:** Run `cargo test -p fitgal-dl updater`. Expected: FAIL.
- [ ] **Step 3: Implement the machine and `install_kind`.**
- [ ] **Step 4: Implement the task.** Use an mpsc of `enum UpdaterCommand { Status(oneshot), Download, Install(oneshot) }` plus internal progress messages. The task owns the `Machine`, `Option<Update>` and `Option<Vec<u8>>`, and emits `update-event` on every change. Progress is emitted at most every 250 ms, plus the final value.
  - **Check:** build `app.updater_builder()`. When `debug_assertions` is on, a check runs only if `FITGAL_UPDATE_ENDPOINT` is set, and then `.endpoints(vec![url])` uses it. Otherwise call `.build()?.check()`. A failure goes to `on_check(Err)` and is logged at `info` with the error only.
  - **Download:** spawn `update.download(on_chunk, on_finish)`; chunks are summed and sent as progress messages to the task.
  - **Install:** build `Installer = Box::new(move || { update.install(bytes).map_err(..)?; #[cfg(target_os = "linux")] app.restart(); Ok(()) })`. Call `shutdown.request_install(installer)`. If it returns false, leave the state unchanged and return `Err("The app is already closing.")`.
- [ ] **Step 5: Wire it up.** Add the three commands (all three wiring places), `UpdaterHandle` in `AppState`, and the spawn in setup.
- [ ] **Step 6:** Run the tests and the full checks. Run `pnpm tauri dev` once without the variable, and check the log shows no update request.
- [ ] **Step 7:** Commit `feat: in-app updater backend (check at start, download, install via shutdown)`. Add a backlog line that includes the crate justification for `tauri-plugin-updater`.

### Task 5: Update dialog and header mark

**Files:**
- Modify: `src/lib/api.ts` (`updateStatus()`, `downloadUpdate()`, `installUpdate()`, the `UpdateView` type mirroring Task 4, and `onUpdateEvent(cb)` using `listen("update-event")`, following the existing listener pattern).
- Create: `src/lib/update.ts`, a pure function `updateDialogView(view: UpdateView, activeOrQueued: number)` returning `{ title, body, note?, primary?, secondary?, progress? }`.
- Create: `src/lib/components/UpdateDialog.svelte`, built on `Modal`, modelled on `RemoveDialog.svelte`.
- Modify: `src/lib/components/Header.svelte` (an **UPDATE** button in `.right`, showing `UPDATE 42%` while downloading).
- Modify: `src/App.svelte` (mount the dialog next to the other dialogs; on mount, call `updateStatus()` and subscribe; auto-open once when the state first becomes `available`; count files in the queue snapshot whose status is active or queued).
- Test: `src/lib/update.test.ts`.

**Interfaces:**
- Consumes: Task 4's commands and event.

- [ ] **Step 1: Failing tests** (`update.test.ts`), with the copy fixed by spec §6.6:
  - available + inPlace gives title `Update to v0.1.3`, primary `Update`, secondary `Later`.
  - available + manual gives the note `This install can't update itself.` and primary `Open download page`.
  - ready with 3 gives the note `3 downloads will pause and continue after the restart.` and primary `Restart now`.
  - ready with 0 gives no note.
  - ready with 1 gives `1 download will pause and continue after the restart.`
  - installing gives body `Saving and restarting…` and no buttons.
  - failed gives the message and primary `Retry`.
- [ ] **Step 2:** Run `pnpm test update`. Expected: FAIL.
- [ ] **Step 3: Implement `update.ts` and the components.** Show the notes as text (`white-space: pre-wrap`, scrollable, never `{@html}`). Esc is ignored while installing. **Open download page** uses the existing opener path with the Global Constraints URL. Use a thick `ProgressBar` with one `downloading` segment and tabular numbers. Use no new colour.
- [ ] **Step 4:** Run `pnpm check && pnpm test`. Expected: PASS.
- [ ] **Step 5:** Run the impeccable skill (critique/audit) on the dialog and the header mark, and fix its findings.
- [ ] **Step 6:** Commit `feat(ui): update dialog and header mark`, and add a backlog line.

### Task 6: Release workflow signs and publishes `latest.json`

**Files:**
- Modify: `.github/workflows/release.yml:46-55`.

- [ ] **Step 1:** Add `TAURI_SIGNING_PRIVATE_KEY: ${{ secrets.TAURI_SIGNING_PRIVATE_KEY }}` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD: ${{ secrets.TAURI_SIGNING_PRIVATE_KEY_PASSWORD }}` to `env`. Add `args: --config '{"bundle":{"createUpdaterArtifacts":true}}'` and `includeUpdaterJson: true` to `with`.
- [ ] **Step 2:** Change `releaseBody` to `See the release page for what changed.`. tauri-action writes `latest.json` at build time, so this text is what the dialog shows. Add a comment in the workflow saying so. Editing the draft's notes later changes only the release page, not the dialog.
- [ ] **Step 3:** Validate the YAML: `pnpm dlx yaml-lint .github/workflows/release.yml`, or `python -c "import yaml,sys;yaml.safe_load(open(sys.argv[1]))"` on the file. Expected: no error.
- [ ] **Step 4:** Commit `ci: sign releases and upload latest.json for the updater`, and add a backlog line.

### Task 7: End-to-end update on Linux (local, offline)

**Files:**
- Create (throwaway, not committed): `/tmp/fgupd/` holding a throwaway key, two AppImages, `latest.json`, and the data folder.

- [ ] **Step 1:** Generate a throwaway key: `pnpm tauri signer generate -w /tmp/fgupd/test.key -p test --ci`. Build version A = `0.1.3-test.1` and version B = `0.1.3-test.2` with `pnpm tauri build --debug --bundles appimage --config '{"version":"<v>","bundle":{"createUpdaterArtifacts":true},"plugins":{"updater":{"pubkey":"<test pub>"}}}'`, using `TAURI_SIGNING_PRIVATE_KEY=/tmp/fgupd/test.key TAURI_SIGNING_PRIVATE_KEY_PASSWORD=test`. Copy each AppImage and its `.sig` out between builds.
- [ ] **Step 2:** Write `/tmp/fgupd/srv/latest.json` with `version: "0.1.3-test.2"`, `notes`, and `platforms.linux-x86_64.{url: "http://127.0.0.1:8765/B.AppImage", signature: <B.sig contents>}`. Plain http is allowed only because the build is a debug build; if the plugin refuses it, add `dangerousInsecureTransportProtocol` to the **test config override only**.
- [ ] **Step 3:** Seed `/tmp/fgupd/data/FitGal-DL/state.json` with one game holding three files with dummy `https://fuckingfast.co/…` links, and settings with `max_concurrent = 1`.
- [ ] **Step 4:** Inside `unshare -rn sh -c 'ip link set lo up; python -m http.server 8765 -d /tmp/fgupd/srv & XDG_DATA_HOME=/tmp/fgupd/data FITGAL_UPDATE_ENDPOINT=http://127.0.0.1:8765/latest.json APPIMAGE_EXTRACT_AND_RUN=1 /tmp/fgupd/A.AppImage'`:
  - Start files 1 and 2 (1 resolving or failing offline, 2 queued) and leave 3 paused.
  - Press Update, watch the progress, then press Restart now.
- [ ] **Step 5:** Check:
  - The log shows the shutdown saved before the install.
  - `update-resume.json` existed (log line) and is gone after the start.
  - The app comes back reporting `0.1.3-test.2` (log `starting` line or the About text) and is not refused by single-instance.
  - Files 1 and 2 are started again (or 1 has failed again offline) and file 3 is still `Paused`.
  - The owner's `~/.local/share/FitGal-DL/state.json` mtime is unchanged.
- [ ] **Step 6:** If single-instance refuses the restarted process, fix the restart path (for example, exit before the relaunch) and repeat. Record the result in the guide backlog. Delete `/tmp/fgupd`.
