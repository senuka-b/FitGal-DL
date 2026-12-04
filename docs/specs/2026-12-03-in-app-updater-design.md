# In-app updater (B16)

Date: 2026-12-03 · Branch: `feature/in-app-updater` (from `develop` at 66a518e) · Owner decisions: 2026-12-03 (chat).

## 1. Intent

Today a new FitGal-DL version means the owner (or any user) has to notice a release on GitHub, download it and install it by hand. The owner wants the app to notice a new release by itself at every start, offer it, and install it without losing anything: downloads in progress, the queue in `state.json`, the library in `library.json`.

The owner has real, large downloads in progress on external drives. Not losing or invalidating them is the overriding concern of this feature.

## 2. Owner decisions

- Use the Tauri updater plugin with signed releases. A minisign key pair signs every updater artifact. The private key and its password live in the GitHub secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. The public key goes in `tauri.conf.json`. The endpoint is `https://github.com/senuka-b/FitGal-DL/releases/latest/download/latest.json`.
- The app checks GitHub automatically, once at every start.
- When an update is found, the user is asked first. On yes, the update downloads with visible progress, then installs.
- The AppImage and the Windows NSIS and MSI builds update in place. deb and rpm installs get a "download it manually" prompt.
- Before installing, the app runs the normal shutdown (pause the queue and save `state.json`, save the library, close the browser) and waits for it to finish.
- **Active downloads (owner, 2026-12-03):** the update downloads alongside running game downloads. Only when it is ready to install does the app pause everything and restart.
- **State survives the update (owner, 2026-12-03):** after an update restart, every file that was running or queued when the user pressed **Restart now** starts again by itself. Files that were paused, done or failed stay as they were. A normal restart (no update) keeps today's rule: nothing starts by itself (FR-23).
- **Design (owner, 2026-12-03):** approach A. Rust owns the check, download and install (§5).
- v0.1.2 has no updater, so the first build with the updater is installed by hand.

## 3. Goals, non-goals, anti-goals

Goals
- At start, a release build learns whether a newer version is published, with no user action and nothing visible when there is none.
- One dialog shows the new version and its notes, offers **Update** and **Later**, and shows download progress and errors.
- Install happens only after the queue and library are saved, on every platform.
- After an in-place update the app comes back on the new version, with the same queue and library.

Non-goals
- Skipping one version for good, update channels (beta), delta updates, rollback.
- Updating deb or rpm installs in place.
- Checking again during a session (only at start), or a manual "check now" button.
- macOS.
- Changing the release version number. That happens at release time (v0.1.3), not in this feature.

Anti-goals
- Any path where the installer starts before `state.json` is saved. That is the one way this feature could hurt the owner's real downloads.
- Touching the app data folder (`~/.local/share/FitGal-DL`, `%LOCALAPPDATA%\FitGal-DL`) or any game folder during an update.
- A start-up that is slower or blocked by the check. An offline start must look like a normal start.
- The webview calling the updater plugin directly, or naming an update address.
- A schema change to `state.json`, `settings.json` or `library.json`. The only thing this feature writes is a short-lived resume note (§6.5), in its own file.

## 4. Facts (from the code and docs)

- `src-tauri/src/shutdown.rs`: `ShutdownTrigger::request()` sends `()` on an `mpsc::channel(1)`, so only the first request counts. The task spawned by `spawn_shutdown` runs `timeout(SHUTDOWN_CAP = 10 s, stop_all(queue, library, worker))`, which does `queue.shutdown()` (pause all, save `state.json`), then `library.shutdown()`, then awaits the resolver worker and closes the browser. After that it runs `bridge.abort(); app.exit(0)`. A `QueueError::SaveFailed` shows a blocking error dialog first.
- `main.rs` `handle_run_event` turns a window close and `ExitRequested { code: None }` into `shutdown.request()`. An exit with a code goes straight through. `tauri_plugin_single_instance` is the first plugin registered.
- The updater plugin's Rust API: `app.updater()?.check().await` returns `Option<Update>`. `Update` has `version`, `body` (the notes), `download(on_chunk, on_finish)` returning the bytes after verifying the signature, and `install(bytes)`. On Windows, `install` starts the NSIS or MSI installer (passive mode by default) and **exits the process**. On Linux it replaces the file at `$APPIMAGE`, and the app must restart itself.
- Data lives in `fitgal_core::store::app_data_dir()`, outside every install location. Installers only touch the install folder.
- `release.yml` uses `tauri-action@v0` with `releaseDraft: true` and no signing env, so it produces no `.sig` files and no `latest.json`. `releases/latest/download/latest.json` only resolves once a release is **published**.
- `tauri.conf.json` has `bundle.targets: "all"` (NSIS, MSI, AppImage, deb, rpm), no `createUpdaterArtifacts` and no `plugins` block. Its CSP allows only IPC for `connect-src`, which is fine because the webview never fetches.
- Adding a command means three edits that must agree: `build.rs` `COMMANDS`, `generate_handler!` in `main.rs`, and `capabilities/default.json`.
- UI building blocks: `Modal.svelte` (native `<dialog>`), `RemoveDialog.svelte` as the confirm-dialog model, `ProgressBar.svelte` (segments, `size="thick"`), and `Header.svelte` `.right` for a small indicator. Events go out through `AppHandle::emit` and are received with `listen()`.
- Requirements conflict: line 35 lists auto-update as a non-goal. FR-2a, NFR-7 and FR-58 ("nothing is fetched in the background") do not allow a start-up request to GitHub.

## 5. Approaches

- **A. Rust owns it (chosen).** Setup starts the check. A Rust updater task holds the found update and the downloaded bytes, sends progress to the webview as events, and hands the install to the shutdown task, which installs only after `stop_all` has finished. The webview only calls our own commands. Trade-off: more Rust code, but "save, then install" lives in one place, next to the existing shutdown.
- **B. The webview drives the plugin** (`check()`, `downloadAndInstall()` from `@tauri-apps/plugin-updater`), calling a "shutdown and wait" command first. Less Rust, but the order rests on the webview getting two calls right. Any gap lets the Windows installer kill the app before the save. Rejected for that reason.
- **C. A home-made updater without the plugin.** This would reimplement signature checks and the Windows installer handoff for no gain. Dropped.

## 6. Design

### 6.1 Requirements changes (in the same branch, before code)

- Line 35: remove "auto-update" from the non-goals.
- §11.1: add **B16 — In-app updater (owner, 2026-12-03)**, marked specified, pointing to this spec.
- FR-2a: add an **Updates (B16)** bullet. Once per start, a release build fetches the one fixed address `https://github.com/senuka-b/FitGal-DL/releases/latest/download/latest.json`, over `https` only. The update file named in it is downloaded only after the user presses **Update**, and it is installed only if its minisign signature verifies against the public key built into the app. The webview never names an address.
- NFR-7: add the exception "one update check to GitHub at start (B16), and the update download after the user presses Update". Logs carry the version, never a URL with a query.
- FR-58: its "nothing is fetched in the background" stays scoped to browsing. Add "(the B16 update check is the one start-up request)" so the two do not read as a conflict.
- FR-23: add the one exception "after an update restart (B16), files that were running or queued at the moment of the update start again; see FR-71". Also update the `status_after_restart` doc comment, which quotes FR-23.
- New **FR-71 In-app update (B16)** summarising §6.3 to §6.6.

### 6.2 Build and release

- `src-tauri/Cargo.toml`: add `tauri-plugin-updater` as a desktop-only dependency. Do not add `tauri-plugin-process`; `AppHandle::restart()` is enough. This new crate needs a justification line for the guide backlog.
- `tauri.conf.json`:
  - `bundle.createUpdaterArtifacts` stays **off** in the committed config, so local builds and CI work without the private key. `release.yml` turns it on for release builds only, by passing `--config '{"bundle":{"createUpdaterArtifacts":true}}'` through tauri-action's `args`.
  - `plugins.updater`: `pubkey` (the owner's public key, as text), `endpoints: [the latest.json URL]`, `windows.installMode: "passive"`.
- `capabilities/default.json`: add no `updater:*` permission. The webview never calls the plugin (anti-goal); it only gets the three new app commands (§6.4).
- `release.yml`: pass `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` from secrets to `tauri-action`, and keep `uploadUpdaterJson` on (its default). Releases stay drafts. The updater sees a release only after the owner publishes it, and that publish step is the release gate.
- `releaseBody` becomes the notes shown in the dialog. Replace "Release notes follow." with something the owner edits per release. The owner edits the draft's notes before publishing, and tauri-action writes `latest.json` from the body given at build time, so the plan must state which text ends up in the dialog.
- Key (done 2026-12-03): the key pair is at `~/.tauri/fitgal-dl.key` (private, mode 600), `~/.tauri/fitgal-dl.key.pub` (public, goes into `tauri.conf.json`) and `~/.tauri/fitgal-dl.key.password`. The secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` are set on the repo. The owner keeps an offline backup; losing the key means no more updates for installed copies.

### 6.3 Check at start

- Release builds only (`cfg(not(debug_assertions))`), so `pnpm tauri dev` never offers to replace itself. For testing, a debug-only environment variable `FITGAL_UPDATE_ENDPOINT` overrides the endpoint and enables the check in debug builds. It is read once at start. This is my call.
- The check runs on its own task after setup, never blocking it. Network errors, a missing `latest.json` and a bad response are logged at `info` and change nothing visible.
- An update is offered only when the remote version is newer than the running one. The plugin's semver comparison decides this.
- Install kind, decided once at start:
  - Windows: `InPlace`. The plugin picks NSIS or MSI to match the running install.
  - Linux with `$APPIMAGE` set: `InPlace`.
  - Linux otherwise (deb, rpm, a bare binary): `Manual`. The dialog links to `https://github.com/senuka-b/FitGal-DL/releases/latest`, opened with the opener plugin, which the app already has.

### 6.4 Updater task and commands

There is one updater task, in a new `src-tauri/src/updater.rs`. It follows the project's ownership rule: one task owns the state behind an mpsc channel, with no shared `Mutex`. Its state machine:

```
Idle → Checking → (none: Idle) | Available{version, notes, kind}
Available → Downloading{received, total?} → Ready{bytes} | Failed{message}
Failed → Downloading   (Retry)
Ready → Installing      (hand-off to shutdown, §6.5)
```

- The plugin sits behind a small trait (for example `UpdateSource`: check, download with a progress callback) so the state machine is unit-tested with a fake, as `LinkResolver` and `HttpFetcher` are.
- Commands (each needs the three wiring edits):
  - `update_status() -> UpdateView` returns the current state. The webview calls it on mount, because the check may finish before the listener is attached.
  - `download_update()` is valid only in `Available` or `Failed` with `InPlace`, and is a no-op otherwise.
  - `install_update()` is valid only in `Ready`; it starts §6.5.
- Event `update-event` carries the same `UpdateView` on every change. Progress events are throttled to at most about 4 per second.
- `UpdateView` (serde, camelCase): `state` (`none | available | downloading | ready | failed | installing`), `version`, `notes`, `kind` (`inPlace | manual`), `received`, `total` (optional), and `message`.
- The downloaded bytes stay in memory in the updater task (an AppImage or installer is tens of MB). They are never written into the data folder.
- Game downloads are not paused or slowed by the update download. The two run alongside each other.

### 6.5 Install hand-off (the critical path)

- The shutdown channel's message changes from `()` to an enum, for example `ShutdownThen::Exit | ShutdownThen::InstallUpdate(PendingUpdate)`, where `PendingUpdate` holds the plugin's `Update` and the bytes. `request()` keeps its meaning (`Exit`). A new `request_install(..)` sends the other variant. The first request still wins. If a window close got there first, the app just exits, and the update is offered again at the next start.
- The shutdown task runs `stop_all` exactly as today, under the same 10 s cap. Then:
  - `Exit`: `bridge.abort(); app.exit(0)` as today.
  - `InstallUpdate`:
    - **If the queue reported `SaveFailed`, do not install.** Show the existing save-failed dialog, then exit as `Exit` does. A failed save means the on-disk state may be stale, and the owner must see that before anything replaces the app.
    - Otherwise call `update.install(bytes)`. On Windows this starts the installer and the process ends. On Linux, after `install` returns, call `app.restart()`.
    - If `install` returns an error, log it, show one blocking dialog ("The update could not be installed. FitGal-DL will close; start it again to keep using the current version."), then exit. The queue is already stopped, so continuing the session is not an option.
    - If `stop_all` times out, behave as the save-failed case and do not install. The cap ran out, so it is not known whether the save finished.

**Resume note (state survives the update).**
- With `InstallUpdate`, the queue's shutdown also reports which files were running or queued just before it paused them. This uses the same predicate as `status_after_restart`: active, `Queued` or `WaitingForSchedule`. The capture happens inside the queue manager in the same command that pauses and saves, so no file can change state between the capture and the pause. The `Exit` path is unchanged.
- After a successful save, and before `install`, the shutdown task writes `<app data>/update-resume.json` atomically (temp file plus rename, the same helper `state.json` uses), containing `{ "written_at": <unix seconds>, "files": [<FileId>, …] }`. It is written only when the list is non-empty.
- If writing the note fails, log it and install anyway. The files then come back paused, which is today's behaviour and loses nothing. This is my call.
- At start, after the queue is loaded and before the window shows, setup reads the note and **deletes it whatever its content** (so it acts once). If `written_at` is less than 1 hour old, it asks the queue to start each listed file that still exists and is `Paused`, using the normal `start` path. That path respects `max_concurrent`, and in a scheduled game the file is already `WaitingForSchedule` and is left alone. An older note, an unreadable note or an unknown id is ignored with a log line.
- The 1-hour limit covers a failed install. In that case the old version starts later and should not surprise the user with downloads starting days later. This is my call.
- The note is not part of `state.json`, and it is read by whichever version starts next. That version is the new one after an update, or the old one if the install failed, and both behave the same.
- Single instance: after a Linux `app.restart()`, the new process must not be refused as a second instance. The plan must verify this with the real AppImage (§7). If it fails, the fix is in the restart path, not by removing single-instance.

### 6.6 UI

- `UpdateDialog.svelte`, built on `Modal`, mounted in `App.svelte` next to the other dialogs.
  - **Available, InPlace**: the title `Update to v<version>`, the notes as plain text (scrollable, never rendered as HTML), and the buttons **Later** (secondary, autofocus) and **Update**.
  - **Available, Manual**: the same, with the note `This install can't update itself.` and the buttons **Later** and **Open download page**.
  - **Downloading**: a thick `ProgressBar`, received / total in tabular numbers, and **Hide** (the download continues; the header mark shows progress).
  - **Failed**: `role="alert"` with the message, and the buttons **Retry** and **Later**.
  - **Ready**: `Restart to update`. If downloads are running or queued: `N downloads will pause and continue after the restart.` The count comes from the queue state the webview already has. Buttons: **Later** and **Restart now**. **Later** keeps the bytes for the session, so pressing the header mark and then **Restart now** works without downloading again.
  - **Installing**: the dialog shows `Saving and restarting…` with no buttons, and Esc does nothing.
- The dialog opens by itself once per start, when the state first becomes `available`. **Later** closes it and nothing is stored.
- Header mark: an **UPDATE** button in `Header.svelte` `.right`, shown while the state is anything other than `none`. During `downloading` it shows a percentage. It reopens the dialog. It uses the accent and status tokens and no new hue; amber stays reserved for "waiting for you".
- Run the impeccable skill on the dialog and the header mark before committing.

## 7. Verification

- Unit tests (Rust):
  - The state machine moves through every transition, with a fake source: none, available, progress, failed then retry, ready.
  - `download_update` and `install_update` are refused in the wrong states.
  - The shutdown task with `InstallUpdate` calls the installer only after `stop_all` returned `Ok`, never after `SaveFailed` or a timeout. The installer sits behind a trait or closure so this is testable with the existing fake browser setup in `shutdown.rs` tests.
  - Install-kind selection is a pure function of OS and `$APPIMAGE` (as its value is passed in).
  - Resume note: a queue shutdown-for-update reports exactly the running, queued and waiting files, never paused, done or failed ones. Reading a fresh note starts those files and deletes the note. An old note (over 1 hour), a corrupt note and an unknown id start nothing, and the note is still deleted. A scheduled game's file is not started outside its window.
- Frontend: a `pnpm test` unit test for the dialog's state-to-view mapping, including the "N downloads will pause" count.
- End-to-end on Linux, local only, needing no owner permission because it is not a host download and is far under 100 MB:
  - Build a signed AppImage at a test version (for example `0.1.3-test.1`) with a throwaway key, and a second one at a higher version.
  - Serve its `latest.json` and AppImage from `localhost`, and run the lower one with `FITGAL_UPDATE_ENDPOINT` pointing there. Both test AppImages are built with `pnpm tauri build --debug`, so `debug_assertions` is on and the variable is honoured. A normal release build can never be redirected.
  - Run the server and both apps inside a network namespace that has only loopback (`unshare -rn` with `lo` up). Then no request can reach `fuckingfast.co` or GitHub, even when a test file starts.
  - Use a copy of the data folder (`XDG_DATA_HOME` pointed at a temporary directory), **never** the owner's real `~/.local/share/FitGal-DL`.
  - Check: the dialog appears, progress moves, Restart saves state (a file mtime or a log line), the AppImage is replaced, the app comes back at the new version, and the single-instance plugin does not refuse it.
  - Resume check: the temporary `state.json` holds one game with two files that point at dummy `fuckingfast.co` links. Before the update, start one and leave the other paused. Offline, the started file sits in `Resolving` or goes to `Failed`; if it fails before Restart, the plan uses `max_concurrent = 1` with a third file so that one is `Queued`. After the restart, the file that was running or queued must be started again, and the paused one must still be `Paused`. Check `update-resume.json` too: it is written before install and gone after start.
- Windows: verified by the owner on the first signed release after v0.1.2, installed by hand. That is the moment NSIS passive install is exercised.

## 8. Left to the builder

- Exact module split inside `updater.rs` and the trait shape.
- Throttle mechanics for progress events.
- Dialog copy beyond the lines quoted above, and the CSS, within the UI rules.
