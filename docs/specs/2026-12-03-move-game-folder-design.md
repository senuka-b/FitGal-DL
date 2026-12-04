# Move a game's folder (B17)

Date: 2026-12-03 · Branch: `feature/move-game-folder` (from `develop` at db31c11) · Owner decisions: 2026-12-03 (chat).

## 1. Intent

A game's folder is chosen once, in the add dialog, and can never change. The owner wants to move an existing game to another place (often another drive) and take everything already on disk with it, without losing any data: finished files, `.part` progress, the extracted output and anything else in the folder.

The owner has real, large downloads in progress on external drives, saved in `~/.local/share/FitGal-DL/state.json` by the dev build. Not losing or invalidating them is the overriding concern.

Original request (owner, 2026-12-03): "a feature to change the download location of an already existing download, this means that it'll also move over the existing files to that directory without loss of data".

## 2. Owner decisions

- **Move while downloading (owner):** Move is offered at any time. If the game is downloading, the app pauses it, moves it, and afterwards starts again the files that were running or queued when the move began. Paused, failed and done files stay as they were.
- **What moves (owner):** the whole game folder, everything in it, including files the app did not create.
- **Approach (owner):** A. The queue manager owns the move (§5).
- **Accepted proposals (shown to the owner, not objected to):**
  - Move appears as **MOVE FOLDER** next to OPEN FOLDER, as **Move folder…** in the game's right-click menu, and as **Move folder of X** in the palette.
  - The user picks a parent folder; the game goes into `<picked>/<game folder's current last name>`.
  - Refused before anything moves: a target that exists and is not empty, a target that overlaps another game (FR-70), not enough free space.
  - Same drive: one rename. Other drive: copy with progress and Cancel, check sizes, save the new folder, then delete the old copy.
  - Cancel or failure removes the partial copy; the game stays where it was.
  - Move waits (is refused) while the game is extracting, checking files, running setup or playing.
  - Library paths inside the old folder are rewritten.
  - A small `move.json` note makes a crash mid-move recoverable.
  - Local games ("Add existing", `Origin::Local`) cannot be moved.

## 3. Goals, non-goals, anti-goals

Goals
- One action moves a downloaded game's whole folder to a new parent, on the same or another drive, with progress for a copy.
- Downloads of that game pause for the move and resume after it as described in §2.
- After the move, every stored path that pointed inside the old folder points inside the new one, and the UI shows the new folder without a restart.

Non-goals
- Moving local games (`Origin::Local`); their folder is the install, a different job.
- Renaming the game folder's last name, or picking the exact target folder name.
- Moving several games in one action.
- Changing the download root setting or moving games when it changes.
- Moving an installed program that lives outside the game folder (for example in a Wine prefix).

Anti-goals
- Any path where data in the old folder is deleted before the copy is complete, its sizes checked, and the new folder durably saved in `state.json`.
- A download writing into the old or new folder while the move runs.
- A `state.json` / `library.json` / `settings.json` schema change or `schema_version` bump. The owner's existing files must load unchanged.
- Freezing the queue: the copy must not block the queue manager's loop; other games keep downloading.
- Following symlinks out of the game folder during a copy.

## 4. Facts (from the code)

- `Game.folder: PathBuf` (`crates/fitgal-core/src/queue/mod.rs`) is the only stored path for a game, absolute, persisted as `StoredGame.folder` in `state.json`. A file has no path: `Manager::destination_of` builds `folder/<filename>` and `folder/<filename>.part` (`download/mod.rs`). Filenames are sanitised, so the downloads are flat in the folder.
- The folder may also hold `extracted/`, `extracted.partial/` (`extract/fs_ops.rs` `OUTPUT_DIR`, `STAGING_DIR`), in-place extraction output, a repack `setup.exe`, and user files.
- The queue manager (`queue/manager.rs`, `Manager::run`) is one task, a `tokio::select!` over commands, download results (`finished`), background deletes (`deleted`), extraction results, worker events, a 250 ms progress tick and a 1 s save tick. Commands are `queue/api.rs` `Command` variants sent by `QueueHandle`; validated ones reply on a oneshot with a typed error inside `QueueError`.
- Pause is asynchronous: `stop_running` records a `StopIntent` and cancels the file's token; status changes only when the task reports on `finished`. Until then the engine holds an append handle on the `.part` (`download/engine.rs` `write_body`) and `prepare_destination` may `create_dir_all` the old folder.
- No game-level idle helper exists. Busy signals are: `FileStatus::is_active()`, entries in `Manager.running` for the game's files, `Manager.extracting`, `Manager.deleting` (keyed by path), `pending_game_removal`. `Manager::schedule()` / `pick_next` (`queue/schedule.rs`) starts Queued files with no per-game block.
- Saving: the manager sets `dirty`; the 1 s tick encodes and writes with `store::write_atomic` (tmp, fsync, rename, fsync dir) in `spawn_blocking`. At load, `recover_from_disk` (`store/state_file.rs`) reconciles each file against the stored folder (`.part` length, or final file size equal to `bytes_total` means Done).
- Folder overlap: `Manager::check_folder_free` (queue, all `game.folder`, via `canonical_or_same`) and `overlaps_any` + `used_folders` in `src-tauri/src/commands.rs` (queue folders plus library `install_folder`s). `canonical_or_same` is duplicated in both.
- Library (`library/manager.rs`, its own actor and `library.json`): `LibraryEntry` holds `install_folder: Option<PathBuf>`, `executable: Option<PathBuf>`, `launch.runner = RunnerPick::Proton{folder}`. In-memory `Slot.folder` is set from the folder the shell passes on `probe`, `verify`, `launch_setup`. Busy states: `verify`, `setup`, `orphan_setup`, `play`. The bridge (`src-tauri/src/bridge.rs`) re-probes on a `GameChanged` whose extraction is `Done`. Covers live in `<data>/covers/` and are not affected. Prefixes live under app data and are not affected.
- Events: `QueueEvent::GameChanged(GameView)` replaces the game in the UI store (`src/lib/queue.svelte.ts`); `GameView.folder` is shown in `FocusPanel.svelte` (`shownFolder`).
- New commands need three edits that agree: `build.rs` `COMMANDS`, `generate_handler!` in `main.rs`, `capabilities/default.json`. Each `QueueError` variant needs an arm in `From<QueueError> for AppError` and the `queue_errors_map_to_their_kinds` test (`src-tauri/src/error.rs`).
- UI building blocks: `api.pickFolder()` (no `defaultPath` today), `Modal.svelte`, `RemoveDialog.svelte` (confirm, busy guard), `UpdateDialog.svelte` + pure `updateDialogView` in `update.ts` (progress, close blocked while busy), `ProgressBar.svelte`. Menus in `src/lib/menus.ts` (`gameItems`), palette in `src/lib/palette.ts`, App dispatch in `App.svelte` `runGameItem` / `runPaletteItem`.
- The shutdown task (`src-tauri/src/shutdown.rs` `stop_all`) calls `queue.shutdown()` (pause all, save) under a 10 s cap. The updater relies on it (FR-71).

## 5. Approaches

- **A. The queue manager owns the move (chosen).** A new `Command::MoveGame` marks the game moving, so the scheduler and every file and game command leave it alone. The manager pauses its running files, waits for them to report, then spawns a background move worker; progress and the result come back to the loop like extraction does. Trade-off: the manager grows a new state, but nothing outside the one owner can race it, which is the project's concurrency rule.
- **B. The app layer runs it.** A Tauri command pauses the game, polls until idle, copies, then sends `SetGameFolder`. Rejected: a Queued file or a user click can start a download between "idle" and "copy", so the queue would need a lock anyway, and the logic would be split across two places.
- **C. Change the folder only, let the user move files by hand.** Rejected: the owner asked for the app to move the data safely.

## 6. Design

### 6.1 Target folder

- The user picks a parent folder `P` (folder picker opening at the current folder's parent). The target is `T = P / <last component of the game's current folder>`.
- Refusals, checked by the manager when the command arrives and again just before the worker starts (the disk can change while files pause), each a typed `MoveError` with a plain message:
  - `NotFound` (unknown game), `LocalGame` (`Origin::Local`), `Busy` (extracting, being removed, has background deletes in its folder, a move already running for any game — one move at a time; or the library reports verify/setup/play), `NotAbsolute`.
  - `SameFolder`: `T` equals the current folder (canonical).
  - `InsideItself`: `T` is inside the current folder.
  - `TargetNotEmpty`: `T` exists and is not an empty directory (an empty one is used as is).
  - `FolderInUse`: `T` equals, contains, or is inside another game's folder or any library `install_folder` other than this game's own (FR-70), compared canonically. The queue part is checked in the manager (`check_folder_free` gains an "except this game" parameter); the library part is checked by the Tauri command before sending, using the existing `overlaps_any`/`used_folders` minus this game.
  - `NotEnoughSpace`: only for a cross-drive move, free space on `T`'s drive is less than the folder's total size plus a 64 MiB margin.
- The current folder may not exist. If nothing was downloaded (no file `Done`, every `bytes_done` 0) the move only creates nothing and changes `Game.folder` to `T`; no worker runs. Otherwise the drive may just be unplugged, and the move is refused with `FolderMissing` ("the game's folder cannot be found; is its drive connected?").

### 6.2 Manager states and flow

1. `MoveGame{game, parent, reply}` arrives. Validate (§6.1). Reply `Ok` once accepted; the result arrives as events.
2. Record `Moving{game, from, to, resume: Vec<FileId>, phase}` in the manager (one at a time). `resume` lists files that were active, `Retrying` or `Queued` now (not `WaitingForSchedule`: a scheduled game keeps its B4 rule and restarts by itself when the window is open).
3. Pause the game's running files with a new `StopIntent::Move` (same effect as Pause on the file; status becomes `Paused`). Set Queued files of the game to `Paused`. While `Moving`, `schedule()` skips the game, and `Start`, `Retry`, `Redownload`, `ReplaceLink`, `AddLinks`, `Remove`, `Extract`, `SetGameScheduled`, bulk actions touching the game are refused with `GameMoving` (or skipped, for bulk), so nothing writes to either folder.
4. When no file of the game is in `running` (phase `Stopping` → `Moving`), write the move note (§6.4) and spawn the worker (§6.3) on a blocking task with a `CancellationToken`. The worker reports `MoveProgress{bytes_done, bytes_total}` (coalesced to 4/s) and a final `MoveFinished(Result<MoveOutcome, MoveFailure>)` on a channel the loop selects on.
5. On success the loop sets `Game.folder = T`, marks dirty and **saves immediately** (awaiting `write_atomic`, not the 1 s tick). If the save fails: the move is undone (for a rename: rename back; for a copy: delete the copy) and reported as `SaveFailed`; the old folder is untouched.
6. After the save the move is over: send `MoveFinished`, then step 7 follows at once. For a copy, the old folder is then deleted in the background (existing `deleting` bookkeeping, keyed by the old folder, so shutdown waits for it; no other move starts meanwhile because both share the note) with the note at phase `Saved`; the note is deleted when the old folder is gone. A failure to delete the old copy is reported by `MoveOldCopyLeft` (the game has moved; the user may delete the leftover by hand) and the note is removed.
7. Clear `Moving`, send `GameChanged`, then put the `resume` files back to `Queued` and let `schedule()` run them.
8. On cancel or failure before the save: the worker removes what it created under `T` (only `T` itself if it created it, otherwise only entries it copied), the folder stays the old one, the note is deleted, the `resume` files go back to `Queued`, and `MoveFailed{game, reason}` is sent.

Shutdown during a move: `queue.shutdown()` cancels the worker and waits for its cleanup (bounded by the existing 10 s cap); the note covers anything left (§6.4). The B16 update resume rule records the `resume` files as running, so they restart after an update.

### 6.3 The move worker

- Same filesystem: one `std::fs::rename(from, T)` (create `P` first if missing). If it returns `CrossesDevices` (EXDEV), fall back to copy.
- Copy: walk `from` without following symlinks. Create directories, copy regular files in 1 MiB chunks checking the cancel token between chunks, recreate symlinks as symlinks (not their targets), keep file modification times. Other entry types (sockets, devices) fail the move with `Unsupported`.
- After copying, check every regular file's size in `T` against `from`. A mismatch fails with `VerifyFailed`. Then `sync_all` each file and directory.
- Errors map to `MoveFailure`: `Cancelled`, `Io{path, kind}` (path shown, redacted in logs per §3 rules), `VerifyFailed`, `Unsupported`, `NotEnoughSpace` (from ENOSPC).
- Pure helpers (path planning, size totals, the coalescer) are unit-tested; the worker is tested against temp dirs. Cross-device behaviour is tested by forcing the copy path.

### 6.4 Crash safety: `move.json`

- A short-lived note `<app data>/move.json`, written atomically before the worker starts: `{game, from, to, phase: "copying" | "saved", created_at}`. It is not part of `state.json`.
- At next start, before the queue loads games into the scheduler:
  - Phase `copying` and the stored `Game.folder` still equals `from`: delete `to` if it holds only what the move made (the note marks that `to` was created by the move; if `to` existed empty before, only its contents are removed). The game stays at `from`.
  - Stored folder equals `to` (save happened, crash before phase was updated or before delete): delete `from` in the background.
  - Anything else (game removed, paths changed): log and delete the note; touch nothing.
- The note is always deleted after it is handled, whatever it holds.

### 6.5 Library paths

- After the save, the Tauri side calls a new library command `rebase_paths{game, from, to}` (for `from` and, when the old folder was a symlink, for its real path too). For `install_folder`, `executable` and `RunnerPick::Proton{folder}`: a path that is `from` or starts with `from` is rewritten to the same relative path under `to`. Other paths stay. The library saves `library.json` as usual. A start that recovers a saved move (§6.4) rebases once as well, as a rebase is safe to repeat; shutdown waits for the bridge to handle the queue's last events before it stops the library; and a broadcast lag lifts the library's move hold for every game the queue says is not moving.
- The `GameChanged` event re-probes extracted games through the bridge, which refreshes `Slot.folder`.
- The library busy check (verify, setup, play) is asked by the Tauri command before sending `MoveGame`; a game that starts setup or play during a move is refused by the library (new: `library` refuses those while the shell has flagged the game as moving, via `set_moving{game, bool}`).

### 6.6 Events and commands

- Tauri command `move_game_folder(game_id, parent) -> ()` (errors as `AppError` kinds `game_moving`, `move_refused`… with the `MoveError` message).
- Tauri command `cancel_move(game_id)`.
- New `QueueEvent`s: `MoveProgress{game, bytes_done, bytes_total}`, `MoveFinished{game, from, from_real, to}`, `MoveOldCopyLeft{game, from, to, warning}` (a failed delete of the old copy, sent after `MoveFinished`), `MoveFailed{game, from, to, left_at_target, reason}`. `GameView` gains `moving: Option<MoveView{to, bytes_done, bytes_total}>` (view only, never stored).
- The game's derived status is unchanged by moving; the UI shows the move layer from `moving`.

### 6.7 UI

- **MOVE FOLDER** button in the game panel's everyday zone after OPEN FOLDER, with an icon in the same style. **Move folder…** in the game menu after Open folder. **Move folder of X** in the palette's per-game rows. None for local games. Disabled with a hint while extracting, checking, setting up or playing.
- Flow: click → folder picker (`api.pickFolder` gains an optional `defaultPath`, set to the current folder's parent) → confirm dialog: "Move <name> to <T>?", a line saying downloads pause and resume by themselves, buttons Cancel / Move. A refusal shows its message in the dialog.
- While moving: the dialog shows a thick progress bar with bytes and a Cancel button (a same-drive rename shows "Moving…" with no bar; Cancel goes once everything is copied, as it can no longer cancel). Esc/outside click hide the dialog but do not cancel; the game panel and sidebar status line show `Moving n%` in the game colour, and reopening the dialog shows progress again. On success the dialog closes and the folder line updates. A leftover old copy is reported after that, as a note in the error strip (or in the dialog if it is still open). On failure the dialog shows the reason with Close. A dialog whose move was accepted but whose end never arrived (a resync) shows an ended state. Remove, Resume and Retry are disabled on the panel while the folder moves; Pause still works.
- Pure view model `moveDialogView` in a new `src/lib/move.ts`, tested like `update.ts`. Menu, palette and gating helpers get tests.

### 6.8 Requirements

- Add backlog item **B17** and **FR-72** (this spec) to the requirements; amend FR-21 (per-game actions add Move folder) and FR-64 (the everyday zone adds MOVE FOLDER).

### 6.9 Builder calls (from the builder check, decided by the author)

- **Symlinked or mount-point folders.** `from` is resolved with `canonicalize` before the move, so a symlinked game folder moves its real data; `T` still takes the last component of the stored `Game.folder`. A `rename` that fails with `CrossesDevices` **or** `ResourceBusy` (a mount point) falls back to copy. Mount points inside `from` are copied like any folder (the owner chose "the whole folder"). When `from` is a mount point, the old-copy delete removes its contents and leaves the empty mount directory. Cross-drive is detected up front by comparing the device of `from` and of `T`'s nearest existing ancestor (`MetadataExt::dev` on Unix; on Windows the volume of the canonical path prefix), which drives the `NotEnoughSpace` check; the rename fallback still covers a wrong guess.
- **Resume after a stop.** The `resume` list lives in memory only. On a normal app close during a move, the files come back `Paused` (FR-23 holds). On an update restart, `begin_shutdown` merges `Moving.resume` into the B16 interrupted list. After a crash the files come back `Paused`; `move.json` stores no resume list. The shutdown wait condition (`manager.rs` around 309) also waits for the move worker.
- **Files that finish while pausing.** A file in `Verifying` may complete instead of pausing. At restore time the `resume` list is filtered to files that still exist and are not `Done`.

## 7. Testing

- Core: manager tests (harness in `queue/manager/extract_tests.rs` style) for: refusals; pause-then-move with a running fake download; resume list restored on success and on failure; scheduler skips a moving game; commands refused while moving; save-before-delete ordering (inject a save failure → old folder intact); note handling at start for each phase.
- Worker: rename path; forced copy path with nested folders, a symlink, a cancel mid-copy (partial copy removed, source intact), a size mismatch.
- Library: `rebase_paths` for inside, equal and outside paths.
- Tauri: error kind mapping; overlap excluding self.
- Frontend: `moveDialogView`, menu and palette rows, gating helper.
- No real downloads. A manual check by the owner on a scratch game only, never on the real data folder.

## 8. Left to the builder

- Exact names of new types and events, the coalescing code, CSS and dialog copy beyond the lines above, within the UI rules.
- Whether the progress total counts bytes only or bytes plus a per-entry weight.
