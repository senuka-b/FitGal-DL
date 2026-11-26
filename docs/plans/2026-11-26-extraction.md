# Extraction (Phase 2) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Unpack a game's archives with 7-Zip/unrar when every file is downloaded, with progress, typed failures, passwords, cancel/retry, restart safety, an output-target setting and a per-game cleanup switch.

**Architecture:** A new `extract` module in `fitgal-core` (pure parsing, an `Extractor` trait with a `tokio::process` implementation, a `run_extraction` orchestrator, one file that deletes) is driven by the existing queue manager task, which stores an `Extraction` state per `Game`, persists it, and publishes it in `GameView`. The Tauri shell forwards settings and commands; Svelte shows a second status layer on `Done` games.

**Tech Stack:** Rust 2024, tokio (`process`, `io-util`), `futures` (`BoxFuture`), `fs4` (free space), Tauri 2, Svelte 5 + TS + vitest.

**Spec:** `docs/specs/2026-11-26-extraction.md` (requirements §5.6, FR-25 to FR-36). Read it first; it is binding.

## Global Constraints

- Worktree `/home/senuka/Documents/Code/fitgal-extraction`, branch `feature/extraction`. NEVER edit `/home/senuka/Documents/Code/FitGal-DL`. Use absolute paths; run bash with `cwd` set to the worktree.
- Every cargo command: `CARGO_INCREMENTAL=0 CARGO_TARGET_DIR=/home/senuka/Documents/Code/FitGal-DL/target cargo ...` (one shared target dir, disk is tight).
- Rust style (AGENTS.md): `//!` doc on every module, `///` on public items, `thiserror`, `tracing`, no `unwrap`/`expect` outside tests, small functions, readable for a Rust learner. Tests: names describe behavior.
- Never name the private reference tool/project in any tracked file or commit message. Never commit `.superpowers/`, `AGENTS.md`, `CLAUDE.md`, `guide.html`, `OVERNIGHT-*.md`. Commit by explicit path.
- Process spawning: `tokio::process::Command`, argument list only, never a shell; stdin always piped and closed or written; `kill_on_drop(true)`. A password is never in argv, logs or `Debug` output (`Password` newtype).
- Deleting: only through `extract/fs_ops.rs` (spec 4.7).
- No `rar` binary exists on the machine (`/usr/bin/7z` 7-Zip 26.06 and `/usr/bin/unrar` exist): test fixtures are `.7z` multi-volume (`7z a -v1m`), `.7z` with `-mhe=on -pSECRET`, and `.zip`, built in a temp dir at test time, tests skip (return early with an `eprintln!`) when `7z` is not on `PATH`. Never download anything.
- Serialization names are file format: snake_case, exactly as the Model section of the spec.
- Colour: `--st-extracting: #e58fb0`. Words: `extracting · 42%`, `extracted`, `extraction failed`, `needs password`, `extraction interrupted`.

## Review Focus

- A part deleted or truncated on disk after download but before extraction (`MissingParts`, nothing runs).
- A file name in the game that is `../x.7z.001` or has path separators: `archive_sets` and `fs_ops` must never reach outside the game folder.
- Two games extracting at once, then app shutdown mid-run: children killed, state saved `Interrupted`, no hang.
- Removing a game while it extracts (cancels first, no orphan staging folder).
- `extracted` already exists from an earlier run (replaced only after success; a failed rerun keeps the old one).

## Task 1: Extract types, archive sets, tool detection

**Files:**
- Create: `crates/fitgal-core/src/extract/mod.rs`, `sets.rs`, `detect.rs`, and empty placeholder modules `output.rs`, `fs_ops.rs`, `tool.rs`, `run.rs`, `fake.rs` (each just a `//!` doc line so later tasks only fill them)
- Modify: `crates/fitgal-core/src/lib.rs` (`pub mod extract;` plus its doc line)

**Interfaces — Produces** (`extract::`):
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)] #[serde(rename_all="snake_case")]
pub enum ExtractFailure { NoExtractor, NeedsPassword, WrongPassword, MissingParts, NotEnoughSpace, Corrupt, Io, Other }
#[derive(.., Default)] #[serde(rename_all="snake_case")]
pub enum ExtractTarget { #[default] Subfolder, InPlace }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] #[serde(tag="state", rename_all="snake_case")]
pub enum Extraction { NotStarted, Extracting { percent: u8 }, Interrupted, Done { archives_removed: bool }, Failed { reason: ExtractFailure, message: String } }
impl Extraction { pub fn for_saving(&self) -> Extraction  /* Extracting -> Interrupted, others clone */ }
#[derive(Clone, PartialEq, Eq)] pub struct Password(String); // Debug prints `Password(..)`
impl Password { pub fn new(text: String) -> Password; pub fn expose(&self) -> &str }
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum ToolKind { SevenZip, Unrar }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct ToolRef { pub kind: ToolKind, pub path: PathBuf }
// sets.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum ArchiveKind { Rar, SevenZip, Zip }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct ArchiveSet { pub kind: ArchiveKind, pub first: String, pub files: Vec<String>, pub missing: Vec<u32> }
pub fn archive_sets(filenames: &[String]) -> Vec<ArchiveSet>   // sorted by `first`, case-insensitive
// detect.rs
#[derive(Debug, Clone, Default, PartialEq, Eq)] pub struct Tools { pub seven_zip: Option<PathBuf>, pub unrar: Option<PathBuf> }
pub fn find_tools(path_dirs: &[PathBuf], windows: bool, is_file: &dyn Fn(&Path) -> bool) -> Tools
pub fn find_tools_on_system() -> Tools   // PATH split, cfg!(windows), Path::is_file
impl Tools { pub fn for_set(&self, kind: ArchiveKind) -> Option<ToolRef> } // Rar: 7-Zip else unrar; others: 7-Zip only
```
`files` lists the volumes that are present, in volume order; `first` is the lowest present volume's name; `missing` lists volume numbers absent from `1..=max` (for `.rar` + `.rNN` the `.rar` is volume 1, `.r00` volume 2). Name rules and case-insensitivity per spec 4.2. Names containing `/`, `\` or starting with `..` are ignored (never part of a set).

- [ ] **Step 1: Write failing tests** in `sets.rs` and `detect.rs` and `mod.rs` test modules: `groups_part_rar_volumes`, `reports_missing_middle_volume` (`g.part01.rar`, `g.part03.rar` → missing `[2]`), `handles_unpadded_and_three_digit_part_numbers`, `groups_old_style_rar_and_r00`, `groups_7z_numbered_volumes`, `lone_zip_7z_and_rar_are_single_sets`, `ignores_non_archives_and_optional_bins`, `ignores_names_with_path_separators`, `matches_case_insensitively`, `two_sets_in_one_game_sort_by_first_name`; detect: `finds_7z_before_7zz_on_path_order`, `windows_looks_in_program_files_7zip` (`C:\Program Files\7-Zip\7z.exe`, `C:\Program Files (x86)\7-Zip\7z.exe`; `UnRAR.exe` in `C:\Program Files\WinRAR`), `linux_never_looks_at_windows_folders`, `rar_uses_unrar_when_no_7zip`, `zip_needs_7zip`; mod: `for_saving_turns_extracting_into_interrupted`, `extraction_serializes_with_state_tag` (`{"state":"failed","reason":"needs_password","message":"x"}`), `password_debug_never_shows_the_text`.
- [ ] **Step 2:** `cargo test -p fitgal-core extract::` → FAIL (items missing).
- [ ] **Step 3:** Implement the items above. Candidate names, in order: 7-Zip `7z`, `7zz`, `7za`, `7zr` (+ `.exe` on Windows); unrar `unrar` (+ `UnRAR.exe` on Windows). `unrar-free` is never accepted.
- [ ] **Step 4:** `cargo test -p fitgal-core extract::` → PASS; `cargo clippy -p fitgal-core --all-targets -- -D warnings`; `cargo fmt`.
- [ ] **Step 5:** Commit `feat(extract): add extraction types, archive sets and tool detection` (explicit paths).

## Task 2: Tool output parsing

**Files:** Modify `crates/fitgal-core/src/extract/output.rs` (tests inline).

**Interfaces — Consumes:** `ExtractFailure`, `ToolKind`. **Produces:**
```rust
pub fn parse_percent(chunk: &str) -> Option<u8>            // last `NN%` (1-3 digits, <=100) in a chunk; `\r` separated redraws
pub fn parse_unpacked_size(listing: &str) -> Option<u64>   // sum of `Size = N` lines after the first line made only of dashes (>=10); ignores `Packed Size`/`Physical Size`; None if no entries section
pub fn classify(tool: ToolKind, exit_code: Option<i32>, output: &str, password_given: bool) -> Option<ExtractFailure> // None = success
pub fn failure_message(reason: ExtractFailure, detail: &str) -> String   // plain words; detail = last 3 non-empty output lines, appended for Other/Corrupt/Io
pub fn last_lines(output: &str, count: usize) -> String
```
`classify` follows the table in spec 4.4 exactly. 7-Zip exit 0 → success; 1 → success unless output contains `CRC Failed`/`Data Error`/`Headers Error`; 2 and others → by text, else `Other`; 255 with `Enter password` → `NeedsPassword`. unrar exit 0 success; 3 → Corrupt; 5 → NotEnoughSpace; 11 → `WrongPassword` if `password_given` else `NeedsPassword`; others `Other`. Text rules are case-insensitive. `Wrong password` with `password_given == false` → `NeedsPassword`.

- [ ] **Step 1: Failing tests** with these real captures: percent: `"  0% 1 Open"`→`Some(0)`, `"\r 42% 3 - src/a.bin"`→`Some(42)`, `" 5%\r 17%\r 99%"`→`Some(99)`, `"Everything is Ok"`→`None`, `"150%"`→`None`. Size: the real `7z l -slt` text of the two-file archive (entries `Size = 0` folder, `3145728`, `2097152`; header `Physical Size = 3147100`, split block `Size = 3147100`) → `Some(5242880)`. Classify: `Unexpected end of archive` exit 2 → MissingParts; `Missing volume` → MissingParts; `Enter password:` + `Break signaled` exit 255 → NeedsPassword (and WrongPassword is never returned when no password given); `ERROR: Wrong password` with password → WrongPassword; `Data Error in 'x'` → Corrupt; `CRC Failed` exit 2 → Corrupt; `There is not enough space on the disk` → NotEnoughSpace; exit 1 with `Warning: Some files` and no CRC text → None; exit 2 with unknown text → Other; unrar 5 → NotEnoughSpace, 11 without/with password.
- [ ] **Step 2:** run → FAIL. **Step 3:** implement. **Step 4:** run → PASS, clippy, fmt. **Step 5:** Commit `feat(extract): parse tool progress, listings and errors`.

## Task 3: `fs_ops` — the only code that deletes

**Review:** per-task — destructive operation

**Files:** Modify `crates/fitgal-core/src/extract/fs_ops.rs` (tests inline, use `tempfile`).

**Interfaces — Consumes:** `ExtractTarget`. **Produces:**
```rust
pub const STAGING_DIR: &str = "extracted.partial";
pub const OUTPUT_DIR: &str = "extracted";
#[derive(Debug, Clone, PartialEq, Eq)] pub struct Snapshot(HashSet<OsString>);   // top-level entry names of a folder
pub fn snapshot(folder: &Path) -> io::Result<Snapshot>
pub fn output_dir(folder: &Path, target: ExtractTarget) -> PathBuf       // Subfolder: folder/extracted.partial; InPlace: folder
pub fn prepare_staging(folder: &Path) -> io::Result<PathBuf>             // removes a stale staging dir, creates it
pub fn publish_staging(folder: &Path) -> io::Result<()>                  // removes old `extracted`, renames staging -> extracted
pub fn discard_staging(folder: &Path) -> io::Result<()>                  // removes staging if present (missing is Ok)
pub fn discard_new_entries(folder: &Path, before: &Snapshot, keep: &[String]) -> io::Result<()> // InPlace failure: removes top-level entries not in `before` and not named in `keep`
pub fn delete_archives(folder: &Path, names: &[String]) -> io::Result<usize> // removes those files; returns how many existed
pub fn remove_output_dir(folder: &Path) -> io::Result<()>                // `extracted` and staging (Remove with delete files)
```
Rules (spec 4.7): `folder` must be absolute and not a root; every path handled is a direct child of `folder` (names with a separator, `..`, empty or absolute are refused with `ErrorKind::InvalidInput` and nothing is deleted); a symlink is removed as a link and never followed; missing targets are `Ok`. `keep` holds the tracked file names (archive parts) so in-place cleanup never removes them.

- [ ] **Step 1: Failing tests:** `prepare_staging_replaces_a_stale_folder`, `publish_staging_replaces_the_old_output_only_after_the_rename_source_exists` (no staging → `Err`, old `extracted` untouched), `discard_staging_ignores_a_missing_folder`, `discard_new_entries_removes_only_what_appeared_after_the_snapshot`, `discard_new_entries_keeps_tracked_archive_names`, `delete_archives_refuses_path_separators_and_deletes_nothing` (names `["a.7z.001","../x"]` → Err and `a.7z.001` still exists), `delete_archives_refuses_dot_dot_and_absolute_names`, `delete_archives_removes_a_symlink_without_touching_its_target`, `delete_archives_counts_only_files_that_existed`, `refuses_a_relative_or_root_folder`, `remove_output_dir_removes_both_extracted_and_staging`, `never_deletes_the_game_folder_itself`. Symlink tests `#[cfg(unix)]`.
- [ ] **Step 2:** run → FAIL. **Step 3:** implement with `std::fs` (these are short blocking calls; callers use `spawn_blocking`). A shared private `child_of(folder, name) -> io::Result<PathBuf>` does every name check; every delete goes through it. **Step 4:** PASS, clippy, fmt. **Step 5:** Commit `feat(extract): add the file operations that stage and delete`.

## Task 4: `Extractor` trait, `ToolExtractor`, fake

**Review:** per-task — process spawning

**Files:** Modify `crates/fitgal-core/Cargo.toml` (`fs4` latest 1.x with default features; tokio features add `process`; keep `io-util`), `extract/mod.rs` (trait + job types), `extract/tool.rs`, `extract/fake.rs`; Create `crates/fitgal-core/tests/extract_tool.rs` (integration with real 7z).

**Interfaces — Consumes:** `output::{parse_percent, parse_unpacked_size, classify, failure_message}`, `Tools`, `ToolRef`, `Password`. **Produces** (in `mod.rs`):
```rust
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)] #[error("{message}")]
pub struct ExtractError { pub reason: ExtractFailure, pub message: String }
pub struct ExtractJob { pub tool: ToolRef, pub first_volume: PathBuf, pub output_dir: PathBuf, pub password: Option<Password> }
pub trait Extractor: Send + Sync {
    fn tools(&self) -> Tools;
    fn unpacked_size<'a>(&'a self, tool: &'a ToolRef, first_volume: &'a Path, password: Option<&'a Password>) -> BoxFuture<'a, Result<Option<u64>, ExtractError>>;
    fn extract(&self, job: ExtractJob, progress: mpsc::UnboundedSender<u8>, cancel: CancellationToken) -> BoxFuture<'_, Result<(), ExtractError>>;
    fn free_space(&self, path: &Path) -> io::Result<u64>;
}
pub struct ToolExtractor;                 // real; `ToolExtractor::new()`; tools() = find_tools_on_system() each call
// fake.rs, `#[cfg(test)] pub(crate)`: FakeExtractor with scriptable behaviour
pub struct FakeExtractor { /* Arc<Mutex<..>> inside; Clone */ }
impl FakeExtractor { pub fn new() -> Self; pub fn with_tools(Tools) -> Self; pub fn fail_with(&self, ExtractFailure); pub fn set_free_space(&self, u64); pub fn set_unpacked_size(&self, Option<u64>); pub fn calls(&self) -> Vec<ExtractJobRecord>; pub fn hold_until_cancelled(&self) /* extract waits for the token then returns Cancelled-as-Err? see below */; pub fn percents(&self, Vec<u8>) }
```
Cancel semantics: `extract` returns `Err(ExtractError{ reason: ExtractFailure::Other, message: "cancelled" })`? No: the cancel is observed by the caller's token; `extract` returns `Err` with message `cancelled` and the runner checks `cancel.is_cancelled()` first, so an error after a cancel is always treated as a cancel.

`ToolExtractor` rules: 7-Zip extract args exactly `x -bsp1 -bso1 -bse1 -y -aoa -o<output_dir> -- <first_volume>` (note `-o` directly followed by the path, one argv entry); listing args `l -slt -- <first_volume>` (password via stdin the same way). unrar: `x -idp -y -o+ <-p- | -p> <first_volume> <output_dir>/`. stdin piped; the password (if any) is written plus `\n` then stdin is dropped; with no password stdin is dropped immediately. stdout and stderr are merged by reading both as raw bytes in two tasks into one `mpsc` of chunks; each chunk goes through `parse_percent(String::from_utf8_lossy)` and sends `u8` only when it increased. The full output (capped to the last 64 KiB) is kept for `classify`. `kill_on_drop(true)`; on `cancel.cancelled()` call `child.kill()` then `child.wait()` and return `Err` (message `cancelled`). A spawn error → `ExtractFailure::NoExtractor` with a message naming the path. `free_space` uses `fs4::available_space`.

- [ ] **Step 1: Failing tests.** Unit (`tool.rs`): `sevenzip_extract_args_are_one_entry_per_argument` (test the pure `fn sevenzip_extract_args(&ExtractJob) -> Vec<OsString>`), `unrar_args_use_minus_p_minus_without_password`, `password_is_never_in_args`. Integration `tests/extract_tool.rs` (each test starts with `if which_7z().is_none() { eprintln!("skipped: no 7z"); return; }`, builds fixtures in a tempdir with `7z a`): `extracts_a_multi_volume_7z_and_reports_increasing_percent_ending_at_100`, `extracts_a_zip`, `encrypted_archive_without_password_is_needs_password` (finishes within 10 s, no hang), `encrypted_archive_with_wrong_password_is_wrong_password`, `encrypted_archive_with_right_password_extracts` (password sent on stdin), `missing_volume_is_missing_parts`, `unpacked_size_matches_the_files` (5242880 for the 3 MiB + 2 MiB fixture), `cancel_kills_the_child_and_returns_quickly` (a large-ish random 40 MiB `-mx=9` archive; cancel after first progress; returns < 2 s; afterwards `pgrep -f <unique output dir>` finds nothing), `free_space_of_a_temp_dir_is_positive`. Fake: `fake_records_jobs_and_emits_scripted_percents`.
- [ ] **Step 2:** run → FAIL. **Step 3:** implement. **Step 4:** `cargo test -p fitgal-core extract` + integration → PASS; clippy; fmt. **Step 5:** Commit `feat(extract): run 7-Zip and unrar as child processes behind a trait`.

## Task 5: `run_extraction`

**Review:** per-task — process spawning and destructive operation

**Files:** Modify `extract/run.rs` (tests inline using `FakeExtractor` and `tempfile`), `extract/mod.rs` (re-export).

**Interfaces — Consumes:** everything above. **Produces:**
```rust
pub struct TrackedFile { pub name: String, pub size: Option<u64> }   // size = bytes the queue says the file has
pub struct RunRequest { pub folder: PathBuf, pub files: Vec<TrackedFile>, pub target: ExtractTarget, pub delete_archives: bool, pub password: Option<Password> }
#[derive(Debug, Clone, PartialEq, Eq)] pub enum RunOutcome { Done { archives_removed: bool }, Failed { reason: ExtractFailure, message: String }, Cancelled }
pub async fn run_extraction(extractor: &dyn Extractor, request: RunRequest, progress: mpsc::UnboundedSender<u8>, cancel: CancellationToken) -> RunOutcome
```
Implements spec 4.5 steps 1-8 in order. Details the spec leaves: parts-on-disk check compares `std::fs::metadata(folder/name).len()` with `size` when `size` is `Some`, a mismatch or missing file → `MissingParts`; filesystem calls run in `spawn_blocking`. Space needed = `sum(sizes) * 105 / 100 + 64 MiB` (integer math, saturating); skipped when any listing gives `None`; checked against `free_space(folder)` once for the whole run. Set `i` of `n` reports percent `((i * 100 + p) / n)`, monotonic non-decreasing, finishing `100` on success. A cancel (token cancelled at any await, or an `Err` while the token is cancelled) → cleanup then `Cancelled`. On any failure or cancel: Subfolder → `discard_staging`; InPlace → `discard_new_entries(folder, &snapshot, &all tracked names)`. Cleanup deletes only after full success: names are the `files` of every extracted set (`delete_archives`). `keep` for in-place = every tracked file name.

- [ ] **Step 1: Failing tests (`FakeExtractor`):** `no_tool_found_is_no_extractor_and_creates_nothing`, `no_archive_set_is_other_with_a_no_archives_message`, `missing_volume_number_is_missing_parts_before_any_tool_runs` (fake records zero calls), `truncated_part_on_disk_is_missing_parts`, `not_enough_space_is_checked_before_extracting` (free 10 MiB, unpacked 1 GiB → `NotEnoughSpace`, zero extract calls), `unknown_unpacked_size_skips_the_space_check`, `success_publishes_staging_as_extracted` (fake writes a file into `output_dir`), `failure_deletes_staging_and_keeps_an_old_extracted_folder`, `cancel_deletes_staging_and_returns_cancelled`, `in_place_failure_removes_only_new_entries_and_keeps_archives`, `two_sets_run_in_order_and_percent_never_goes_down`, `cleanup_deletes_exactly_the_extracted_sets_files_when_enabled`, `cleanup_is_skipped_when_a_later_set_fails` (first set extracted, second fails → both archives still exist), `no_cleanup_when_switch_off`, `needs_password_from_listing_is_returned_without_extracting`.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** PASS, clippy, fmt. **Step 5:** Commit `feat(extract): orchestrate a staged extraction with cleanup`.

## Task 6: Game model and state file

**Review:** per-task — persisted format

**Files:** Modify `crates/fitgal-core/src/queue/mod.rs` (`Game` gains `extraction: Extraction`, `delete_archives: bool`; update `test_support` builders and every `Game { .. }` construction in the crate incl. `manager.rs::add_game` with `NotStarted`/`false`), `queue/api.rs` (`GameView` gains the same two fields; `QueueEvent::ExtractProgress { game: GameId, percent: u8 }`; `game_view` in `manager.rs` copies them), `store/state_file.rs`.

**Interfaces — Consumes:** `Extraction`. **Produces:** the fields above; `StoredGame { extraction: Extraction (serde default NotStarted, lenient: unknown/unreadable → NotStarted + `tracing::warn!`), delete_archives: bool (default false, `skip_serializing_if` false) }`; saving writes `extraction.for_saving()`; loading maps a stored `Extracting` to `Interrupted`; `NotStarted` is omitted when saving. Recovery: for a game whose extraction is `Done { archives_removed: true }`, `recover_from_disk` leaves `Done` files `Done` even when their bytes are gone (read `recover_from_disk` first and keep its behaviour for every other game).

- [ ] **Step 1: Failing tests** in `state_file.rs`: `an_old_file_without_extraction_loads_as_not_started`, `each_extraction_state_round_trips` (NotStarted omitted, Interrupted, Done{false}, Done{true}, Failed{needs_password,"m"}), `extracting_is_saved_as_interrupted`, `an_unknown_extraction_value_loads_as_not_started`, `delete_archives_round_trips_and_is_omitted_when_false`, `archives_removed_games_keep_their_done_files_after_recovery`, `a_normal_game_still_resets_done_files_whose_bytes_vanished`. In `api.rs`/`mod.rs`: `game_view_carries_extraction_and_delete_flag`.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** `cargo test -p fitgal-core` fully → PASS (all existing tests still green); clippy; fmt. **Step 5:** Commit `feat(queue): store each game's extraction state`.

## Task 7: Queue manager integration

**Review:** per-task — concurrency

**Files:** Modify `queue/api.rs`, `queue/manager.rs`, `queue/mod.rs` (docs/re-exports), `crates/fitgal-core/src/lib.rs` if needed; tests in `queue/manager.rs` test module or a new `crates/fitgal-core/tests/queue_extract.rs` using the existing test rig and `FakeExtractor` (`pub(crate)` fake is not visible to integration tests: use inline tests in the crate).

**Interfaces — Consumes:** `run_extraction`, `RunRequest`, `Extractor`, `Extraction`, `ExtractTarget`, `archive_sets`, `fs_ops`. **Produces:**
```rust
// Command (api.rs)
Extract { game: GameId, password: Option<Password> },
CancelExtract(GameId),
SetExtractOptions { auto_extract: bool, target: ExtractTarget },
SetGameDeleteArchives { game: GameId, delete_archives: bool },
// QueueConfig gains
pub extractor: Arc<dyn Extractor>, pub auto_extract: bool, pub extract_target: ExtractTarget,
// QueueHandle
pub async fn extract(&self, game: GameId, password: Option<String>) -> Result<(), QueueError>
pub async fn cancel_extract(&self, game: GameId) -> Result<(), QueueError>
pub async fn set_extract_options(&self, auto_extract: bool, target: ExtractTarget) -> Result<(), QueueError>
pub async fn set_game_delete_archives(&self, game: GameId, delete_archives: bool) -> Result<(), QueueError>
```
Behaviour: spec 5 verbatim. Ruling: several games may extract at the same time (no global lock). Concretely: `maybe_auto_extract` after any file becomes `Done`; `start_extraction(game, password)` sets `Extracting{percent:0}`, emits `GameChanged`, spawns a task running `run_extraction` with a child `CancellationToken`, results return on an `extract_finished` channel; `poll_progress` (250 ms) copies the newest percent into the state and emits `ExtractProgress` only on change; outcome → `Done`/`Failed`/`NotStarted` + `GameChanged` + dirty save. `Extract` ignored (debug log) when: shutting down, game unknown or being removed, not every file `Done`, already extracting, `Done { archives_removed: true }`, no archive set. `Redownload`/`Remove` of files or the game cancels a running extraction first and (redownload) resets the game to `NotStarted`; `Remove` with `delete_files` also calls `remove_output_dir` in the blocking pool. Shutdown: cancel all extractions, wait for their tasks, then save (Extracting saves as Interrupted via `for_saving`). At spawn: games in `Interrupted` with target `Subfolder` get `discard_staging` in the background (not awaited before the queue starts). `Password` is moved into the task and dropped after the run; never logged.

- [ ] **Step 1: Failing tests** (fake extractor, existing rig): `last_file_done_starts_extraction_automatically`, `no_auto_start_when_a_file_is_still_paused`, `no_auto_start_when_the_setting_is_off`, `no_auto_start_without_an_archive_file`, `manual_extract_works_after_auto_extract_is_off`, `second_extract_while_running_is_ignored`, `progress_is_published_and_ends_done` (percents 10, 55, 100 → events and final `Done { archives_removed: false }`), `failure_is_stored_with_reason_and_message_and_retry_runs_again`, `needs_password_then_extract_with_password_reaches_the_extractor_and_succeeds` (assert the fake saw `Some(password)`), `cancel_returns_to_not_started_and_stops_the_task`, `shutdown_during_extraction_saves_interrupted` (reload state file, state is `Interrupted`), `interrupted_game_does_not_start_by_itself_after_restart`, `interrupted_subfolder_game_has_stale_staging_deleted_at_start`, `removing_a_game_cancels_its_extraction`, `redownload_resets_extraction_to_not_started`, `cleanup_switch_deletes_archives_after_success_and_marks_archives_removed`, `extract_refused_after_archives_removed`, `two_games_can_extract_at_the_same_time`, `set_extract_options_changes_target_for_the_next_run`.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** `cargo test -p fitgal-core` → PASS (all); clippy; fmt. **Step 5:** Commit `feat(queue): extract games when their files finish`.

## Task 8: Settings and the Tauri shell

**Files:** Modify `crates/fitgal-core/src/store/settings.rs` (`auto_extract: bool` default true, `extract_target: ExtractTarget` default Subfolder; tests `defaults_include_extraction_options`, `old_settings_file_gets_extraction_defaults`), `src-tauri/src/commands.rs` (commands `extract(game_id, password: Option<String>)`, `cancel_extract(game_id)`, `set_game_delete_archives(game_id, delete_archives)`; the `save_settings`/settings path forwards `set_extract_options` like the schedule), `src-tauri/src/setup.rs` (QueueConfig: `extractor: Arc::new(ToolExtractor::new())`, settings values; read existing patterns), `src-tauri/src/main.rs` (register commands), `src-tauri/src/bridge.rs` (forward `ExtractProgress`; read how `Progress` is bridged), `src-tauri/src/notify.rs` + wherever file-failure notifications are made (a notification on extraction `Done`/`Failed`, respecting `notifications`; add a small pure helper with a unit test `extraction_notice_text_for_each_outcome`), `src-tauri/Cargo.toml` only if required.

**Interfaces — Consumes:** `QueueHandle::{extract, cancel_extract, set_extract_options, set_game_delete_archives}`. **Produces (IPC):** commands `extract`, `cancel_extract`, `set_game_delete_archives`; event `queue://extract-progress` (same naming scheme as existing events) with `{ game, percent }`; `GameView` JSON fields `extraction` (`{"state":"extracting","percent":42}` shapes of spec 3) and `delete_archives`; `Settings` JSON fields `auto_extract`, `extract_target` (`"subfolder"`/`"in_place"`).

- [ ] **Step 1: Failing tests** (settings + notice helper). **Step 2:** FAIL. **Step 3:** implement. **Step 4:** `cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` and `cargo test --workspace` from the repo root → PASS. **Step 5:** Commit `feat(app): wire extraction commands, settings and notices`.

## Task 9: Frontend logic

**Files:** Modify `src/lib/api.ts` (types `ExtractFailure`, `Extraction`, `ExtractTarget`; `GameView.extraction`, `GameView.delete_archives`; `Settings.auto_extract`, `Settings.extract_target`; functions `extract`, `cancelExtract`, `setGameDeleteArchives`), `src/lib/queue.svelte.ts` (handle `extract-progress`: update the game's `extraction.percent`; follow the existing progress pattern), `src/lib/status.ts` (+ `StatusKey` `"extracting"`; `gameExtraction(game): { key, word, percent, action }` — only when `game.status === "Done"` and the game has an archive; exported `hasArchive(files)` mirroring `archive_sets` non-emptiness using the same name rules; `extractAction(game): "extract" | "cancel" | "retry" | "password" | null`), `src/lib/status.test.ts`, the CSS token file where `--st-*` live (`--st-extracting: #e58fb0`), `src/lib/queue.test.ts`.

- [ ] **Step 1: Failing vitest tests:** `no_extraction_layer_while_files_are_still_downloading`, `done_game_with_archives_and_not_started_offers_extract`, `extracting_shows_percent_word_and_cancel`, `failed_needs_password_offers_password_dialog`, `failed_other_offers_retry_with_short_reason_word`, `interrupted_offers_extract_and_says_interrupted`, `extracted_done_offers_nothing_and_says_extracted`, `archives_removed_done_offers_nothing`, `game_without_archives_has_no_layer`, `extract_progress_event_updates_percent`, `has_archive_matches_part_rar_7z_001_zip_and_ignores_bin`.
- [ ] **Step 2:** `pnpm test` → FAIL. **Step 3:** implement. **Step 4:** `pnpm check && pnpm test` → PASS. **Step 5:** Commit `feat(ui): add extraction status logic`.

## Task 10: Frontend components

**Files:** Modify `src/lib/components/Sidebar.svelte` (status word/colour mark follows `gameExtraction` when present), `FocusPanel.svelte` (Extract / Cancel / Retry button; per-game switch **Delete archives after extracting** next to the schedule switch with one-line warning; bar in `--st-extracting` while extracting), `SettingsView.svelte` (switch **Extract automatically when downloads finish**; choice **Extract into**: *A subfolder (extracted)* / *The game folder itself*, with the crash note), `Header.svelte` only if it lists statuses; Create `PasswordDialog.svelte` (uses `Modal.svelte`; password `<input type="password">`, no echo; submit calls `extract(game, password)`; clears its value on close).

- [ ] **Step 1:** Add the components per spec 6; follow existing component patterns, tokens and fonts; no new libraries; no emoji, no purple gradients. **Step 2:** `pnpm check && pnpm test` → PASS. **Step 3:** Run the impeccable critique (skill if available, else the AGENTS.md "UI" checklist) on the diff and fix issues it finds. **Step 4:** Commit `feat(ui): show and control extraction`.

## Task 11: Cleanup mode in the core (owner addition, spec 4.8)

**Review:** per-task — destructive operation and persisted format

**Files:** Modify `crates/fitgal-core/src/extract/mod.rs` (`DeleteMode`), `extract/run.rs` (`RunRequest.delete_mode`, the after-each-set path), `extract/fs_ops.rs` only if a helper is needed (no new delete path outside `child_of`/`remove_child`), `extract/fake.rs` if a knob is needed, `queue/mod.rs` (`Game.delete_mode`), `queue/api.rs` (`GameView.delete_mode`, `Command::SetGameDeleteMode { game, mode }`, `QueueHandle::set_game_delete_mode(game, mode)`), `queue/manager/*` (handle the command; pass the mode into `RunRequest`), `store/state_file.rs` (`delete_mode` saved as snake_case, omitted when `after_all`; an unknown value loads as `after_all` with a warning).

**Interfaces — Produces:**
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)] #[serde(rename_all="snake_case")]
pub enum DeleteMode { #[default] AfterAll, AfterEachSet }          // extract::mod
// RunRequest gains: pub delete_mode: DeleteMode
// Command::SetGameDeleteMode { game: GameId, mode: DeleteMode };  QueueHandle::set_game_delete_mode(&self, GameId, DeleteMode) -> Result<(), QueueError>
// Game / GameView gain: delete_mode: DeleteMode
```
Behaviour is spec 4.8 verbatim. `AfterEachSet` applies only when `delete_archives` is true; with it off the mode is ignored. In the after-each-set path: output dir is the target folder itself (`extracted` created if missing in Subfolder mode, never replaced; game folder in InPlace mode); snapshot before each set; on failure or cancel of a set discard only that set's new untracked top-level entries (`discard_new_entries` with `keep` = all tracked names); after a set succeeds delete its files with `delete_archives` and continue; a set whose files are ALL missing on disk is skipped as already extracted when (`delete_archives` && `AfterEachSet`), a set with some files missing is `MissingParts`; percent counts skipped sets as done; final outcome `Done { archives_removed: true }` when every set's files were deleted (skipped sets count as removed). `AfterAll` keeps today's behaviour byte for byte (regression tests stay green). The manager reads `game.delete_mode` when the run starts.

- [ ] **Step 1: Failing tests** (run.rs, `FakeExtractor`): `each_set_mode_deletes_a_sets_files_right_after_it_extracts` (the fake observes that set 1's files are gone when set 2's extract is called), `each_set_mode_keeps_earlier_output_and_deletes_nothing_for_the_failed_set` (set 2 fails: set 1's output and deletion stand, set 2's files and old output untouched, set 2's partial new entries removed), `each_set_mode_writes_into_extracted_directly_without_staging`, `each_set_mode_in_place_uses_the_game_folder`, `retry_skips_a_set_whose_files_are_all_gone_and_extracts_the_rest`, `retry_with_some_files_of_a_set_missing_is_missing_parts`, `skip_of_missing_sets_does_not_apply_when_delete_archives_is_off`, `after_all_mode_still_deletes_nothing_when_a_later_set_fails`, `output_is_never_deleted_by_cleanup` (setup.exe, a .bin and an `MD5` folder survive both modes), `cancel_during_set_two_keeps_set_one_output_and_deletion`, `percent_counts_skipped_sets_as_done`; state file: `delete_mode_round_trips_and_is_omitted_for_after_all`, `unknown_delete_mode_loads_as_after_all`; queue: `set_game_delete_mode_changes_the_mode_used_by_the_next_run`, `game_view_carries_delete_mode`.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt` → PASS. **Step 5:** Commit `feat(extract): delete archives after each set when asked`.

## Task 12: Cleanup mode in the shell and UI

**Files:** Modify `src-tauri/src/commands.rs` + `main.rs` (command `set_game_delete_mode(game_id, mode)`), `src/lib/api.ts` (`DeleteMode = "after_all" | "after_each_set"`, `GameView.delete_mode`, `setGameDeleteMode(gameId, mode)`), `src/lib/components/FocusPanel.svelte` (when the per-game switch is on, a two-choice control **After all extraction** / **After each archive set**, default after all), tests in `src/lib/*.test.ts` where logic exists, `src-tauri` unit test if a pure helper exists.

**Interfaces — Consumes:** `QueueHandle::set_game_delete_mode`. **Produces:** IPC command `set_game_delete_mode { gameId, mode }`.

- [ ] **Step 1:** Failing tests where logic is pure. **Step 2–3:** implement following the existing delete-archives switch pattern. **Step 4:** `cargo test --workspace`, clippy, fmt, `pnpm check && pnpm test && pnpm build` → PASS. **Step 5:** Commit `feat(ui): choose when archives are deleted`.
