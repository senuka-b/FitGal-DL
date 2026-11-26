# Library and install Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A finished game can be checksum-verified from its repack's MD5 list, installed by launching `setup.exe` (Wine or Proton on Linux), given an install folder and executable, played with play time counted, and shown with a cover.

**Architecture:** A new `fitgal-core::library` module with its own actor and `library.json` (decision D2), fed by the app shell, which resolves game folders from the queue. Pure helpers (md5 list, layout, executable ranking, runner specs, cover) are separate files; a `ProcessRunner` trait is the test seam. The frontend gets a library store, an `InstallPanel` in the focus panel, cover support and a Settings group.

**Tech Stack:** Rust (tokio, serde, new crate `md-5`), Tauri 2 commands/events, Svelte 5 + TypeScript.

**Spec:** `docs/specs/2026-11-26-library-install.md` (read it first; section numbers below refer to it).

## Global Constraints

- Every cargo command runs with `CARGO_INCREMENTAL=0 CARGO_TARGET_DIR=/home/senuka/Documents/Code/FitGal-DL/target`. Work only in your assigned worktree; NEVER edit `/home/senuka/Documents/Code/FitGal-DL` directly. Never `git add -A`: add explicit paths (the worktree has an untracked `node_modules` symlink; never commit it).
- Never commit `AGENTS.md`, `CLAUDE.md`, `.superpowers/`, `guide.html`, `OVERNIGHT-*.md`. Never name the private reference tool in code, comments, docs or commit messages. guide.html is paused: do not edit it, do not write `.superpowers/guide-backlog.md` (the controller does).
- Rust: `cargo fmt`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace`. No `unwrap`/`expect` outside tests. `thiserror` for errors, `tracing` for logs. Every module starts with a `//!` comment; public items get `///`. Explicit types where they aid reading, small functions, no clever macros. The owner is learning Rust: readability first.
- New crate: only `md-5` (checksums). Pick the release that matches the repo's `digest` 0.11 line (`sha2 = "0.11.1"` is already used); if none does, use the newest `md-5` and say so.
- Frontend: strict TS, `pnpm check` clean, `pnpm test` (vitest) green, plain CSS with the tokens in `src/styles/tokens.css`, no UI kit. UI rules (AGENTS.md): no gradients, glass, eyebrow labels, emoji icons or generic cards; amber `#e0a84a` only for "waiting for you"; muted red only for errors; keep focus rings; targets at least 32 px high; motion only through the existing tokens and honouring reduced motion.
- JSON shapes are the contract between Rust and TS: snake_case field names, `Install` tagged by `"state"`. Types and wire names are exactly those in spec section 3 and 6.
- Skip build/lint/format of other tasks' files; run only your covering tests plus `cargo fmt` / `pnpm check` as your task says.

## Review Focus

1. An `.md5` list line with `..\..\..\Windows\x`, an absolute path or a symlink out of the repack: it must never be read; the line counts as a failed check, not a crash (Task 1).
2. A huge folder or a symlink loop under the install folder while detecting the executable: the walk stays within depth 4 and 5000 entries and never follows directory symlinks (Task 2).
3. Two quick clicks: LAUNCH SETUP or PLAY twice, CHECK FILES then CANCEL then CHECK FILES: one process / one run at a time, no stuck `Verifying`/`SettingUp` state (Task 3).
4. The game is removed from the queue (or the app is quit) while a check or a play session runs: the entry is forgotten or the time saved, no orphan task keeps hashing (Task 3).
5. A paths-with-spaces and non-ASCII install folder and exe name through Wine and Proton specs (arguments are a list, not a shell string) (Task 2).

---

### Task 1: Library types, store, repack layout and MD5 check

**Review:** per-task — persisted format and path-escape safety

**Files:**
- Create content in: `crates/fitgal-core/src/library/store.rs`, `layout.rs`, `md5.rs`; modify `mod.rs`
- Modify: `crates/fitgal-core/Cargo.toml` (add `md-5`), `Cargo.lock`
- Skeleton (the controller already added `pub mod library;` to `lib.rs`, a `library/mod.rs` declaring every module, and `//!`-only stubs for each file): you fill `mod.rs` (types), `store.rs`, `layout.rs`, `md5.rs`; do NOT edit `exe.rs`, `installdirs.rs`, `runner.rs`, `cover.rs`, `manager.rs`.

**Interfaces:**
- Produces (spec section 3, exact): `LibraryEntry` (`Default`, `Serialize`, `Deserialize`, `Clone`, `PartialEq`), `Install` (tagged `state`, snake_case; `fn for_saving(&self) -> Install` mapping `Verifying` to `NotChecked` and `SettingUp { checked }` to `Ready { checked }`), `LibraryView`, `RepackView { setup_name: String, checksum_files: u32 }`, `LibraryEvent`, `LibraryError` (thiserror; variants at least `NotInstalled`, `NoExecutable`, `InvalidPath(String)`, `NoRunner(String)`, `Io(String)`, `UnknownGame`).
- Produces: `store::{LIBRARY_FILE, load_library(dir: &Path) -> Result<HashMap<GameId, LibraryEntry>, StoreError>, save_library(dir: &Path, games: &HashMap<GameId, LibraryEntry>) -> Result<(), StoreError>}`; reuse `store::write_atomic` and `StoreError` from `crates/fitgal-core/src/store/`. A bad file is renamed `library.json.bad` and an empty map returned.
- Produces: `layout::{Repack { root: PathBuf, setup: PathBuf, md5_dir: Option<PathBuf> }, find_repack(search_dirs: &[PathBuf]) -> Option<Repack>}` (spec 4.1).
- Produces: `md5::{Md5Entry { hash: String, path: String }, parse_md5_list(text: &str) -> Vec<Md5Entry>, Check { path: PathBuf, expected: String, optional: bool }, plan_checks(repack: &Repack) -> Result<(Vec<Check>, Vec<String>), LibraryError>` (second value: lines refused for escaping the root, as `bad_lines`), `CheckReason { Mismatch, Missing, Unreadable, Refused }`, `VerifyOutcome { checked: u32, bad: Vec<(PathBuf, CheckReason)>, cancelled: bool }`, `verify(checks: &[Check], on_progress: &mut dyn FnMut(u8), cancel: &AtomicBool) -> VerifyOutcome`, `failure_message(outcome: &VerifyOutcome) -> String`}` (spec 4.2).

- [ ] **Step 1: Write failing tests** in each file's `mod tests` with real temp dirs (`tempfile`): `parse_md5_list` (uppercase hash, ` *` marker, backslash paths, comments `;`/`#`, blank, junk line skipped); `find_repack` (setup in the root, in a sub-folder, `SETUP.EXE` case, `MD5` vs `md5`, no setup gives `None`, first dir wins); `plan_checks` (path relative to root and to the MD5 folder, `..\x` from MD5 folder resolves to root, `..\..\x`, an absolute path and `/etc/passwd` give refused lines and are never in the checks, `fg-optional-b.bin` marked optional); `verify` (all ok and progress ends at 100, one mismatch, one missing, an optional missing is not bad, cancel set before the call returns `cancelled: true`, a 3 MiB file is hashed across several reads); `failure_message` ("fg-02.bin differs; fg-05.bin is missing; and 4 more"); store (round trip, every `Install` state through `for_saving`, an unknown `state` string loads as `NotChecked`, a corrupt file is set aside and gives an empty map, a missing file gives an empty map).
- [ ] **Step 2: Run** `cd crates/fitgal-core && cargo test library::` and see them fail to compile or fail.
- [ ] **Step 3: Implement** the interfaces above. `verify` reads in 1 MiB chunks and reports a percent of total existing bytes at most once per percent change. Paths are normalised lexically (no `canonicalize`, no symlink following for the check; also refuse a check whose final path is a symlink pointing outside the root: compare `std::fs::canonicalize` of the file against the canonical root before opening, and treat a failure to canonicalise as `Unreadable`). Hash compare ignores case. Add `md-5` to `Cargo.toml`.
- [ ] **Step 4: Run** `cargo test -p fitgal-core library::`; `cargo fmt`; `cargo clippy -p fitgal-core --all-targets -- -D warnings`. Expect PASS and clean.
- [ ] **Step 5: Commit** explicit paths: `git add crates/fitgal-core/src/library crates/fitgal-core/src/lib.rs crates/fitgal-core/Cargo.toml Cargo.lock && git commit -m "feat(library): types, library.json store, repack layout and MD5 check"`.

---

### Task 2: Executable ranking, install-folder detection, runner specs, cover helpers

**Review:** per-task — process spawning and path handling

**Files:**
- Create content in: `crates/fitgal-core/src/library/exe.rs`, `installdirs.rs`, `runner.rs`, `cover.rs` (stubs exist; do not edit `mod.rs`).
- Test: the same files' `mod tests`.

**Interfaces:**
- Consumes: nothing from Task 1 except `LibraryError` (use your own small error enums inside your files and convert at the manager; do not import Task 1 types, so the tasks stay parallel).
- Produces: `exe::rank_executables(folder: &Path, game_name: &str) -> Vec<PathBuf>` (spec 4.5; at most 8; depth 4; 5000 entries; never follows directory symlinks).
- Produces: `installdirs::{new_install_dirs(roots: &[PathBuf], since: SystemTime) -> Vec<PathBuf>, pick_install_folder(candidates: &[PathBuf], game_name: &str) -> Option<PathBuf>}` (spec 4.4, including the excluded system folder names).
- Produces: `runner::{RunnerOptions { wine_prefix: Option<PathBuf>, proton_path: Option<PathBuf> }, Runner { Direct, Wine { wine: PathBuf, prefix: PathBuf }, Proton { proton: PathBuf, prefix: PathBuf } }, RunnerError { NoRunner, ProtonMissing }` (Display = the plain messages of spec 4.3`), choose_runner(options: &RunnerOptions, is_windows: bool, lookup: &dyn Fn(&str) -> Option<PathBuf>, default_prefix: &Path) -> Result<Runner, RunnerError>, RunSpec { program: PathBuf, args: Vec<OsString>, env: Vec<(String, OsString)>, cwd: PathBuf }, RunSpec::for_program(runner: &Runner, exe: &Path, home: Option<&Path>) -> RunSpec, install_roots(runner: &Runner, program_files: &[PathBuf]) -> Vec<PathBuf>, ExitInfo { code: Option<i32> }, trait ProcessRunner: Send + Sync { fn run(&self, spec: RunSpec) -> BoxFuture<'static, io::Result<ExitInfo>>; }, TokioRunner` (spawns with `tokio::process::Command`, `env`, `current_dir`, stdin/out/err null, no `kill_on_drop`, creates the prefix dir first when the spec says so via a `prepare: Option<PathBuf>` field on `RunSpec`).
- Produces: `cover::{COVER_EXTENSIONS, find_cover(dirs: &[PathBuf]) -> Option<PathBuf>, import_cover(src: &Path, covers_dir: &Path, game: &str) -> Result<String, CoverError>` (returns the stored file name`), remove_cover(covers_dir: &Path, file_name: &str) -> io::Result<()>, cover_data_url(covers_dir: &Path, file_name: &str) -> Result<String, CoverError>, CoverError { NotAnImage, TooLarge, NotAFile, Io(String) }}` (spec 4.6).

- [ ] **Step 1: Write failing tests** with temp dirs: exe (blocklist names, `redist` folder skipped, name match beats size, larger beats smaller, shallow beats deep, case-insensitive `.EXE`, cap of 8, a directory symlink loop does not hang, spaces and non-ASCII names kept); installdirs (only folders newer than `since - 5 s`, `Common Files` excluded, name match chosen, two unrelated candidates give `None`, one unrelated candidate is chosen); runner (`choose_runner` for Windows, Proton set, Proton folder without `proton`, wine64 before wine, none, default prefix used when unset; `RunSpec` for Direct, Wine and Proton with the exact args/env of spec 4.3; a path with spaces stays a single argument; `install_roots` for each runner); `TokioRunner` with a real temp shell script as the "program" (exit code 3 returned, cwd respected, env visible; guarded `#[cfg(unix)]`); cover (find by stem and case, wrong extension ignored, import copies and replaces an older extension, 8 MiB+1 is `TooLarge`, a directory is `NotAFile`, `data:image/png;base64,` prefix and decodes back).
- [ ] **Step 2: Run** `cargo test -p fitgal-core library::` and see the new tests fail.
- [ ] **Step 3: Implement** the interfaces. `since - 5 s` is saturating. The Proton client path is `<home>/.steam/steam` when it exists, else `<home>/.local/share/Steam`; with no home, the variable is omitted.
- [ ] **Step 4: Run** the covering tests, `cargo fmt`, `cargo clippy -p fitgal-core --all-targets -- -D warnings`; clean.
- [ ] **Step 5: Commit** explicit paths: `git commit -m "feat(library): executable ranking, install-folder detection, runner specs, cover helpers"`.

---

### Task 3: The library actor

**Review:** per-task — concurrency

**Files:**
- Fill: `crates/fitgal-core/src/library/manager.rs` (also add `mod manager_tests` as `manager_tests.rs` beside it if the file would exceed about 700 lines).
- Modify: `crates/fitgal-core/src/library/mod.rs` only to re-export `spawn_library, LibraryConfig, LibraryOptions, LibraryHandle`.

**Interfaces:**
- Consumes: everything from Tasks 1 and 2 (names as listed there).
- Produces (spec 5), in `manager.rs`: `LibraryOptions { verify_after_extract: bool, wine_prefix: Option<PathBuf>, proton_path: Option<PathBuf> }` (`Default`: verify on, rest `None`), `LibraryConfig { data_dir: PathBuf, runner: Arc<dyn ProcessRunner>, options: LibraryOptions, is_windows: bool, lookup: Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>, home: Option<PathBuf>, program_files: Vec<PathBuf> }`, `spawn_library(config) -> Result<LibraryHandle, StoreError>` (async, loads `library.json`), and `LibraryHandle` (Clone) with async methods, all returning `Result<_, LibraryError>`:
  `probe(game: GameId, folder: PathBuf, name: String)`, `verify(game, folder)`, `cancel_verify(game)`, `install_anyway(game)`, `launch_setup(game, folder, name)`, `mark_installed(game)`, `set_install_folder(game, folder: PathBuf, name: String)`, `set_executable(game, path: PathBuf)`, `clear_executable(game, name: String)`, `play(game)`, `set_cover(game, path: PathBuf)`, `clear_cover(game)`, `cover(game) -> Option<String>` (data URL), `set_options(LibraryOptions)`, `forget(game)`, `snapshot() -> Vec<LibraryView>`, `subscribe() -> broadcast::Receiver<LibraryEvent>`, `shutdown()`. Methods that validate (`set_install_folder`, `set_executable`, `set_cover`) report the validation error; the others only fail with a closed-channel error.

- [ ] **Step 1: Write failing tests** (tokio `start_paused` where time matters, a `FakeRunner` implementing `ProcessRunner` that records specs and returns a chosen exit after an optional delay; real temp dirs for repack fixtures): verify to `Ready { checked: true }`; a mismatching file gives `VerifyFailed`; no MD5 folder gives `Ready { checked: false }`; progress events coalesced and ending at 100; cancel returns `NotChecked` and the hashing thread stops (outcome ignored); second `verify` while running is ignored; `install_anyway` from `VerifyFailed`; `launch_setup` runs the fake with the setup path, state `SettingUp`, exit 0 then new-folder detection picks a folder created in the fake prefix root and an exe, exit 3 gives `SetupFailed`; no runner gives `SetupFailed` with the plain message; second `launch_setup` while running ignored; `mark_installed`; `set_install_folder` rejects a missing path and a file; `set_executable` rejects a non-exe and sets `executable_chosen`, and a later `set_install_folder` keeps a chosen exe that still exists and replaces a detected one; `play` adds elapsed seconds (paused time) and `last_played`, second `play` ignored while playing, `play` without executable errors `NoExecutable`; `forget` removes the entry, deletes its cover file and cancels a check; `shutdown` adds elapsed play time of a running session and saves; reload from `library.json` maps `Verifying` to `NotChecked` and `SettingUp` to `Ready`; `probe` sets `repack` and `candidates` and picks up `cover.png` from the repack root.
- [ ] **Step 2: Run** `cargo test -p fitgal-core library::manager` and see them fail.
- [ ] **Step 3: Implement.** One task owns all entries (mpsc command channel, broadcast events), the pattern of `queue/manager.rs`; the hashing runs in `spawn_blocking` with an `Arc<AtomicBool>` cancel flag and sends results back on an internal channel tagged with a run number (a cancelled or forgotten run's result is dropped). Setup and play processes run in spawned tasks that report on the same internal channel. The progress ticker is the 250 ms coalescing of queue extraction progress; follow it. State changes save `library.json` through `store::save_library` (not on progress, not on `playing`). Events: `Changed(view)` after every change, `Removed`, `VerifyProgress`.
- [ ] **Step 4: Run** `cargo test -p fitgal-core library::`, `cargo fmt`, `cargo clippy -p fitgal-core --all-targets -- -D warnings`; PASS and clean.
- [ ] **Step 5: Commit**: `git commit -m "feat(library): the library actor (verify, setup, install folder, play time, cover)"`.

---

### Task 4: App shell wiring: settings, commands, bridge, shutdown

**Files:**
- Modify: `crates/fitgal-core/src/store/settings.rs` (3 fields), `src-tauri/src/{settings.rs,setup.rs,state.rs,commands.rs,bridge.rs,shutdown.rs,main.rs,notify.rs}`, `src-tauri/build.rs`, `src-tauri/capabilities/default.json`.
- Test: the files' own `mod tests`.

**Interfaces:**
- Consumes: Task 3's `LibraryHandle`, `LibraryEvent`, `LibraryView`, `spawn_library`, `LibraryConfig`, `LibraryOptions`.
- Produces (spec section 6, exact): `Settings` gains `verify_after_extract: bool` (default `true`), `wine_prefix: Option<PathBuf>`, `proton_path: Option<PathBuf>`; the settings owner forwards them to `LibraryHandle::set_options` the way it forwards the extraction options; commands `library_snapshot() -> Vec<LibraryView>`, `library_probe(game_id)`, `library_verify(game_id)`, `library_cancel_verify(game_id)`, `library_install_anyway(game_id)`, `library_launch_setup(game_id)`, `library_mark_installed(game_id)`, `library_set_install_folder(game_id, folder)`, `library_set_executable(game_id, path)`, `library_clear_executable(game_id)`, `library_play(game_id)`, `library_set_cover(game_id, path)`, `library_clear_cover(game_id)`, `library_cover(game_id) -> Option<String>`; webview event `library-event` (payload = serialised `LibraryEvent`) plus `library-resync` on lag; errors map through `AppError` (`unknown_game`, `not_extracted`, plus the library errors' codes).

- [ ] **Step 1: Write failing tests**: settings defaults and a file without the new fields loads with defaults; a pure `fn library_triggers(previous: Option<&Extraction>, event: &QueueEvent, verify_after_extract: bool) -> Vec<LibraryAction>` in `bridge.rs` returning `Probe`/`Verify`/`Forget` per spec 6 (verify only on the running-to-done edge and only when the setting is on; probe for any done game; forget on removal); `library_notice` for a finished check ("Ready to install" / "Files do not match", no paths) respecting the notifications setting; command helper `require_extracted(game: &GameView) -> Result<(), AppError>`.
- [ ] **Step 2: Run** `cargo test --workspace library` / the named tests and see failures.
- [ ] **Step 3: Implement** the wiring: `start_core` spawns the library with `TokioRunner`, `is_windows = cfg!(windows)`, a `which`-style `lookup` walking `PATH` (reuse the function the extraction detection uses if it is public, else a small shared one), `home` from `directories::UserDirs`/`BaseDirs`, `program_files` from the `ProgramFiles`/`ProgramFiles(x86)` environment variables (empty on Linux). Startup sends `Probe` for each game of the first snapshot. Add the commands to `generate_handler!`, `build.rs` and the capability file like the existing ones. Shutdown order: queue first, library after.
- [ ] **Step 4: Run** `cd /…-library && cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`; all green.
- [ ] **Step 5: Commit**: `git commit -m "feat(app): library settings, commands, events and shutdown"`.

---

### Task 5: Frontend data layer

**Files:**
- Modify: `src/lib/api.ts` (types `Install`, `LibraryView`, `RepackView`, `LibraryEvent`, the three settings fields, one function per command of Task 4, `onLibraryEvent`, `onLibraryResync`), `src/lib/settingsForm.ts` (the three fields), `src/lib/settingsForm.test.ts`.
- Create: `src/lib/library.svelte.ts` (store keyed by game id: `libraryStore.views`, `startLibrary()`, reducer `applyLibraryEvent(map, event)` exported pure), `src/lib/library.ts` (pure: `libraryLine(view, extractionDone)`, `installActions(view, extractionDone)`, `formatPlayTime(seconds)`, `formatLastPlayed(unixSeconds, nowSeconds)`), tests `src/lib/library.test.ts`.

**Interfaces:**
- Consumes: Task 4's command and event names (spec section 6, exact; JS passes camelCase args, e.g. `gameId`).
- Produces: `installActions(view: LibraryView | undefined, extractionDone: boolean): InstallActionSet` where `InstallActionSet = { stage: 'hidden' | 'not_checked' | 'verifying' | 'verify_failed' | 'ready' | 'setting_up' | 'setup_failed' | 'installed'; primary: ActionId | null; secondary: ActionId[]; }` and `ActionId = 'check' | 'cancel_check' | 'check_again' | 'install_anyway' | 'launch_setup' | 'i_installed' | 'i_finished' | 'play' | 'choose_folder' | 'change_exe' | 'set_cover' | 'clear_cover'`; `libraryLine(view, extractionDone): { text: string; tone: 'amber' | 'neutral' | 'none' } | null`.

- [ ] **Step 1: Write failing tests** (vitest): `installActions` for every state with and without a repack (no repack: no `check`, only `i_installed`), `installed` without folder gives `choose_folder` primary, `play` absent without an executable; `libraryLine` for ready (amber `ready to install`), `setting_up` (`installing`), installed (`installed` and `installed · 3 h played`), playing (`playing`), hidden when extraction is not done; `formatPlayTime` (0 gives `not played`, 59 s gives `<1 min`, 3720 gives `1 h 2 min`, 100 h gives `100 h`), `formatLastPlayed` (just now, minutes, hours, days, a date after 30 days); `applyLibraryEvent` for `Changed`, `Removed`, and ignoring `VerifyProgress` for an unknown game; the settings form round trip with the three new fields (empty string for a path becomes `null`).
- [ ] **Step 2: Run** `pnpm test` (the named files) and see failures.
- [ ] **Step 3: Implement** with the same style as `queue.svelte.ts` (rune store, event listeners, resync). `VerifyProgress` updates `install.percent` of a `verifying` view.
- [ ] **Step 4: Run** `pnpm check && pnpm test`; clean.
- [ ] **Step 5: Commit**: `git commit -m "feat(ui): library data layer"` (explicit paths).

---

### Task 6: Frontend components

**Files:**
- Create: `src/lib/components/InstallPanel.svelte`
- Modify: `src/lib/components/FocusPanel.svelte` (mount `InstallPanel` under the extraction line; small insertion), `src/lib/components/Cover.svelte` (optional `src` data URL), `src/lib/components/Sidebar.svelte` (the `libraryLine` replacing the extraction word when extraction is done; cover in the tile), `src/lib/components/SettingsView.svelte` and `src/styles/*` as needed, `src/App.svelte` (start the library store).

**Interfaces:**
- Consumes: Task 5's `installActions`, `libraryLine`, formatters, store and api calls.
- Produces: nothing for later tasks.

- [ ] **Step 1: Build** `InstallPanel.svelte` exactly per spec section 7 (state to controls via `installActions`; the dialog plugin's `open()` for folder, exe and image pickers with the image filter `png jpg jpeg webp gif bmp` and exe filter `exe`; the executable menu lists `candidates` plus "Browse..."; errors from commands go through the existing `ErrorStrip`/error pattern). Cover: fetch with `libraryCover(gameId)` when `has_cover` flips, cache per game in the store.
- [ ] **Step 2: Wire** FocusPanel, Cover, Sidebar, SettingsView (group **Windows games**: switch "Check files after extracting"; on Linux only: Wine folder and Proton folder with folder pickers, an empty-field note each, and a clear button) and App. Keep the diff in FocusPanel/Sidebar minimal (another branch edits them): insertions, no reformatting.
- [ ] **Step 3: Run** `pnpm check && pnpm test`; 0 errors and green. Component-level behaviour that is not pure stays covered by the live check.
- [ ] **Step 4: Apply the UI checklist by hand** (AGENTS.md "UI" and Global Constraints) and fix what it finds: ready state is the only amber, failures muted red, 32 px targets, visible focus, keyboard path through the panel, reduced motion respected, no new colours outside tokens.
- [ ] **Step 5: Commit**: `git commit -m "feat(ui): install panel, covers, library line and Windows games settings"`.

---

### Task 7: Requirements and docs

**Files:**
- Modify: `docs/requirements/2026-11-21-fitgal-dl-requirements.md` (Phase 3 row, B6, B7 marked "Specified and built" with the as-implemented summary and the spec path; new §5.7 Library and install with FR-37 onward, one line per spec decision D1 to D12), `docs/specs/2026-11-24-ui-library.md` only if the panel changes a documented rule.

- [ ] **Step 1:** Write the edits in the style of the Phase 2 and B3/B4 entries. **Step 2:** commit `docs: requirements for library and install`.

---

## Waves

- Wave 1 (parallel, separate worktrees): Tasks 1, 2, 5.
- Wave 2 (parallel): Task 3 (needs 1, 2), Task 6 (needs 5).
- Wave 3: Task 4 (needs 3). Wave 4: Task 7.
- Then: merge `develop` into the branch, full checks, live check, `sdd-final-reviewer`, one fix round with `sdd-rereviewer`, merge.
