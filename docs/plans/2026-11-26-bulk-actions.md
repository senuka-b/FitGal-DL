# Bulk Actions and Link Management Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Multi-select with bulk actions on the file list and the sidebar, plus link management for a game (view and copy, replace a dead link, add links, remove files).

**Architecture:** One new `Command::Bulk` takes a list of file or game ids and runs the existing per-file manager code in one message. Two more commands, `ReplaceLink` and `AddLinks`, edit a game's files. The engine gets one rule (restart from zero when a replaced file's size changes). The UI gets a pure `checks.ts` module and checkboxes, bars and forms built on it.

**Tech Stack:** Rust (`fitgal-core`, tokio, wiremock tests), Tauri 2 commands, Svelte 5 + TypeScript, vitest.

**Spec:** `docs/specs/2026-11-26-bulk-actions-design.md` (section numbers below refer to it). Read it first: it holds every rule this plan cites.

## Global Constraints

- Only `https://fuckingfast.co/…` and `https://www.fuckingfast.co/…` links are valid; `.com` is not.
- One `QueueManager` task owns all state behind an mpsc channel; no new shared lock.
- Rust: `thiserror`, no `unwrap`/`expect` outside tests and startup, `//!` on modules, `///` on public items, `wiremock` tests wherever the engine changes. Frontend: strict TS, `pnpm check` clean.
- Cargo env: `CARGO_INCREMENTAL=0 CARGO_TARGET_DIR=/home/senuka/Documents/Code/FitGal-DL/target` (shared; `cargo clean` it if the disk drops under 3 GB).
- No schema bump: `StoredFile.link_replaced` uses `#[serde(default, skip_serializing_if = …)]`.
- UI: no status colour or amber on selection chrome; motion only through `--dur-*` tokens (off under reduced motion); no UI kit, emoji icons, cards or glass. The word for the new concept is "checked", never "selected".
- No real downloads beyond 100 MB total. Guide stays paused: append one line per commit to `.superpowers/guide-backlog.md` (never committed). Never commit files listed in AGENTS.md hard rule 4.
- Checks before each Rust commit: `cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` (workspace). Before each frontend commit: `pnpm check` and `pnpm vitest run`.

## Review Focus

- A bulk or file removal that covers every file of a game, while one file is still downloading and an unpack is running: the game must go exactly once, after both stop (Task 1).
- `AddLinks` arriving while the game waits to be dropped: refused with `GameNotFound`, never resurrects it (Task 4).
- Replace, app cancelled right after the engine emptied the `.part`: stored bytes equal the empty file, the row never claims old bytes (Task 2).
- Replace with a link whose id is another file's, or whose name clashes in the game, or with the file's own link: errors or no-op as in section 7, never a second row for one link (Task 3).
- Copied link text pasted back into the add dialog is accepted, including names with spaces, `#`, `%` and non-ASCII (Task 6).

---

### Task 1: Bulk command and last-file removal

**Review:** per-task — destructive operation

**Files:**
- Modify: `crates/fitgal-core/src/queue/api.rs`, `crates/fitgal-core/src/queue/mod.rs`, `crates/fitgal-core/src/queue/manager.rs`, `crates/fitgal-core/src/queue/manager/extraction.rs`
- Test: `crates/fitgal-core/tests/queue/manager.rs` (and the existing manager unit tests that assume an emptied game stays)

**Interfaces:**
- Produces: `pub enum BulkAction { Start, Pause, Retry, Remove { delete_files: bool } }`, `pub enum Selection { Files(Vec<FileId>), Games(Vec<GameId>) }` (both `Debug, Clone, PartialEq, Eq, Serialize, Deserialize`, `snake_case`), `Command::Bulk { action, selection }`, `QueueHandle::bulk(&self, action: BulkAction, selection: Selection) -> Result<(), QueueError>`. Re-exported from `queue/mod.rs`.

- [ ] **Step 1: Failing tests** (names are the spec): `bulk_pause_of_files_pauses_idle_files_in_the_same_reply_and_tells_running_files_to_stop`, `bulk_start_on_files_resumes_only_paused_files`, `bulk_start_on_games_also_retries_failed_files`, `bulk_retry_touches_only_failed_files`, `bulk_ignores_unknown_ids_without_error`, `bulk_remove_of_files_keeps_other_files_and_deletes_bytes_only_with_the_switch`, `removing_every_file_of_a_game_removes_the_game` (idle files), `removing_every_file_of_a_game_with_a_running_file_drops_it_after_the_task_stops`, `removing_every_file_while_extracting_drops_the_game_after_the_run_stops` and `removing_some_files_resets_extraction_to_not_started`. Rewrite, deliberately, any existing single-file `Remove` test that expects an emptied game to remain (section 6.4, call 17).
- [ ] **Step 2: Run** `cargo test -p fitgal-core queue` — expect FAIL (types missing).
- [ ] **Step 3: Implement** the types and `Command::Bulk`. In `manager.rs` turn the `start/pause/retry/remove` loops into private functions taking `&[FileId]` and let `Target` and `Selection` both resolve to ids (Games resolve to their files; `Start` on `Games` keeps `Target::Game` semantics, on `Files` `Target::File` semantics; `Remove` on `Games` behaves like `Target::Game`). In the remove path, compare the ids with the game's current ids and insert the game into `pending_game_removal` before stopping anything when they are equal (section 6.4). Do not delete unpacked output for a file-id removal. Call `finish_game_removals` at the end of `handle_extract_finished` on every path; run files-removal extraction handling through `extractions_before_remove` with a `Reset` stop. Keep every existing command working through the same functions.
- [ ] **Step 4: Run** `cargo test -p fitgal-core` — expect PASS; then fmt and clippy.
- [ ] **Step 5: Commit** `feat(queue): bulk command and last-file game removal`

### Task 2: Replaced-file flag and the engine's size rule

**Review:** per-task — persisted format

**Files:**
- Modify: `crates/fitgal-core/src/queue/manager.rs` (`File`, progress application), `crates/fitgal-core/src/store/state_file.rs`, `crates/fitgal-core/src/download/mod.rs` (`Destination`), `crates/fitgal-core/src/download/engine.rs` (`negotiate`), `crates/fitgal-core/src/download/retry.rs` (`download_file`), `crates/fitgal-core/src/queue/worker.rs` (builds `Destination`)
- Test: `crates/fitgal-core/tests/download/once.rs`, `crates/fitgal-core/tests/download/retry.rs`, unit tests in `state_file.rs`

**Interfaces:**
- Produces: `File.link_replaced: bool`, `StoredFile.link_replaced: bool` (`#[serde(default, skip_serializing_if = "is_false")]`), `Destination.restart_on_size_change: bool`.

- [ ] **Step 1: Failing tests:** `state_file`: `link_replaced_round_trips`, `link_replaced_is_omitted_when_false`, `a_file_saved_before_the_flag_loads_with_it_false`. `once.rs` (wiremock): `replaced_file_with_the_same_size_resumes_with_a_range_request`, `replaced_file_with_a_different_size_empties_the_part_and_downloads_from_zero` (asserts the second request starts at byte 0 and the final bytes are the new body), `replaced_file_reports_zero_bytes_and_the_new_total_before_asking_again` (read the progress watch), `cancel_after_the_part_was_emptied_leaves_the_last_progress_at_zero`, `size_mismatch_without_the_flag_still_fails` (the two existing mismatch tests stay green). `retry.rs`: `replaced_flag_keeps_the_new_total_for_later_attempts`.
- [ ] **Step 2: Run** `cargo test -p fitgal-core --test download` and `--lib store` — expect FAIL.
- [ ] **Step 3: Implement** per spec 6.2 "Engine rule" and "Progress after the restart": in `negotiate`, a `SizeMismatch` from `agreed_total` with the flag set empties the `.part`, sends one progress report (0 bytes, new total) on the watch, takes the reported total as known and asks again from byte 0, once. `download_file` copies the new total into its `Destination` when the flag is set. The manager's progress application accepts `bytes_done` going down for a `link_replaced` file. Persist the flag in `StoredFile` and pass it into `Destination` from `worker.rs`; leave it set until Done, redownload or a new replace.
- [ ] **Step 4: Run** the same commands plus `cargo test` for the workspace — expect PASS; fmt and clippy.
- [ ] **Step 5: Commit** `feat(download): restart from zero when a replaced file changes size`

### Task 3: Replace a dead link

**Review:** per-task — destructive operation (clears bytes, deletes the old `.part`)

**Files:**
- Modify: `crates/fitgal-core/src/queue/api.rs`, `queue/mod.rs`, `queue/manager.rs`, `crates/fitgal-core/src/error.rs` (if `QueueError` lives there; follow where `QueueError` is defined)
- Test: `crates/fitgal-core/tests/queue/manager.rs`

**Interfaces:**
- Consumes: `File.link_replaced` (Task 2).
- Produces: `pub enum LinkEditError { NotFound, Busy, NotReplaceable, DuplicateLink, DuplicateFilename }`, `Command::ReplaceLink { file: FileId, link: ParsedLink, reply: oneshot::Sender<Result<(), LinkEditError>> }`, `QueueHandle::replace_link(&self, file: FileId, link: ParsedLink) -> Result<(), QueueError>` with `QueueError::LinkEdit(#[from] LinkEditError)`.

- [ ] **Step 1: Failing tests**, one per rule in section 6.2: `replace_link_of_an_unknown_file_is_not_found`, `…_of_a_running_file_is_busy`, `…_of_a_done_file_is_not_replaceable`, `…_to_a_link_used_by_another_file_is_duplicate_link`, `…_to_a_name_used_in_the_game_ignoring_case_is_duplicate_filename`, `…_with_the_files_own_link_only_clears_the_error_and_pauses_a_failed_file`, `replace_link_with_the_same_name_and_known_total_keeps_the_part_and_sets_the_flag`, `replace_link_with_a_different_name_clears_bytes_and_deletes_the_old_part`, `replace_link_with_the_same_name_but_unknown_total_restarts_from_zero`, `replace_link_of_an_unreadable_placeholder_repairs_it_and_deletes_nothing`, `replace_link_on_queued_and_scheduled_files_keeps_their_status`, `a_failed_file_becomes_paused_after_replace`.
- [ ] **Step 2: Run** `cargo test -p fitgal-core queue` — expect FAIL.
- [ ] **Step 3: Implement** in the order of section 6.2's rules; emit `FileChanged` and `GameChanged`, set `dirty`; use `delete_in_background` for the old `.part`.
- [ ] **Step 4: Run** `cargo test -p fitgal-core`; fmt; clippy — expect PASS.
- [ ] **Step 5: Commit** `feat(queue): replace the link of a file`

### Task 4: Add links to an existing game

**Review:** per-task — concurrency (races with pending game removal and extraction)

**Files:**
- Modify: `crates/fitgal-core/src/queue/api.rs`, `queue/mod.rs`, `queue/manager.rs`
- Test: `crates/fitgal-core/tests/queue/manager.rs`

**Interfaces:**
- Produces: `pub struct AddedLinks { pub added: Vec<FileId>, pub skipped: usize }`, `pub enum AddLinksError { GameNotFound, NoLinks, DuplicateLink, DuplicateFilename }`, `Command::AddLinks { game: GameId, links: Vec<ParsedLink>, reply: oneshot::Sender<Result<AddedLinks, AddLinksError>> }`, `QueueHandle::add_links(&self, game: GameId, links: Vec<ParsedLink>) -> Result<AddedLinks, QueueError>` with `QueueError::AddLinks(#[from] AddLinksError)`. Serialize `AddedLinks` for IPC.

- [ ] **Step 1: Failing tests:** `add_links_skips_links_already_in_the_game`, `add_links_refuses_a_link_that_belongs_to_another_game`, `add_links_refuses_a_link_listed_twice_in_the_batch`, `add_links_refuses_a_name_clash_ignoring_case`, `add_links_with_only_known_links_adds_nothing_and_is_not_an_error`, `add_links_with_an_empty_list_is_no_links`, `add_links_to_a_missing_game_is_game_not_found`, `add_links_to_a_game_marked_for_removal_is_game_not_found`, `add_links_appends_paused_files_in_paste_order_and_emits_game_changed`, `add_links_resets_a_finished_extraction_to_not_started`, `add_links_stops_a_running_extraction`.
- [ ] **Step 2: Run** `cargo test -p fitgal-core queue` — expect FAIL.
- [ ] **Step 3: Implement** per section 6.3: check order is game exists and not in `pending_game_removal`, empty list, cross-game/in-batch duplicates (whole call refused), skip in-game ids, name clashes, then append and reset extraction like removal does. Emit one `GameChanged`.
- [ ] **Step 4: Run** `cargo test -p fitgal-core`; fmt; clippy — expect PASS.
- [ ] **Step 5: Commit** `feat(queue): add links to an existing game`

### Task 5: Tauri commands and `api.ts`

**Files:**
- Modify: `src-tauri/src/commands.rs`, `src-tauri/src/error.rs`, `src-tauri/src/main.rs`, `src-tauri/build.rs` (`COMMANDS`), `src-tauri/capabilities/default.json`, `src/lib/api.ts`, `src/lib/ui.ts` (`RemoveRequest` type only if it compiles here; the dialog change is Task 8)
- Create (generated, tracked): `src-tauri/permissions/autogenerated/{bulk_action,replace_link,add_links}.toml`
- Test: `src-tauri/src/error.rs` unit tests

**Interfaces:**
- Consumes: `BulkAction`, `Selection`, `replace_link`, `add_links`.
- Produces: tauri commands `bulk_action(action: BulkAction, selection: Selection)`, `replace_link(file_id, link: String)` (runs `parse_link` first), `add_links(game_id, links: Vec<String>) -> AddedLinks` (parses, adds, then `bulk_action(Start, Files(added))`; never `Start(Game)`); `api.bulkAction(action, selection)`, `api.replaceLink(fileId, link)`, `api.addLinks(gameId, links)`; TS types `BulkAction`, `Selection`, `AddedLinks` matching the serde shapes; `AppError` kinds `file_busy` ("Pause the file before replacing its link."), `not_replaceable`, reuse `duplicate_link`, `duplicate_filename`, `game_not_found` (section 6.6 Wiring).

- [ ] **Step 1: Failing tests** in `error.rs`: `link_edit_errors_map_to_their_kinds_and_messages`, `add_links_errors_map_to_existing_kinds`.
- [ ] **Step 2: Run** `cargo test -p fitgal-app error` (use the crate name in `src-tauri/Cargo.toml`) — expect FAIL.
- [ ] **Step 3: Implement** the three commands and error mapping; register in `main.rs` `generate_handler!`, `build.rs`, `capabilities/default.json`; regenerate the permission toml files with a build (`cargo build` regenerates them) and commit them.
- [ ] **Step 4: Run** the Rust checks and `pnpm check` — expect PASS.
- [ ] **Step 5: Commit** `feat(app): bulk, replace-link and add-links commands`

### Task 6: Pure check logic

**Files:**
- Create: `src/lib/checks.ts`, `src/lib/checks.test.ts`

**Interfaces:**
- Produces: `toggle(checked: ReadonlySet<number>, id: number): Set<number>`, `rangeTo(order: number[], anchor: number | null, id: number, on: boolean): Set<number>` (range inclusive in list order, set to the clicked row's new state), `allState(order: number[], checked: ReadonlySet<number>): "none" | "some" | "all"`, `setAll(order: number[], on: boolean): Set<number>`, `prune(checked, order): Set<number>`, `fileBulk(files: FileView[]): { action: "pause" | "start" | "retry" | "remove"; count: number }[]` (zero-count actions omitted), `gameBulk(games: GameView[]): { pause: boolean; start: boolean }`, `linkUrl(file: FileView): string`, `linkCopyText(file: FileView): string`, `linksText(files: FileView[]): string`. Ids are the numeric ids the views use; if they are branded or strings, match that type.

- [ ] **Step 1: Failing tests:** `range_selects_between_anchor_and_clicked_row_in_both_directions`, `range_with_no_anchor_acts_on_the_single_row`, `a_plain_toggle_moves_the_anchor` (anchor held by the caller; test the contract in `rangeTo`), `all_state_is_indeterminate_for_some`, `prune_drops_ids_that_left_the_list`, `file_bulk_counts_each_action_by_status` (PAUSE: Queued, active, WaitingForSchedule; RESUME: Paused; RETRY: Failed; REMOVE: all; zero-count omitted), `game_bulk_offers_resume_when_any_game_has_a_paused_or_failed_file`, `link_url_uses_the_canonical_host_even_for_www_links`, `link_copy_text_appends_the_percent_encoded_file_name_as_a_fragment`, `link_copy_text_round_trips_through_the_link_parser_for_spaces_hash_percent_and_non_ascii_names` (compare with how the paste dialog's parser reads a fragment; if the parser is Rust-only, assert the encoding against `encodeURIComponent` fixtures and add one Rust unit test in `fitgal-core` `parse_link` with the same fixtures).
- [ ] **Step 2: Run** `pnpm vitest run src/lib/checks.test.ts` — expect FAIL.
- [ ] **Step 3: Implement** the functions in `checks.ts`; pure, no DOM.
- [ ] **Step 4: Run** `pnpm vitest run` and `pnpm check` — expect PASS.
- [ ] **Step 5: Commit** `feat(ui): pure check and link-text logic`

### Task 7: File list checkboxes, bar, links, replace form

**Files:**
- Modify: `src/lib/components/FileList.svelte`, `src/lib/components/FileRow.svelte`, `src/lib/status.ts` (row actions: COPY LINK, REPLACE LINK on `Failed` and `Paused`), `src/lib/ui.ts`/`src/app.css` tokens only as needed
- Test: `src/lib/status.test.ts`

**Interfaces:**
- Consumes: `checks.ts` (Task 6), `api.bulkAction`, `api.replaceLink` (Task 5). `RemoveDialog` opens through the existing request mechanism; the `files` target arrives in Task 8, so the bar's REMOVE calls the existing `RemoveRequest` path with a placeholder target type already declared in `ui.ts` by this task.
- Produces: `FileList` owns `checked` and the anchor, prunes on file changes; props needed by Task 8 are only the `RemoveRequest` shape.

- [ ] **Step 1: Failing test** in `status.test.ts`: `file_actions_offer_replace_link_only_for_failed_and_paused_files`.
- [ ] **Step 2: Run** `pnpm vitest run src/lib/status.test.ts` — expect FAIL.
- [ ] **Step 3: Implement** section 6.6 "File list": checkbox column, header select-all with `indeterminate`, selection bar replacing the summary (count `aria-live="polite"`, actions from `fileBulk`, CLEAR), the muted link line with `title`, COPY LINK, one-at-a-time REPLACE LINK form (focused field, REPLACE/CANCEL, backend message under the field, Escape cancels). Shift-click and Shift+Space use `rangeTo`.
- [ ] **Step 4: Run** `pnpm check`, `pnpm vitest run`; then live-check in `pnpm tauri dev` (`LD_LIBRARY_PATH=/tmp/jxlshim`): select, Shift range, bulk PAUSE/RESUME/RETRY, copy, replace with a bad host and a good link. Apply the AGENTS.md UI checklist by hand (no impeccable skill exists): status colours only on file marks, no amber, tokens only, reduced motion.
- [ ] **Step 5: Commit** `feat(ui): file checkboxes, bulk bar, link copy and replace`

### Task 8: Remove dialog for file sets, focus panel actions, add-links dialog

**Review:** per-task — destructive operation (disk deletion switch)

**Files:**
- Modify: `src/lib/components/RemoveDialog.svelte`, `src/lib/ui.ts` (`RemoveRequest.target: Target | { files: FileId[] }`), `src/lib/components/FocusPanel.svelte` (ADD LINKS, COPY ALL LINKS with 1.5 s `COPIED`), `src/lib/components/PasteDialog.svelte` (`addTo: { id: GameId; name: string } | null`), `src/lib/components/FileList.svelte` (row and bar REMOVE open the dialog with `{ files }`)
- Test: add a unit test next to the pure helper if one is extracted (for example the dialog copy text), else rely on the live check

**Interfaces:**
- Consumes: `api.bulkAction`, `api.addLinks`, `linksText`.

- [ ] **Step 1: Failing test:** if the dialog text is built by a pure helper (for example `removeText(count, coversWholeGame)` in `ui.ts`), test `remove_text_names_the_file_count_and_warns_when_the_game_goes_too` and `remove_text_says_only_the_removed_files_are_deleted_and_the_folder_and_unpacked_files_stay`. Run `pnpm vitest run` — expect FAIL.
- [ ] **Step 2: Implement** the dialog per section 6.4: switch off on every open, Cancel focused first, count line, "This removes the game too." when the removal covers every file, off-state note "Keeps the downloaded bytes on disk.", on-state text from section 6.4; `{ files }` calls `api.bulkAction({ remove: { delete_files } }, { files })`.
- [ ] **Step 3: Implement** `PasteDialog` `addTo` per section 6.3: hidden name, folder and schedule controls, title `Add links to <name>`, all accepted rows go to the game, `ChooseFiles` review stays for more than one file, primary button calls `api.addLinks`, `Nothing new: all links are already in this game.` message when `added` is empty. `FocusPanel` ADD LINKS opens it; Ctrl V still starts a new game.
- [ ] **Step 4: Run** `pnpm check`, `pnpm vitest run`; live check: remove with the switch off then on (watch the disk), remove the last file (game goes), add links with a duplicate, COPY ALL LINKS (read the clipboard).
- [ ] **Step 5: Commit** `feat(ui): remove file sets, add links dialog, copy all links`

### Task 9: Sidebar game checkboxes and bar

**Files:**
- Modify: `src/lib/components/Sidebar.svelte`
- Test: covered by `checks.test.ts` (`gameBulk`); live check for the rest

**Interfaces:**
- Consumes: `checks.ts`, `api.bulkAction({ start | pause }, { games })`.

- [ ] **Step 1: Implement** section 6.6 "Sidebar": each `<li>` becomes checkbox + existing button; checkbox revealed on hover, focus-within or when any game is checked (reveal within `--dur-fast`); select-all in the brand row; foot bar above `+ Paste links` with count (`aria-live="polite"`), PAUSE/RESUME from `gameBulk`, CLEAR; checks pruned when games leave. Header Pause all and Resume all unchanged.
- [ ] **Step 2: Run** `pnpm check`, `pnpm vitest run`; live check in `pnpm tauri dev`: tile still opens the game, Shift range, bulk PAUSE/RESUME, reduced motion off. Apply the UI checklist by hand.
- [ ] **Step 3: Commit** `feat(ui): sidebar game checkboxes and bulk bar`

---

## Self-Review

- **Spec coverage:** G1 Tasks 6-7; G2 Tasks 6, 9; G3 Task 1; G4 Tasks 6-8; G5 Tasks 2-3, 7; G6 Tasks 4, 5, 8; G7 Tasks 1, 8; state and migration Task 2; edge cases map to the tests named in Tasks 1-4.
- **Types:** `BulkAction`, `Selection`, `AddedLinks`, `link_replaced`, `restart_on_size_change` named identically across Tasks 1-5.
- **Ordering:** Tasks 1-4 share `queue/manager.rs` and run in order; 6 can run in parallel with 1-5; 7 needs 5 and 6; 8 needs 5-7; 9 needs 5 and 6.
