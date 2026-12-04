# Editable Downloads Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every game remembers the links the user left out when it was added, and **CHOOSE FILES** on a game reopens the B3 checklist so a left-out file can be ticked in or a held file unticked and deleted, as one all-or-nothing queue command.

**Architecture:** `Game` gets `left_out: Vec<ParsedLink>`, saved leniently in `state.json`. A new queue command `EditFiles` validates everything first, then reuses the existing removal path (`remove_files(…, true)`) and the `add_links` append path, records `left_out`, and saves once. The frontend reuses `ChooseFiles.svelte` through a new container that diffs the checklist into `{add, remove, left_out}`, re-reads a page origin on open, and confirms deletions.

**Tech Stack:** Rust (`crates/fitgal-core`, `src-tauri`, Tauri 2), Svelte 5 + TypeScript, vitest, `pnpm`.

**Spec:** `docs/specs/2026-12-04-editable-downloads-design.md` (sections 1-7 incl. 6a are binding; "§" below means that file).

## Global Constraints

- Branch `feature/editable-downloads` (from `develop`). Every cargo run uses `CARGO_INCREMENTAL=0`.
- Rust checks, per crate, from its folder: `cd crates/fitgal-core && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`; `cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`. Frontend: `pnpm check && pnpm test`.
- Rust style: no `unwrap`/`expect` outside tests; `thiserror` for errors; `tracing` for logs; public items get `///` docs; each test name states the behavior.
- Only `https://fuckingfast.co/…` links are valid. Never name the private reference in tracked content.
- No network request the user did not click for (FR-2a, §2 anti-goal). No deletion without the confirmation (§2). No partial apply (§2).
- Local games (`Origin::Local`) get no **CHOOSE FILES** and no `EditFiles` (§2, §4.3 check 2).
- No schema version bump; no new colours; danger style only on `Delete files` (§4.5).
- UI copy is exact (§4.4): `Reading the post…`, `Could not read the post; showing the files this game knows.`, `Files left out before this version were not recorded.`, `At least one file must stay. To remove the game, use Remove.`, `Remove 3 files?`, `They will be deleted from disk permanently.`, `and N more` (cap 8 names), `1.2 GB already downloaded`, buttons `Cancel` (focused) and `Delete files`, Apply labels `Add 2 files`, `Remove 3 files`, `Add 2 · Remove 3 files`.
- Never commit agent files (`.superpowers/`, `AGENTS.md`, `CLAUDE.md`, `graphify-out/`, `.trail/`). Commit only the files a task lists; never `git add -A`. `guide.html` is paused: do not edit it. Each task ends by appending one terse line to `.superpowers/guide-backlog.md` (date · commit · files/symbols · what to teach and which guide section); that file is never committed.
- Use `node ~/.local/bin/graft skeleton <file>` before reading a large file.

## Review Focus

Most likely to bite first; each line is pinned by a test in the named task.

1. The user unticks every held file and ticks nothing, or ticks fewer than they untick: refused, nothing deleted from disk or memory (T3 `edit_files_refuses_when_no_file_would_remain`, T5 `cannot_apply_when_no_file_would_remain`).
2. A link recorded as left out is meanwhile added to another game (or hand-edited into `state.json` twice, or garbage): load drops it and logs without the link; an `EditFiles` add of it is refused as a duplicate with nothing deleted (T1 `a_left_out_link_that_is_a_file_of_a_game_is_dropped_on_load`, T3 `edit_files_refuses_a_link_held_by_another_game_before_deleting`).
3. A held file that is running, or whose `.part` or final file is already missing from disk, is removed by the edit: the running file is stopped then deleted, a missing file is not an error (T3 `edit_files_stops_and_deletes_a_running_file`, `edit_files_removes_a_file_with_nothing_on_disk`).
4. A multi-part real file in a mixed (half-ticked) state: exactly the unticked pieces are removed or left out, never the whole file (T5 `a_half_ticked_file_removes_only_its_unticked_pieces`).
5. The page is unreachable, the post changed, or the checklist is opened twice: known rows stay, the re-read adds each new row once and never doubles a held or left-out row; a late answer for another game or an earlier open is dropped (T5 `rereading_twice_does_not_double_rows`, T6 manual check list).

---

## File Structure

| File | Responsibility |
|---|---|
| `crates/fitgal-core/src/queue/mod.rs` | `Game.left_out` field; `test_support::game()` literal |
| `crates/fitgal-core/src/store/state_file.rs` | `StoredGame.left_out`, lenient load |
| `crates/fitgal-core/src/queue/api.rs` | `Command::AddGame.left_out`, `Command::EditFiles`, `EditedFiles`, `EditFilesError`, `QueueError::EditFiles`, `QueueHandle::{add_game, edit_files}`, `GameView.left_out*`, `LeftOutView`, `LeftOutGroupView` |
| `crates/fitgal-core/src/queue/manager.rs` | `add_game` stores `left_out`; `add_links` trims it; `game_view`; dispatch |
| `crates/fitgal-core/src/queue/manager/editing.rs` (new) | `Manager::edit_files` and its validation |
| `crates/fitgal-core/src/queue/manager/edit_tests.rs` (new) | handler-level tests of `edit_files` |
| `src-tauri/src/{error.rs, commands.rs, main.rs, build.rs, capabilities/default.json}` | error kinds, `edit_files` command, `add_game` `left_out`, registration |
| `src/lib/api.ts` | `GameView.left_out*`, `addGame` arg, `editFiles`, `EditedFiles` |
| `src/lib/choose.ts` | `AddPlan.leftOut` |
| `src/lib/editFiles.ts` (new) + `editFiles.test.ts` (new) | pure checklist model, diff, labels, confirm text, re-read merge |
| `src/lib/components/{ChooseFiles, EditFiles (new), EditFilesConfirm (new), FocusPanel, PasteDialog}.svelte`, `src/App.svelte`, `src/lib/{menus,palette}.ts` | UI |
| `docs/requirements/2026-11-21-fitgal-dl-requirements.md`, `docs/specs/2026-11-26-selective-download.md` | FR-73, B3 notes |

Spec coverage: §4.1 T1+T2 · §4.2 T2 (+ T3 for `EditFiles`) · §4.3 T3, T4 · §4.4 T5, T6 · §4.5 T6 · §5 T3, T5, T6 · §6 spread over T1-T6 · §6a atomicity T3, game state T3+T4, matching T5, origins T6, re-read-only T5, overlaps T3, multi-part T5 · docs T7.

---

### Task 1: Stored `left_out`, `Game` field, lenient load

**Review:** per-task — persisted format

**Files:**
- Modify: `crates/fitgal-core/src/queue/mod.rs:107-130` (`Game`), `:282-295` (`test_support::game`)
- Modify: `crates/fitgal-core/src/store/state_file.rs:44-85` (`StoredGame`), `:308-325` (`store_game`), `:349-369` (`load_state`), `:389-416` (`restore_game`), tests module (`write_game_json` L841, `load_edited` L1163, `LogBuffer` L942-987 as patterns)
- Modify (struct literal only, add `left_out: Vec::new()`): `crates/fitgal-core/src/queue/manager.rs:516` and `:538` (`add_game`, `add_local_game`) and `:1943` (test `fixture`), `manager/extract_tests.rs:132`, `manager/move_tests.rs:82`

**Interfaces:**
- Produces: `Game.left_out: Vec<ParsedLink>` (`pub`, in checklist order). `StoredGame.left_out: Vec<String>` saved as link text.
- Produces: a game with an empty list writes no `left_out` key.

- [ ] **Step 1: Write the failing tests** in `state_file.rs` tests, using `write_game_json`/`load_edited`:
  - `an_old_file_without_left_out_loads_it_empty`: `games[0].left_out.is_empty()`.
  - `an_empty_left_out_is_not_written`: `saved_game_json(&game)` has no `"left_out"` key.
  - `left_out_round_trips_in_order`: three links `c`, `a`, `b` come back as `c`, `a`, `b`; the JSON value is an array of three strings.
  - `a_left_out_entry_that_no_longer_parses_is_dropped_and_not_logged`: stored `["https://example.com/x", "<valid>"]` loads one link; with the `LogBuffer` subscriber pattern of `a_bad_stored_page_url_is_never_logged`, the captured log contains a `warn` and not `example.com`.
  - `a_left_out_link_that_is_a_file_of_a_game_is_dropped_on_load`: two games; game B's `left_out` holds the link of a file of game A and one free link; after load B keeps only the free link. Same for a link that is a file of the game itself. Matching uses `ParsedLink::file_id()`.
- [ ] **Step 2: Run to verify failure:** `cd crates/fitgal-core && CARGO_INCREMENTAL=0 cargo test left_out` → FAIL (no field).
- [ ] **Step 3: Implement.** `Game.left_out: Vec<ParsedLink>` with a `///` doc; `StoredGame.left_out: Vec<String>` with `#[serde(default, skip_serializing_if = "Vec::is_empty")]`; `store_game` writes `link.url().to_string()`; `restore_game` parses each with `parse_link` and drops failures with `tracing::warn!(%error, …)` that never formats the link text; new `fn drop_left_out_that_are_files(games: &mut [Game])` called at the end of `load_state` (after every game is restored) removing entries whose `file_id()` is held by any game, with the same non-printing `warn!`. Add `left_out: Vec::new()` to the listed literals.
- [ ] **Step 4: Run** the fitgal-core crate checks (Global Constraints). Expected: all PASS, clippy clean.
- [ ] **Step 5: Commit**

```bash
git add crates/fitgal-core/src/queue/mod.rs crates/fitgal-core/src/store/state_file.rs crates/fitgal-core/src/queue/manager.rs crates/fitgal-core/src/queue/manager/extract_tests.rs crates/fitgal-core/src/queue/manager/move_tests.rs
git commit -m "feat(store): remember the links a game left out"
```
- [ ] **Step 6:** append the guide-backlog line (not committed).

---

### Task 2: `add_game` stores `left_out`, `add_links` trims it, `GameView` exposes it

**Files:**
- Modify: `crates/fitgal-core/src/queue/api.rs:70-83` (`Command::AddGame`), `:476-512` (`GameView`), `:634-653` (`QueueHandle::add_game`); add `LeftOutView`, `LeftOutGroupView` next to `FileGroupView` (`:464-474`)
- Modify: `crates/fitgal-core/src/queue/manager.rs:395-405` (dispatch), `:466-533` (`add_game`), `:862-958` (`add_links`), `:1753-1778` (`game_view`), add `fn left_out_groups(game: &Game) -> Vec<LeftOutGroupView>` beside `file_groups` (`:1782`)
- Modify callers of `QueueHandle::add_game` (new last argument `left_out`): `crates/fitgal-core/examples/queue.rs:128`, `crates/fitgal-core/tests/queue/support.rs:433`, `tests/queue/manager.rs` (every `.add_game(` call), `manager/extract_tests.rs:1341`, `manager/move_tests.rs:1158`, `src-tauri/src/settings.rs:287`, `src-tauri/src/shutdown.rs:380`, `src-tauri/src/commands.rs:1379` (test)
- Modify: `GameView` struct literals in `src-tauri/src/bridge.rs:603`, `src-tauri/src/commands.rs:1625`, `src-tauri/src/setup.rs:301` (add `left_out: Vec::new(), left_out_groups: Vec::new()`)
- Modify: `src-tauri/src/commands.rs:305-326` (`add_game` command gains `left_out: Vec<String>`, parsed with `parse_link` like `links`)
- Modify: `src/lib/api.ts:129-151` (`GameView`), `:419-425` (`addGame`); `src/lib/choose.ts:31-36` (`AddPlan`), `:133-157` (`plan`); `src/lib/components/PasteDialog.svelte:340`; GameView fixtures `src/lib/dashboard.test.ts:39`, `motion.test.ts:33`, `queue.test.ts:37` (add `left_out: [], left_out_groups: []`)
- Test: `crates/fitgal-core/tests/queue/manager.rs` (integration, pattern `a_game_view_shows_its_origin_and_release` L63), `manager/extract_tests.rs` (handler pattern L1752), `src/lib/choose.test.ts`

**Interfaces:**
- Consumes: `Game.left_out` (T1).
- Produces: `QueueHandle::add_game(&self, name: String, folder: PathBuf, links: Vec<ParsedLink>, origin: Origin, left_out: Vec<ParsedLink>) -> Result<GameId, QueueError>`.
- Produces: `Command::AddGame { …, left_out: Vec<ParsedLink>, reply }`.
- Produces: `GameView.left_out: Vec<LeftOutView>` and `GameView.left_out_groups: Vec<LeftOutGroupView>`, where `LeftOutView { link: String, link_id: String, filename: String }` (`link` is `url().to_string()`, `link_id` is `file_id()`) and `LeftOutGroupView { name: String, kind: FileKind, links: Vec<String> }` (groups the left-out links with `crate::repack::group_files`, member `links` are `LeftOutView.link` values in piece order; every entry is in exactly one group).
- Produces (TS): `GameView.left_out: LeftOutView[]`, `GameView.left_out_groups: LeftOutGroupView[]`; `addGame(name, folder, links, origin, scheduled, leftOut: string[])`; `AddPlan.leftOut: string[]`.
- Produces: `add_game` Tauri arg `left_out` (camelCase in the invoke payload: `leftOut`, like every other argument).

- [ ] **Step 1: Write the failing Rust tests.**
  - integration `add_game_stores_the_left_out_links_in_the_view`: add a game with 2 links and 1 `left_out`; snapshot shows `left_out[0].link_id`, `.filename`, and one `left_out_groups` entry.
  - integration `a_left_out_link_is_not_a_duplicate_for_another_game`: game 1 left out link X; `add_game` of game 2 with X as a file succeeds.
  - integration `a_removed_file_is_not_added_to_left_out`: `remove(Target::File(…), false)` leaves `left_out` empty (§4.2).
  - handler `add_links_removes_added_links_from_left_out`: game with `left_out = [X, Y]`, `add_links(game, [X])` leaves `[Y]`; `add_links` of an already-held link changes nothing.
  - unit `left_out_groups_fold_parts_into_one_file`: `left_out` of `x.part01.rar`, `x.part02.rar` gives one group of two links.
- [ ] **Step 2: Write the failing vitest** `plan_carries_each_games_unchecked_links_as_left_out` in `choose.test.ts`: two games, one link unticked in each; each `AddPlan.leftOut` holds only that game's unticked links in file order; one game with every link unticked is still dropped.
- [ ] **Step 3: Run to verify failure:** `cd crates/fitgal-core && CARGO_INCREMENTAL=0 cargo test left_out` and `pnpm test choose` → FAIL.
- [ ] **Step 4: Implement the Rust side** per the Interfaces. `add_game` keeps the spec's rules: `left_out` is not checked for duplicates, but drop from it any link whose `file_id()` is in `links`. `add_links` retains only entries whose `file_id()` is not in the newly added `fresh` links, and sets `dirty` only if something was trimmed or added. Update `game_view` and every listed caller/literal.
- [ ] **Step 5: Implement the Tauri and TS side.** Tauri `add_game` parses `left_out` and passes it through. `plan()` fills `leftOut` with the game's unchecked links (file order). `PasteDialog.svelte:340` passes `call.leftOut`.
- [ ] **Step 6: Run** both Rust crate checks and `pnpm check && pnpm test`. Expected: PASS.
- [ ] **Step 7: Commit** every file listed above that changed:

```bash
git add crates/fitgal-core src-tauri/src src/lib/api.ts src/lib/choose.ts src/lib/choose.test.ts src/lib/components/PasteDialog.svelte src/lib/dashboard.test.ts src/lib/motion.test.ts src/lib/queue.test.ts
git commit -m "feat(queue): add_game stores left-out links, add_links trims them, GameView shows them"
```
- [ ] **Step 8:** append the guide-backlog line (not committed).

---

### Task 3: `EditFiles` command in the queue manager

**Review:** per-task — destructive operation

**Files:**
- Create: `crates/fitgal-core/src/queue/manager/editing.rs` (module doc `//!`; `impl<F> Manager<F> { pub(super) fn edit_files(&mut self, …) }`)
- Create: `crates/fitgal-core/src/queue/manager/edit_tests.rs`
- Modify: `crates/fitgal-core/src/queue/manager.rs:26-32` (`mod editing;` and `#[cfg(test)] mod edit_tests;`), `:427-430` (dispatch `Command::EditFiles`), `:862-958` (extract the duplicate-link and duplicate-filename checks of `add_links` into one private helper that `add_links` and `edit_files` both call; no behavior change for `add_links`)
- Modify: `crates/fitgal-core/src/queue/api.rs` (`Command::EditFiles`, `EditedFiles`, `EditFilesError`, `QueueError::EditFiles`, `QueueHandle::edit_files`); re-export `EditedFiles`, `EditFilesError` from `crates/fitgal-core/src/queue/mod.rs` the way `AddedLinks` and `AddLinksError` are
- Modify: `src-tauri/src/error.rs:34-105` (map the new errors) and its tests (`add_links_errors_map_to_existing_kinds` L300 is the pattern)

**Interfaces:**
- Consumes: `Game.left_out`, `GameView.left_out*` (T1-T2); existing `remove_files(ids, delete_files)` (`manager.rs:995`), `extraction_after_links_added` (`manager/extraction.rs:360`), `is_moving` (`manager/moving.rs:198`), `pending_game_removal`.
- Produces: `Command::EditFiles { game: GameId, add: Vec<ParsedLink>, remove: Vec<FileId>, left_out: Vec<ParsedLink>, reply: oneshot::Sender<Result<EditedFiles, EditFilesError>> }`.
- Produces: `#[derive(Debug, Clone, PartialEq, Eq, Serialize)] pub struct EditedFiles { pub added: Vec<FileId>, pub removed: usize }`.
- Produces: `#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)] pub enum EditFilesError { GameNotFound, LocalGame, Moving, FileNotFound, NoFilesLeft, DuplicateLink, DuplicateFilename }` with `#[error]` texts in the style of `AddLinksError`.
- Produces: `QueueHandle::edit_files(&self, game: GameId, add: Vec<ParsedLink>, remove: Vec<FileId>, left_out: Vec<ParsedLink>) -> Result<EditedFiles, QueueError>`; `QueueError::EditFiles(#[from] EditFilesError)`.
- Produces: error kinds in `AppError` (`src-tauri/src/error.rs`): `GameNotFound`→`game_not_found`, `LocalGame`→`local_game`, `Moving`→`game_moving`, `DuplicateLink`→`duplicate_link`, `DuplicateFilename`→`duplicate_filename` (same texts as the `AddLinks` arms), `FileNotFound`→`file_not_found` (text of the `LinkEdit(NotFound)` arm), `NoFilesLeft`→`no_files_left` with message `At least one file must stay. To remove the game, use Remove.`

**Rules the code must follow (§4.3, §6a):**
- Checks run in the order of §4.3 and change nothing. Checks 1-3 run even for an otherwise empty edit. A game marked in `pending_game_removal` is `GameNotFound`. In check 5 `add` counts only links not already held. In check 6 the filename set is the game's names after the removals, lower-cased, as `add_links` does; a link in `add` that this game holds is skipped silently; a link held by another game, or listed twice in `add`, is `DuplicateLink`.
- Normalise `left_out` silently (§6a): drop links in `add`, links whose `file_id()` is held by this game after the edit (held minus `remove`, plus `add`), and repeats (first occurrence wins, order kept). Also drop links held by another game, so a saved list never holds what the load rule of §4.1 would drop.
- Apply order: `remove_files(remove, true)` (running files get `StopIntent::Remove { delete_files: true }`); then append `add` as `Paused` files (same `File` literal as `add_links`); then `extraction_after_links_added` when `add` is not empty; then replace `game.left_out`; then `dirty = true`; then emit a final `QueueEvent::GameChanged(game_view(..))`. Disk deletion stays best-effort in the background (§6a); no new error variant.
- No-op (empty `add`, empty `remove`, normalised `left_out` equal to the stored one): `Ok(EditedFiles { added: vec![], removed: 0 })`, no save mark, no event.

- [ ] **Step 1: Write the failing tests** in `edit_tests.rs` (harness modelled on `move_tests.rs:252-300` `Harness`/`harness_with`; running-file case modelled on `manager.rs` test `fixture`, L1922). Each refusal test asserts `Err(EditFilesError::…)` and that the game's files, statuses, `left_out`, `.part` files on disk and `dirty` flag are unchanged:
  - `edit_files_refuses_an_unknown_game`, `…_a_game_marked_for_removal` → `GameNotFound`
  - `edit_files_refuses_a_local_game` → `LocalGame`
  - `edit_files_refuses_a_moving_game` → `Moving`
  - `edit_files_refuses_a_file_of_another_game` → `FileNotFound`
  - `edit_files_refuses_when_no_file_would_remain`: `remove` every file, `add` empty → `NoFilesLeft`, `.part` files still on disk.
  - `edit_files_refuses_a_link_held_by_another_game_before_deleting`: valid `remove` plus a duplicate `add` → `DuplicateLink`, removed file untouched on disk.
  - `edit_files_refuses_a_filename_that_matches_a_kept_file_ignoring_case` → `DuplicateFilename`; `edit_files_allows_the_name_of_a_file_removed_in_the_same_edit`.
  - `edit_files_skips_a_link_the_game_already_holds`.
  - `edit_files_applies_add_remove_and_left_out_together`: 3 files, remove 1, add 1, new `left_out` of 2; afterwards 3 files, the new one `Paused` and last, the removed `.part` gone from disk (wait with `timeout`, deletion is background), result `EditedFiles { added: [id], removed: 1 }`, view shows the new `left_out`, exactly one save-worthy dirty mark.
  - `edit_files_stops_and_deletes_a_running_file`: the running file's `Running.stop == Some(StopIntent::Remove { delete_files: true })`.
  - `edit_files_removes_a_file_with_nothing_on_disk`: no `.part`, no error, file gone.
  - `edit_files_resets_extraction`: game with `Extraction::Done { .. }` becomes `NotStarted` after an add.
  - `edit_files_normalises_left_out`: a link also in `add`, a link of a held file, a duplicate and a link of another game are dropped; order of the rest kept.
  - `edit_files_with_nothing_to_change_is_a_no_op`.
  - `edit_files_leaves_the_game_unmarked_for_removal` (check 5 keeps the game alive even when the removal path would otherwise mark it).
  - `error.rs`: `edit_files_errors_map_to_their_kinds` for every variant.
- [ ] **Step 2: Run to verify failure:** `cd crates/fitgal-core && CARGO_INCREMENTAL=0 cargo test edit_files` → FAIL (not defined).
- [ ] **Step 3: Implement** `Manager::edit_files(&mut self, game_id: GameId, add: Vec<ParsedLink>, remove: Vec<FileId>, left_out: Vec<ParsedLink>) -> Result<EditedFiles, EditFilesError>` in `editing.rs`, the API pieces in `api.rs`, the dispatch arm (`let _ = reply.send(result)`), the shared helper in `add_links`, and the `error.rs` arms.
- [ ] **Step 4: Run** both Rust crate checks. Expected: PASS, clippy clean (`add_links` tests still pass unchanged).
- [ ] **Step 5: Commit**

```bash
git add crates/fitgal-core/src/queue src-tauri/src/error.rs
git commit -m "feat(queue): EditFiles command applies add, remove and left-out as one step"
```
- [ ] **Step 6:** append the guide-backlog line (not committed).

---

### Task 4: Tauri `edit_files` command and `api.ts`

**Files:**
- Modify: `src-tauri/src/commands.rs` (new `edit_files` beside `add_links` at `:433-461`; tests next to `add_links_starts_only_the_added_file_and_leaves_a_paused_one_paused` L1349)
- Modify: `src-tauri/src/main.rs:106` (register `commands::edit_files`), `src-tauri/build.rs:29` (add `"edit_files"` after `"add_links"`), `src-tauri/capabilities/default.json:31` (add `"allow-edit-files"`), `src-tauri/permissions/autogenerated/edit_files.toml` (generated by the first build; commit it, as `replace_link.toml` is)
- Modify: `src/lib/api.ts` (`EditedFiles` interface beside `AddedLinks` L24-27; `editFiles` beside `addLinks` L445)

**Interfaces:**
- Consumes: `QueueHandle::edit_files`, `EditedFiles`, `BulkAction::Start`, `Selection::Files` (T3).
- Produces: `#[tauri::command] pub async fn edit_files(state: State<'_, AppState>, game_id: GameId, add: Vec<String>, remove: Vec<FileId>, left_out: Vec<String>) -> Result<EditedFiles, AppError>`. Links are parsed with `parse_link`; a parse failure is the existing `LinkError` mapping and nothing is sent to the queue.
- Produces: `async fn edit_files_and_start(queue: &QueueHandle, game_id: GameId, add: Vec<ParsedLink>, remove: Vec<FileId>, left_out: Vec<ParsedLink>) -> Result<EditedFiles, AppError>`: calls `queue.edit_files`, then if `added` is non-empty `queue.bulk(BulkAction::Start, Selection::Files(added))` (scheduled games' files wait for the window through the normal start path; paused files that stay are never started).
- Produces (TS): `interface EditedFiles { added: FileId[]; removed: number }`; `editFiles = (gameId: GameId, add: string[], remove: FileId[], leftOut: string[]): Promise<EditedFiles>` calling `invoke("edit_files", { gameId, add, remove, leftOut })` (check the casing convention of `addLinks`' payload at `api.ts:445` and copy it).

- [ ] **Step 1: Write the failing tests** in `commands.rs` (pattern L1349-1408): `edit_files_starts_only_the_added_file_and_removes_the_other` (game `a.rar`, `b.rar` paused; edit removes `a.rar`, adds `c.rar`: afterwards `b.rar` still `Paused`, `c.rar` not `Paused`, `a.rar` absent); `edit_files_in_a_scheduled_game_leaves_the_added_file_waiting_for_the_window` (game set scheduled first; the added file ends `WaitingForSchedule`, not downloading); `edit_files_with_a_bad_link_changes_nothing` (a non-fuckingfast link in `add` returns `Err` and the file list is unchanged).
- [ ] **Step 2: Run to verify failure:** `cd src-tauri && CARGO_INCREMENTAL=0 cargo test edit_files` → FAIL.
- [ ] **Step 3: Implement** the command, helper, registration, capability, and the two `api.ts` additions.
- [ ] **Step 4: Run** `cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` and `pnpm check`. Expected: PASS.
- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/commands.rs src-tauri/src/main.rs src-tauri/build.rs src-tauri/capabilities/default.json src-tauri/permissions/autogenerated/edit_files.toml src/lib/api.ts
git commit -m "feat(tauri): edit_files command starts the added files"
```
- [ ] **Step 6:** append the guide-backlog line (not committed).

---

### Task 5: Pure checklist helpers

**Files:**
- Create: `src/lib/editFiles.ts`, `src/lib/editFiles.test.ts`
- Read only: `src/lib/choose.ts` (`ReviewFile`, `fileState`, `toggleFile`, `count`), `src/lib/checks.ts` (`linkCopyText`), `src/lib/format.ts` (`formatBytes`), `src/lib/pages.ts` (`fileCount`)

**Interfaces:**
- Consumes: `GameView` incl. `left_out`, `left_out_groups`, `file_groups`, `files` (T2); `BatchGroup`, `BatchRow` (`api.ts`); `ReviewFile` (`choose.ts`).
- Produces (all exported from `editFiles.ts`):
  - `interface EditLink { linkId: string; link: string; held: FileId | null; filename: string; bytesDone: number }` — one per link; `held` is the game's `FileId` when the game holds it.
  - `interface EditList { files: ReviewFile[]; links: Map<string, EditLink> }` — `ReviewFile.links` are **`linkId`s** (so `fileState`/`toggleFile` from `choose.ts` work unchanged); `links` is keyed by `linkId`.
  - `buildEditList(game: GameView): EditList` — held real files first in `file_groups` order (`link` from `linkCopyText`), then `left_out_groups` (`link` from `LeftOutView.link`); `optional` follows `kind === "optional"`.
  - `startingUnchecked(list: EditList): Set<string>` — every `linkId` with `held === null`.
  - `mergeReread(list: EditList, groups: BatchGroup[], rows: BatchRow[]): EditList` — adds, as unticked-by-default rows, each re-read file with at least one accepted link whose `file_id` is not already a key of `list.links` (a group file with some known pieces adds only its unknown pieces to a new row; known pieces stay where they are). Returns a new list; idempotent. Matches by `file_id`, never by filename.
  - `interface EditPlan { add: string[]; remove: FileId[]; leftOut: string[] }`
  - `editPlan(list: EditList, unchecked: ReadonlySet<string>): EditPlan` — `add`: links with `held === null` that are ticked; `remove`: `held` ids that are unticked; `leftOut`: links of every unticked, non-held `linkId` (re-read rows included), in checklist order. Per-link exact, so a half-ticked file sends only its unticked pieces.
  - `canApply(list: EditList, unchecked: ReadonlySet<string>): { ok: true } | { ok: false; reason: string | null }` — not ok with `reason: null` when `add` and `remove` are both empty (re-read-only findings do not enable Apply, §6a); not ok with `reason: "At least one file must stay. To remove the game, use Remove."` when held files kept plus ticked adds is 0.
  - `applyLabel(add: number, remove: number): string` — counts are **real files** touched (rows with a changed link): `Add 2 files`, `Add 1 file`, `Remove 3 files`, `Add 2 · Remove 3 files` (noun follows the last count).
  - `changedFiles(list: EditList, unchecked: ReadonlySet<string>): { added: ReviewFile[]; removed: ReviewFile[] }` — real-file rows with at least one added / removed link.
  - `confirmText(removed: ReviewFile[], bytesDone: number): { title: string; body: string; names: string[]; more: string | null; downloaded: string | null }` — title `Remove N files?` (`Remove 1 file?`), body `They will be deleted from disk permanently.`, first 8 row names, `more` = `and N more` when over 8, `downloaded` = `` `${formatBytes(bytesDone)} already downloaded` `` only when `bytesDone > 0`.
  - `removedBytes(list: EditList, unchecked: ReadonlySet<string>): number` — sum of `bytesDone` of removed held links.

- [ ] **Step 1: Write the failing tests** in `editFiles.test.ts` (GameView fixture pattern: `dashboard.test.ts:39`):
  - `builds_held_files_ticked_and_left_out_files_unticked`
  - `starting_unchecked_is_every_left_out_link`
  - `ticking_a_left_out_file_adds_its_link`: `editPlan` → `add` = that link, `remove = []`, `leftOut` = the rest.
  - `unticking_a_held_file_removes_its_ids`
  - `a_half_ticked_file_removes_only_its_unticked_pieces` (Review Focus 4): 3-part held file, middle part unticked → `remove` = that one id.
  - `add_and_remove_together_keep_left_out_exact`
  - `cannot_apply_when_nothing_changed` and `reread_only_findings_do_not_enable_apply`
  - `cannot_apply_when_no_file_would_remain` (Review Focus 1): reason is the exact text.
  - `can_apply_when_an_untick_is_paired_with_a_tick`
  - `apply_label_states_the_change`: the four exact strings above plus `Add 1 file`.
  - `confirm_text_lists_up_to_eight_names_then_and_n_more`: 9 rows → 8 names, `more === "and 1 more"`; 3 rows → title `Remove 3 files?`, `more === null`.
  - `confirm_text_shows_downloaded_size_only_when_known`: `bytesDone: 0` → `downloaded === null`; `1_288_490_189` → `1.2 GB already downloaded`.
  - `reread_adds_unknown_files_unticked`, `reread_keeps_held_files_ticked_and_does_not_double_known_left_out`, `rereading_twice_does_not_double_rows` (Review Focus 5), `reread_matches_by_file_id_not_filename` (same filename, different id → new row).
- [ ] **Step 2: Run to verify failure:** `pnpm test editFiles` → FAIL (module missing).
- [ ] **Step 3: Implement** `editFiles.ts` with the signatures above; header comment in the style of `choose.ts` (pure rules, no webview).
- [ ] **Step 4: Run** `pnpm check && pnpm test`. Expected: PASS.
- [ ] **Step 5: Commit**

```bash
git add src/lib/editFiles.ts src/lib/editFiles.test.ts
git commit -m "feat(ui): pure rules for editing a game's files"
```
- [ ] **Step 6:** append the guide-backlog line (not committed).

---

### Task 6: The checklist on a game: panel button, menu, palette, re-read, confirmation

**Review:** per-task — destructive operation

**Files:**
- Modify: `src/lib/components/ChooseFiles.svelte` — new optional props (defaults keep the add dialog unchanged): `applyLabel?: string`, `applyDisabled?: boolean`, `notes?: string[]` (muted lines under the toolbar), `error?: string` (shown as `role="alert"` above the footer); the footer button uses `applyLabel ?? addLabel(gameCount, chosenCount)` and `applyDisabled ?? (chosenCount === 0 || busy)` (`:155-168`); the title `Choose files` stays.
- Create: `src/lib/components/EditFiles.svelte` — container. Props `{ game: GameView | null; onClose: () => void; run: Run }`. Builds `EditList` from `game` (T5), holds `unchecked`, renders `ChooseFiles` (`cards` empty map, `several` false, `singleName={game.name}`, `singleFolder=""`), runs the re-read, the confirmation and the call.
- Create: `src/lib/components/EditFilesConfirm.svelte` — props `{ text: ReturnType<typeof confirmText> | null; busy: boolean; onCancel; onConfirm }`; follows `RemoveDialog.svelte` (`Modal`, `.form`, `.buttons`, Cancel `autofocus` with the same `svelte-ignore a11y_autofocus` line, `Delete files` with the `.danger` rule at L193-209; the file names as a plain list, `and N more` and the downloaded line as muted `.note`).
- Modify: `src/lib/components/FocusPanel.svelte:343-348` (new **CHOOSE FILES** button after ADD LINKS; icon from the existing inline set, a 16×16 stroke icon like the neighbours; hidden when `game.origin?.kind === "local"`; `disabled` + `title={blockedReason}` + `aria-describedby="move-hint"` while `moving`, exactly as REMOVE does at `:357-363`); new prop `onEditFiles: (id: GameId) => void` (`:38-53`)
- Modify: `src/lib/menus.ts:90-96` (inside the non-local branch, after `add-links`: `action("choose-files", "Choose files…", { disabled: game.moving !== null })`); `src/lib/palette.ts` (`GameAction` gains `"choose-files"`, `PaletteGame` gains `canEdit: boolean`, `gameActionRows` adds `row("choose-files", \`Choose files of ${game.name}\`)` after the move row when `canEdit`)
- Modify: `src/App.svelte` — state `let editGameId: GameId | null = $state(null)`; `runGameItem` (`:538`) case `"choose-files"`; `runPaletteItem` (`:384` area) case `"choose-files"`; the `paletteGames` builder (`:299` area) sets `canEdit: game.origin?.kind !== "local" && game.moving === null`; pass `onEditFiles={(id) => (editGameId = id)}` to `FocusPanel` (`:733-742`); mount `<EditFiles game={…} onClose={() => (editGameId = null)} {run} />` beside `RemoveDialog` (`:776`)
- Test: `src/lib/menus.test.ts` (pattern L98), `src/lib/palette.test.ts` (pattern L82-84; update the `game()` helper at L8 with `canEdit: false`)

**Interfaces:**
- Consumes: `buildEditList`, `startingUnchecked`, `mergeReread`, `editPlan`, `canApply`, `applyLabel`, `changedFiles`, `confirmText`, `removedBytes` (T5); `api.editFiles` (T4); `api.parseLinks(text, pages)` and `api.fetchPage(url)` (`api.ts:410-412`); `RemoveDialog.svelte` structure.
- Produces: palette row label `Choose files of <name>`; menu item id `choose-files`; `PaletteGame.canEdit`.

**Behavior (§4.4, §6a):**
- Open: show known rows at once. If `game.origin?.kind === "page"`, start the re-read: `parseLinks(origin.url, [])`, then `fetchPage(url)`, then `parseLinks(origin.url, [{ ...reply.page, url }])` (what `PasteDialog.parse`/`fetchOne` do, L157-203), then `mergeReread` on the accepted rows and groups. While it runs `notes = ["Reading the post…"]`; on any failure `notes = ["Could not read the post; showing the files this game knows."]`. For `pasted`, `text_file` or no origin with `game.left_out.length === 0`: `notes = ["Files left out before this version were not recorded."]` and no request. Nothing runs unless the user opened the checklist (no background request). A re-read answer is dropped if the dialog closed or opened another game since it started (session counter, as `PasteDialog.session`).
- A live `GameView` update while the dialog is open (`game` prop changes) does not reset `unchecked`.
- Apply: `canApply` false → button disabled; the reason (when not null) is a note under the toolbar. Apply with removals opens `EditFilesConfirm` (Cancel returns to the checklist unchanged); an add-only Apply calls `editFiles` at once. On success the checklist closes; on refusal `error = api.errorMessage(failure)` shows in the checklist, which stays open. The call is `api.editFiles(game.id, plan.add, plan.remove, plan.leftOut)`.

- [ ] **Step 1: Write the failing tests:** `menus.test.ts`: `choose_files_follows_add_links_for_a_downloaded_game`, `choose_files_is_hidden_for_a_local_game`, `choose_files_is_disabled_while_the_game_moves`. `palette.test.ts`: `a_game_that_can_be_edited_lists_choose_files_of_it_after_move_folder`, `a_game_that_cannot_be_edited_has_no_choose_files_row`.
- [ ] **Step 2: Run to verify failure:** `pnpm test menus palette` → FAIL.
- [ ] **Step 3: Implement** menus/palette pieces; run the same command → PASS.
- [ ] **Step 4: Implement the components and wiring** as listed. Svelte 5 runes, plain CSS with existing tokens, no new colours.
- [ ] **Step 5: Run** `pnpm check && pnpm test`. Expected: PASS, no new warnings.
- [ ] **Step 6: By hand** (owner rules: isolated data dir, tiny files, at most 100 MB, no real download without the owner's permission): panel button, right-click item and palette row all open the checklist; on a page game tick one file, untick one, confirm, see the file gone from disk; refusal text shows in the checklist; local game shows no entry; button disabled with the reason while a move runs; Cancel in the confirm returns unchanged; offline open shows the failure note and still applies.
- [ ] **Step 7: Run the `impeccable` skill (critique/audit)** on `ChooseFiles.svelte`, `EditFiles.svelte`, `EditFilesConfirm.svelte` and the panel button; fix findings that touch these files only (no purple, glass, eyebrow labels, emoji icons or generic cards; danger only on `Delete files`).
- [ ] **Step 8: Commit**

```bash
git add src/lib/components/ChooseFiles.svelte src/lib/components/EditFiles.svelte src/lib/components/EditFilesConfirm.svelte src/lib/components/FocusPanel.svelte src/App.svelte src/lib/menus.ts src/lib/menus.test.ts src/lib/palette.ts src/lib/palette.test.ts
git commit -m "feat(ui): choose files on a game, with re-read and delete confirmation"
```
- [ ] **Step 9:** append the guide-backlog line (not committed).

---

### Task 7: Requirements and spec notes

**Files:**
- Modify: `docs/requirements/2026-11-21-fitgal-dl-requirements.md` — add **FR-73** after FR-72's last bullet (after line 266, before `## 6.`) in FR-72's style (bold title with `(owner 2026-12-04)`, spec path, bullets **Where**, **Rows**, **Page re-read**, **Apply and confirm**, **One command**, **Stored data**); append to the B3 entry (`:423-424`) one sentence that FR-73 now lets the user change a game's files later and that the left-out choice is remembered
- Modify: `docs/specs/2026-11-26-selective-download.md:20` and `:22` — append ` (reversed by FR-73, 2026-12-04)` to the two non-goal bullets
- No CHANGELOG exists in the repo, so none is added.

**Interfaces:** Consumes the final behavior of T1-T6; produces nothing for later tasks.

- [ ] **Step 1: Write FR-73** from §4 and §6a (copy the exact UI strings from Global Constraints). State: local games excluded, per-file **Remove** does not record `left_out`, only a page origin is re-read, deletes happen after the confirmation and are best-effort in the background.
- [ ] **Step 2: Edit the B3 entry and the two spec bullets.**
- [ ] **Step 3: Verify:** `FR-73` appears once in the requirements file and every UI string in it matches the code (`grep` the strings in `src/`). Expected: all found.
- [ ] **Step 4: Commit**

```bash
git add docs/requirements/2026-11-21-fitgal-dl-requirements.md docs/specs/2026-11-26-selective-download.md
git commit -m "docs: FR-73 editable downloads"
```
- [ ] **Step 5:** append the guide-backlog line (not committed).

---

## Self-Review

1. **Spec coverage:** §1-3 are intent and approach (T3 is approach B). §4.1 T1 (stored, lenient, `Game`) + T2 (`GameView`). §4.2 T2 (`add_game`, `add_links`, per-file Remove, no duplicate) + T3 (`EditFiles`). §4.3 T3 (checks 1-6, apply, no-op) + T4 (Tauri, start, errors; kinds in T3 `error.rs`). §4.4 T5 (rows, labels, confirm text) + T6 (where, re-read, footer, confirm, success/refusal). §4.5 T6. §5: running file T3; extraction T3; all-unticked T3+T5; other-game link T3+T6 (see ambiguity 3); changed post T5; races T3 (one manager task). §6 each bullet has a named test or the by-hand step. §6a: atomicity T3, state T3+T4, matching T5, origins T6, re-read-only T5, overlaps T3, multi-part T5. No gap.
2. **Step scan:** code steps give name, params, file and spec values; no bodies except the apply order and algorithms the signatures do not fix.
3. **Type consistency:** `EditedFiles`, `EditFilesError`, `QueueHandle::edit_files` (T3) match T4; `left_out`/`left_out_groups`/`LeftOutView.link_id` (T2) match `buildEditList` (T5) and the fixtures; `EditList.files[].links` are `linkId`s in T5 and T6; `editFiles(gameId, add, remove, leftOut)` (T4) matches the T6 call; `PaletteGame.canEdit` only in T6.
4. **Review Focus:** all five lines have a named test in T1, T3, T5 (T6 manual for the late-answer case).
5. **Proportion:** about four times the spec's length, mostly Interfaces and test names; no function bodies.
6. **Review marks:** T1 (persisted format), T3 (destructive operation), T6 (destructive operation, the UI path that issues it). T2, T4, T5, T7 unmarked.

## Execution Handoff

Chosen method: **Subagent-driven** (`superpowers:subagent-driven-development`). The plan has three `**Review:** per-task` marks (T1, T3, T6), which Native cannot honour, and the tasks are tied by exact interfaces (T1→T2→T3→T4 on the Rust side, T2/T4→T5→T6 on the frontend). Order: T1, T2, T3, then T4 and T5 in parallel (no shared file), then T6, then T7; one whole-branch review at the end.
