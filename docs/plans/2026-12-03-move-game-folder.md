# Move a game's folder Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Move a downloaded game's whole folder to a new parent folder (same or other drive), pausing and resuming its downloads, with no data loss on cancel, failure or crash.

**Architecture:** A new pure filesystem module `fitgal_core::relocate` does rename-or-copy, verify and cleanup, plus the `move.json` note. The queue manager owns the move as a new state (`queue/manager/moving.rs`), pausing the game, running the worker on a blocking task, saving `state.json` before any delete, and resuming files. The Tauri layer adds commands and library path rebasing; the UI adds a button, menu and palette rows and a move dialog.

**Tech Stack:** Rust (tokio, thiserror, tracing, `fs4::available_space` already a dependency), Tauri 2, Svelte 5 + TS, vitest.

**Spec:** `docs/specs/2026-12-03-move-game-folder-design.md` (read it first; section refs below are to it).

## Global Constraints

- Never touch `~/.local/share/FitGal-DL`; tests use `tempfile` dirs only. No real downloads.
- No schema change and no `schema_version` bump in `state.json`, `library.json`, `settings.json`. `move.json` is a separate file in the app data dir.
- Nothing in the old folder is deleted before the copy is verified **and** `state.json` with the new folder is durably written (`write_atomic` awaited).
- The copy never runs on the manager loop; it runs in `spawn_blocking`. Copy never follows symlinks.
- One move at a time, app-wide.
- Local games (`Origin::Local`) cannot be moved.
- Target folder = `<picked parent>/<last component of stored Game.folder>`.
- Space margin for a cross-drive copy: 64 MiB. Copy chunk: 1 MiB. Progress events at most 4 per second.
- Rust: `//!` module docs, `///` on public items, no `unwrap`/`expect` outside tests, `thiserror`, `tracing`, `cargo fmt`, `cargo clippy --all-targets -- -D warnings`. Builds with `CARGO_INCREMENTAL=0`.
- New Tauri command = three agreeing edits: `src-tauri/build.rs` `COMMANDS`, `generate_handler!` in `src-tauri/src/main.rs`, `src-tauri/capabilities/default.json`.
- After every task append one line to `.superpowers/guide-backlog.md` (date · commit · files/symbols · what to teach, guide section). Never commit it or any agent file. Never edit `guide.html`.
- UI: no UI kit, plain CSS with existing tokens; run the impeccable skill on the UI task before committing.

## Review Focus

1. A game folder that is a symlink or a mount point (owner's games are on external drives): data must actually move (Task 1 tests `moves_through_a_symlinked_source`, `rename_busy_falls_back_to_copy`).
2. Pressing Pause/Start/Remove/Extract on the game while it moves: must be refused, nothing writes to either folder (Task 2 test `commands_on_a_moving_game_are_refused`).
3. App closed or crashed mid-copy: next start leaves the game in the old folder with everything intact and removes the partial copy (Task 3 tests).
4. Target folder name collides with an existing non-empty folder, or lies inside another game: refused before anything changes (Task 2 tests).
5. A file that completes (`Verifying` → `Done`) while the game pauses for the move is not re-queued (Task 2 test `done_files_are_not_resumed`).

---

### Task 1: `relocate` filesystem module

**Review:** per-task — destructive operation

**Files:**
- Create: `crates/fitgal-core/src/relocate/mod.rs` (types, `target_for`, `plan`), `crates/fitgal-core/src/relocate/copy.rs` (walk, copy, verify, remove), `crates/fitgal-core/src/relocate/note.rs` (`move.json`)
- Modify: `crates/fitgal-core/src/lib.rs` (add `pub mod relocate;`)

**Interfaces:**
- Produces:
  - `pub fn target_for(current: &Path, parent: &Path) -> Option<PathBuf>` — `None` if `current` has no file name.
  - `pub enum TargetCheck { Ok { exists_empty: bool }, SameFolder, InsideItself, NotEmpty }` and `pub fn check_target(from: &Path, to: &Path) -> io::Result<TargetCheck>` (canonical comparisons; `from` canonicalised, `to` compared via its nearest existing ancestor).
  - `pub fn same_device(from: &Path, to: &Path) -> io::Result<bool>` (Unix `MetadataExt::dev` of `from` and of `to`'s nearest existing ancestor; Windows: compare the canonical path prefix/volume).
  - `pub fn tree_size(root: &Path) -> io::Result<u64>` (regular files only, no symlink following).
  - `pub struct Progress { pub bytes_done: u64, pub bytes_total: u64 }`
  - `pub enum MoveFailure { Cancelled, Io { path: PathBuf, kind: io::ErrorKind }, VerifyFailed { path: PathBuf }, Unsupported { path: PathBuf }, NotEnoughSpace }` (thiserror, plain messages).
  - `pub enum MoveMethod { Renamed, Copied }`
  - `pub fn move_tree(from: &Path, to: &Path, cancel: &CancellationToken, on_progress: &mut dyn FnMut(Progress)) -> Result<MoveMethod, MoveFailure>` — creates `to`'s parent; tries `fs::rename(canonical from, to)`; on `CrossesDevices` or `ResourceBusy` copies. On copy failure/cancel removes what it created under `to` (all of `to` if it did not exist before, else only copied entries) and leaves `from` untouched.
  - `pub fn remove_old(from: &Path) -> io::Result<()>` — removes the tree; if `from` is a mount point (device differs from its parent's) removes its contents and keeps the directory.
  - `pub fn remove_partial(to: &Path, created: bool) -> io::Result<()>`
  - Note: `pub const MOVE_NOTE: &str = "move.json"`; `#[derive(Serialize, Deserialize)] pub struct MoveNote { pub game: GameId, pub from: PathBuf, pub to: PathBuf, pub to_created: bool, pub phase: NotePhase, pub created_at: u64 }`; `pub enum NotePhase { Copying, Saved }` (snake_case); `pub fn write_note(dir: &Path, note: &MoveNote) -> io::Result<()>` (via `store::write_atomic`); `pub fn take_note(dir: &Path) -> Option<MoveNote>` (reads and always deletes; unreadable → `None`, logged).

- [ ] **Step 1: Write failing tests** (in `#[cfg(test)]` of each file, temp dirs):
  - `target_takes_the_current_folder_name`: `target_for("/a/Game X", "/mnt/d") == Some("/mnt/d/Game X")`.
  - `check_target_refuses_same_inside_and_non_empty`: `SameFolder` for parent = current parent; `InsideItself` for parent = current; `NotEmpty` when `to` holds a file; `Ok{exists_empty:true}` for an empty `to`; `Ok{exists_empty:false}` when missing.
  - `rename_moves_everything_on_one_drive`: tree with `a.rar`, `a.rar.part`, `extracted/x/y.bin`, a user file → `Renamed`, all present under `to` with equal bytes, `from` gone.
  - `copy_moves_everything_and_verifies` (call the internal `copy_tree` directly to force the copy path): same tree → bytes equal, `from` still present (deletion is not `move_tree`'s job), progress last call `bytes_done == bytes_total == tree_size`.
  - `copy_keeps_symlinks_as_links` (unix): a symlink inside points outside; after copy `to/link` is a symlink with the same target and the target was not copied.
  - `moves_through_a_symlinked_source` (unix): `from` is a symlink to the real folder; after `move_tree` the data is under `to` (not a link).
  - `rename_busy_falls_back_to_copy`: unit test of the error classifier `fn needs_copy(kind: io::ErrorKind) -> bool` true for `CrossesDevices` and `ResourceBusy`, false for `PermissionDenied`.
  - `cancel_mid_copy_removes_the_partial_copy`: cancel from `on_progress` after first chunk of a 3 MiB file → `Err(Cancelled)`, `to` gone (created) or empty (pre-existing empty), `from` byte-identical.
  - `size_mismatch_fails_verify`: unit test of `fn verify_sizes(from: &Path, to: &Path) -> Result<(), MoveFailure>` with one truncated copy → `VerifyFailed`.
  - `remove_old_deletes_the_tree`.
  - `note_round_trips_and_is_deleted_when_taken`; `garbage_note_is_ignored_and_deleted`.
- [ ] **Step 2:** Run `cd crates/fitgal-core && CARGO_INCREMENTAL=0 cargo test relocate` — FAIL (module missing).
- [ ] **Step 3:** Implement the interfaces above. Copy loop: 1 MiB buffer, check `cancel.is_cancelled()` per chunk, `set_modified` from source mtime, `sync_all` each file after write, `sync_all` directories at the end (skip on Windows where opening a dir fails). `ENOSPC` (`StorageFull`) maps to `NotEnoughSpace`. Logs carry no full paths beyond the game folder name.
- [ ] **Step 4:** Run the same command — PASS; `cargo clippy --all-targets -- -D warnings` clean.
- [ ] **Step 5:** Commit `feat(core): relocate module for moving a game folder`; backlog line (guide §3 new module, §4 no new crate).

---

### Task 2: Queue manager owns the move

**Review:** per-task — concurrency, destructive operation

**Files:**
- Create: `crates/fitgal-core/src/queue/manager/moving.rs` (the move state and handlers, like `extraction.rs`), `crates/fitgal-core/src/queue/manager/move_tests.rs`
- Modify: `crates/fitgal-core/src/queue/api.rs` (Command, errors, events, `GameView.moving`, handle methods), `crates/fitgal-core/src/queue/manager.rs` (fields, `StopIntent::Move`, `run` select arm, `schedule` skip, refusals in existing handlers, `check_folder_free` exclusion, `begin_shutdown` merge, shutdown wait), `crates/fitgal-core/src/queue/schedule.rs` if `pick_next` needs a skip set.

**Interfaces:**
- Consumes: Task 1 `relocate::*`.
- Produces:
  - `Command::MoveGame { game: GameId, parent: PathBuf, reply: oneshot::Sender<Result<(), MoveError>> }`, `Command::CancelMove(GameId)`.
  - `QueueHandle::move_game(&self, game: GameId, parent: PathBuf) -> Result<(), QueueError>`, `QueueHandle::cancel_move(&self, game: GameId) -> Result<(), QueueError>`.
  - `pub enum MoveError { NotFound, LocalGame, Busy, AnotherMove, NotAbsolute, SameFolder, InsideItself, TargetNotEmpty, FolderInUse, NotEnoughSpace }` (thiserror plain messages, e.g. `"the folder there is not empty"`), `QueueError::Move(#[from] MoveError)`.
  - `QueueEvent::MoveProgress { game: GameId, bytes_done: u64, bytes_total: u64 }`, `QueueEvent::MoveFinished { game: GameId, from: PathBuf, to: PathBuf, warning: Option<String> }`, `QueueEvent::MoveFailed { game: GameId, reason: String }`.
  - `GameView.moving: Option<MoveView>`; `pub struct MoveView { pub to: PathBuf, pub bytes_done: u64, pub bytes_total: u64 }` (never stored).
  - `AddLinksError::Moving`, `LinkEditError::Moving` (refusals while moving).
- Manager state: `moving: Option<Moving>` with `struct Moving { game, from, to, to_created, resume: Vec<FileId>, phase: MovePhase, cancel: CancellationToken, progress: Progress, last_sent: Instant }`, `enum MovePhase { Stopping, Working, Saving, DeletingOld }`; a `move_finished` mpsc channel selected in `run` alongside `extract_finished`, carrying `MoveReport::Progress(Progress)` and `MoveReport::Done(Result<MoveMethod, MoveFailure>)`.

- [ ] **Step 1: Write failing tests** in `move_tests.rs` (harness in the style of `extract_tests.rs`: `Manager<NoFetcher>` + `TempDir`, plus one integration test in `crates/fitgal-core/tests/queue/` using `FakeFetcher` `slow(...)` for the running-file case):
  - `refuses_local_game`, `refuses_unknown_game`, `refuses_relative_parent`, `refuses_target_not_empty`, `refuses_target_inside_another_game` (FolderInUse), `allows_target_around_nothing_but_itself` (check excludes own folder), `refuses_while_extracting`, `refuses_second_move` (AnotherMove).
  - `moves_an_idle_game_and_saves_before_deleting`: paused game with a `.part` → `MoveFinished`, `state.json` on disk names the new folder, files present in new folder, old folder gone, `GameChanged` carries new folder.
  - `game_with_no_folder_on_disk_just_changes_folder`.
  - `running_files_pause_then_move_then_resume` (integration): one slow running file and one Queued → both `Paused` during the move, `Queued`/running again after, `.part` length preserved.
  - `scheduler_skips_a_moving_game`: game with Queued files while `moving` is set → none start.
  - `commands_on_a_moving_game_are_refused`: Start/Retry/Redownload/Extract ignored, `Remove` ignored (logged), `AddLinks` → `Moving`, `ReplaceLink` → `Moving`, bulk skips the game's files.
  - `save_failure_undoes_the_move`: point `state_dir` at a read-only dir after start (or inject via a test-only save hook) → `MoveFailed`, folder unchanged in memory, old folder intact, copy removed.
  - `cancel_restores_and_resumes`: `CancelMove` mid-copy → `MoveFailed{reason contains "cancelled"}`, old folder intact, resume files `Queued`.
  - `done_files_are_not_resumed`: a resume-listed file that is `Done` at restore stays `Done`.
  - `shutdown_merges_moving_resume_into_interrupted`: shutdown during `Working` → answer includes the resume ids; the loop waits for the worker's cleanup before finishing.
- [ ] **Step 2:** Run `cd crates/fitgal-core && CARGO_INCREMENTAL=0 cargo test move` — FAIL.
- [ ] **Step 3:** Implement per spec §6.1–6.2 and §6.9:
  - Validation order: game exists → not local → absolute parent → not `pending_game_removal`/`extracting`/`deleting` under its folder → no other move → `target_for` → `check_target` → `check_folder_free_except(to, game)` → space (`fs4::available_space` on `to`'s nearest existing ancestor ≥ `tree_size(from) + 64 MiB`, only when `!same_device`). The blocking checks run in `spawn_blocking` awaited inside the handler (they are short metadata calls); re-run `check_target` just before spawning the worker.
  - `resume` = files of the game that are active, `Retrying` or `Queued`. Stop running ones with `StopIntent::Move` (strength between `Pause` and `Redownload`; outcome like `Pause`), set Queued ones `Paused`.
  - When no running file of the game remains: write the note (`phase: Copying`), spawn the worker with `spawn_blocking(move || relocate::move_tree(...))`, progress coalesced to 4/s into `MoveProgress` and `GameView.moving`.
  - On `Done(Ok(method))`: set `game.folder = to`, call the save path directly and await it (not the tick). On save error: in a blocking task undo (`rename` back for `Renamed`, `remove_partial` for `Copied`), restore `game.folder = from`, `MoveFailed`. On save ok: if `Copied` update the note to `Saved` and run `remove_old(from)` in the background (track it in `deleting` keyed by `from`); delete the note after; a delete error becomes `warning`. Emit `MoveFinished`, then `GameChanged`, clear `moving`, set resume files (still present, not `Done`) to `Queued`.
  - On `Done(Err(_))`: `remove_partial` already done by the worker; delete the note; restore resume files; `MoveFailed`.
  - `begin_shutdown`: cancel the worker, extend `interrupted` with `moving.resume`; the shutdown wait condition also requires `moving.is_none()`.
- [ ] **Step 4:** Run tests — PASS; full `cargo test` in the crate and clippy clean.
- [ ] **Step 5:** Commit `feat(queue): move a game's folder`; backlog line.

---

### Task 3: Recover from `move.json` at start

**Review:** per-task — destructive operation

**Files:**
- Modify: `crates/fitgal-core/src/queue/manager.rs` (`spawn_queue`: call recovery after `load_games`, before `discard_stale_staging`), `crates/fitgal-core/src/queue/manager/moving.rs` (`fn recover_interrupted_move(state_dir: &Path, games: &[Game])`)
- Test: `crates/fitgal-core/src/queue/manager/move_tests.rs`

**Interfaces:**
- Consumes: Task 1 `take_note`, `remove_partial`, `remove_old`.
- Produces: nothing public.

- [ ] **Step 1: Write failing tests:**
  - `note_copying_with_old_folder_removes_the_copy`: game stored at `from`, `to` has a partial copy, note `Copying, to_created: true` → `to` gone, `from` intact, note gone.
  - `note_copying_with_preexisting_empty_target_empties_it`: `to_created: false` → `to` exists and is empty.
  - `note_with_saved_folder_removes_the_old_copy`: game stored at `to` → `from` removed.
  - `note_for_unknown_game_touches_nothing`: both dirs untouched, note gone.
- [ ] **Step 2:** Run `CARGO_INCREMENTAL=0 cargo test note_` — FAIL.
- [ ] **Step 3:** Implement per spec §6.4 in `spawn_blocking`; never delete a folder that the stored game currently points at.
- [ ] **Step 4:** Run tests — PASS.
- [ ] **Step 5:** Commit `feat(queue): recover an interrupted folder move at start`; backlog line.

---

### Task 4: Library rebases paths and refuses work while moving

**Files:**
- Modify: `crates/fitgal-core/src/library/manager.rs` (commands `RebasePaths`, `SetMoving`; refusals in `start_verify`, `launch_setup`, `play`), `crates/fitgal-core/src/library/mod.rs` (pure `pub fn rebase(path: &Path, from: &Path, to: &Path) -> Option<PathBuf>`), `crates/fitgal-core/src/library/manager_tests.rs`, library error enum (`LibraryError::Moving`, `LibraryError::Busy`)

**Interfaces:**
- Produces:
  - `LibraryHandle::rebase_paths(&self, game: GameId, from: PathBuf, to: PathBuf) -> Result<(), LibraryError>` — rewrites `install_folder`, `executable`, `RunnerPick::Proton{folder}` that equal or start with `from`; saves; emits `LibraryEvent::Changed`.
  - `LibraryHandle::set_moving(&self, game: GameId, moving: bool) -> Result<(), LibraryError>` — `true` fails with `Busy` while that game verifies, runs setup (incl. orphan) or plays; while set, verify/setup/play for it fail with `Moving`.

- [ ] **Step 1: Write failing tests:** `rebase_rewrites_inside_and_equal_paths`, `rebase_keeps_outside_paths` (`/a/Game2` is not under `/a/Game`), `set_moving_refused_while_playing`, `play_refused_while_moving`, `rebase_paths_updates_entry_and_saves`.
- [ ] **Step 2:** Run `CARGO_INCREMENTAL=0 cargo test -p fitgal-core library::` — FAIL.
- [ ] **Step 3:** Implement. `rebase` uses `Path::strip_prefix` (component-wise, so `Game2` never matches `Game`).
- [ ] **Step 4:** Run tests — PASS.
- [ ] **Step 5:** Commit `feat(library): rebase paths after a folder move`; backlog line.

---

### Task 5: Tauri commands, errors and bridge

**Files:**
- Modify: `src-tauri/src/commands.rs` (`move_game_folder`, `cancel_move`; `used_folders_except`), `src-tauri/src/error.rs` (`MoveError` arms + `queue_errors_map_to_their_kinds` cases), `src-tauri/src/bridge.rs` (on `MoveFinished`: `library.rebase_paths` then `set_moving(false)`; on `MoveFailed`: `set_moving(false)`), `src-tauri/src/main.rs`, `src-tauri/build.rs`, `src-tauri/capabilities/default.json`

**Interfaces:**
- Consumes: Task 2 handle methods and events; Task 4 library methods.
- Produces (JS): `invoke("move_game_folder", { gameId, parent })`, `invoke("cancel_move", { gameId })`. `AppError.kind` values: `game_moving`, `move_refused` (message = `MoveError` text), `library_busy`.

- [ ] **Step 1: Write failing tests:** in `error.rs`, extend `queue_errors_map_to_their_kinds` with every `MoveError` → `move_refused` and `AddLinksError::Moving`/`LinkEditError::Moving` → `game_moving`; in `commands.rs`, `used_folders_except_drops_own_install_folder` and `move_refused_when_target_overlaps_a_library_install_folder` (pure helper `fn overlaps_library(to: &Path, game: GameId, library: &LibrarySnapshot) -> bool`).
- [ ] **Step 2:** Run `cd src-tauri && CARGO_INCREMENTAL=0 cargo test` — FAIL.
- [ ] **Step 3:** `move_game_folder`: require absolute `parent`; compute target with `relocate::target_for` from `find_game`; check library overlap minus own; `library.set_moving(game, true)` (map `Busy` → `library_busy`); send `queue.move_game`; on error call `set_moving(false)` and return it.
- [ ] **Step 4:** Run tests — PASS; clippy clean.
- [ ] **Step 5:** Commit `feat(app): move_game_folder and cancel_move commands`; backlog line.

---

### Task 6: Frontend model, gating, menu and palette

**Files:**
- Modify: `src/lib/api.ts` (`moveGameFolder`, `cancelMove`, `pickFolder(defaultPath?: string)`, types `MoveView`, `GameView.moving`, `QueueEvent` variants), `src/lib/queue.svelte.ts` (apply `MoveProgress` to `game.moving`; `MoveFinished`/`MoveFailed` exposed as `queue.lastMove: Record<GameId, MoveResult>`), `src/lib/menus.ts` (`move-folder` item after `open-folder`, non-local only, `disabled` when `!canMove`), `src/lib/palette.ts` (`GameAction` `"move-folder"`, row `Move folder of X`, `PaletteGame.canMove`)
- Create: `src/lib/move.ts` (`canMoveFolder`, `moveTarget`, `moveDialogView`), `src/lib/move.test.ts`
- Test: `src/lib/menus.test.ts`, `src/lib/palette.test.ts`, `src/lib/queue.test.ts`

**Interfaces:**
- Produces:
  - `canMoveFolder(game: GameView, view: LibraryView | undefined): { ok: true } | { ok: false; reason: string }` — false for local, `moving` set, `extraction.state === "extracting"`, library `verifying`/`setting_up`/`playing`. Downloading is allowed.
  - `moveTarget(folder: string, parent: string): string` (joins with the platform separator found in `folder`).
  - `type MoveDialogState = { step: "confirm"; target: string; downloading: boolean } | { step: "moving"; bytesDone: number; bytesTotal: number } | { step: "failed"; reason: string } | { step: "done"; warning: string | null }`; `moveDialogView(name: string, s: MoveDialogState): { title; body?; note?; primary?; secondary?; progress?: { percent: number | null; text: string } }`.

- [ ] **Step 1: Write failing tests:** `move.test.ts`: `allows_move_while_downloading`, `blocks_local_extracting_playing_and_moving`, `target_keeps_folder_name` (`/a/Game X` + `/mnt/d` → `/mnt/d/Game X`; `C:\a\Game` + `D:\` → `D:\Game`), `confirm_view_mentions_pause_when_downloading`, `moving_view_shows_percent`, `zero_total_shows_no_percent`, `failed_view_offers_close`. `menus.test.ts`: label order with `Move folder…` after `Open folder`, absent for local. `palette.test.ts`: `Move folder of X` row. `queue.test.ts`: `MoveProgress` updates `moving`.
- [ ] **Step 2:** Run `pnpm test` — FAIL.
- [ ] **Step 3:** Implement. Copy: title `MOVE FOLDER`, confirm body `Move <name> to <target>?`, note when downloading `Downloads pause for the move and start again after it.`, buttons `Cancel` / `Move`; moving secondary `Cancel move`; failed primary `Close`.
- [ ] **Step 4:** Run `pnpm test && pnpm check` — PASS.
- [ ] **Step 5:** Commit `feat(ui): move folder model, menu and palette`; backlog line.

---

### Task 7: Move dialog, panel button, status line, requirements

**Files:**
- Create: `src/lib/components/MoveDialog.svelte`
- Modify: `src/lib/components/FocusPanel.svelte` (MOVE FOLDER button after OPEN FOLDER, `onMove` prop, `Moving n%` layer), `src/App.svelte` (`moveRequest` state like `removeRequest`, `runGameItem("move-folder")`, `runPaletteItem`, menu target `canMove`), the sidebar status line helper in `src/lib/status.ts` (show `Moving n%` from `game.moving`, test in `status.test.ts`), `docs/requirements/2026-11-21-fitgal-dl-requirements.md` (B17, FR-72, FR-21, FR-64 amendments)

**Interfaces:**
- Consumes: Task 6 everything; `Modal`, `ProgressBar`.

- [ ] **Step 1: Write failing test:** `status.test.ts` `moving_game_shows_moving_percent`.
- [ ] **Step 2:** Run `pnpm test` — FAIL.
- [ ] **Step 3:** Implement. Flow: button/menu/palette → `api.pickFolder(parentOf(game.folder))` → null aborts → dialog `confirm` → Move calls `api.moveGameFolder` (refusal shows its message in the dialog, stays on confirm) → `moving` from `game.moving` → `done`/`failed` from `queue.lastMove`. Esc/outside click close the dialog without cancelling while moving. Disabled button carries the `canMoveFolder` reason as hint via `aria-describedby`.
- [ ] **Step 4:** Run `pnpm test && pnpm check`; run the impeccable skill critique on the dialog and panel; fix findings.
- [ ] **Step 5:** Commit `feat(ui): move folder dialog and panel action` and `docs: B17 and FR-72`; backlog line.

---

### Task 8: Whole-branch verification

- [ ] Run `cd src-tauri && CARGO_INCREMENTAL=0 cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` and the same in `crates/fitgal-core`, then `pnpm check && pnpm test`. All pass.
- [ ] Owner manual check on a scratch game in a dev build with `FITGAL_DATA_DIR`-style isolation if available, else a throwaway `XDG_DATA_HOME`, never the real data folder: move within one drive, move to another drive, cancel mid-copy.
