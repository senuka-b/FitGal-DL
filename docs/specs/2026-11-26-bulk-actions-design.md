# Bulk actions and link management

Status: draft for owner approval · Date: 2026-11-26 · Branch: `feature/bulk-actions` (from `develop` d963e1a)

Marking: **[owner]** = decided by the owner. **[agent]** = a call the agent made; each one is also listed in section 10 so it can be checked in one place.

## 1. Intent

Today every action in the library works on one file, one game, or everything. Two gaps follow:

1. A user who wants to pause, resume, retry or remove a handful of files (or games) has to click each one.
2. Once a game is added, its links are a black box. The user cannot see or copy them, cannot fix a link that died, cannot add links later, and cannot drop a few files except one at a time.

This feature adds **multi-select with bulk actions** on the file list and the sidebar, and **link management** for a game: view and copy, replace a dead link, add links, remove files.

## 2. Goals, non-goals, anti-goals

**Goals**
- G1. The file list has a checkbox per row, Shift-click range select and a header select-all. With at least one file checked, a bar above the list shows the count and the actions that apply: PAUSE, RESUME, RETRY, REMOVE. Each action touches only the checked files whose status allows it. **[owner]**
- G2. The sidebar has a checkbox per game tile with the same range and select-all behaviour. With at least one game checked, a bar at the sidebar foot offers PAUSE and RESUME for the checked games. The header "Pause all" and "Resume all" stay. **[owner]**
- G3. A bulk action is one command carrying a list of targets, applied in one `QueueManager` message: nothing else runs in the middle, and files with a running task are told to stop in that same message. **[agent]** (the owner left the backend shape to the agent)
- G4. Every file row shows its full `https://fuckingfast.co/<link_id>` link with a copy button. The game offers "Copy all links". **[owner]**
- G5. Replace a dead link: a row action with a small field, validated by the existing link rules. **[owner]** Partial bytes are kept only if the new link has the same file name and the same size; otherwise the file restarts from zero. **[agent]** (proposal)
- G6. Add links to an existing game by reusing the add dialog (paste, text file, FitGirl page import) aimed at that game. Links already in the game are skipped. **[owner]**
- G7. Remove files from a row or from the multi-file selection, through the existing confirm dialog with an "also delete from disk" switch, default off. Downloading files are paused first. **[owner]**

**Non-goals**
- A single text-box editor that shows all links and applies a diff. The owner rejected it: it is ambiguous and can silently lose progress. **[owner]**
- Bulk REDOWNLOAD, bulk "replace links", bulk copy of only the checked links, drag-select, and selection across several games' file lists.
- Bulk REMOVE of games from the sidebar (the focus panel's REMOVE and the Delete shortcut stay the way to remove a game).
- Bulk REMOVE of games: now in B11 (docs/specs/2026-11-27-ux-feedback.md §5.7).
- Remembering checks across game switches, restarts or sessions.
- Changing a game's folder or name.
- Network lookups at edit time (the app makes none at add time either: FR-2a). Sizes are checked by the engine when the file next downloads (section 6.2).

**Anti-goals**
- A half-applied bulk action: some files changed, others not, because other commands interleaved. (Running files settling a moment later, after being told to stop in the same message, is not that.)
- Silently losing downloaded bytes, or silently keeping bytes that belong to a different file.
- Any status colour or amber on the selection chrome. Status colours mark file state and amber means "waiting for you"; checking a row is neither.

## 3. Constraints

- AGENTS.md hard rules apply: only `https://fuckingfast.co/…` and `https://www.fuckingfast.co/…` links are valid, `.com` is not (rule 5); no real downloads beyond the 100 MB test allowance; the guide stays paused (a backlog line is appended after each commit).
- One `QueueManager` task owns all state behind an mpsc channel; no new shared lock.
- UI: AGENTS.md "UI" and `docs/specs/2026-11-24-ui-library.md` § Colour, plus the UI polish just merged: game-colour edges (`--game`, `--game-edge`), fixed status colours on small marks only, motion at most 300 ms through the `--dur-*` tokens, everything off under `prefers-reduced-motion` (the tokens already go to 0 ms). No UI kit, no emoji icons, no cards, no glass, no eyebrow labels. The impeccable critique runs before the UI is committed.
- Rust: `thiserror`, no `unwrap`/`expect` outside tests, `//!` and `///` docs, `wiremock` tests wherever the download engine changes. Frontend: strict TS, `pnpm check` clean.

## 4. Evidence: what exists today

- `queue/api.rs`: `Target { File(FileId), Game(GameId), All }` (`Copy`), `Command::{Start, Pause, Retry, Redownload, Remove{target, delete_files}, AddGame{..}, …}`, `QueueHandle` with one method per command.
- `queue/manager.rs`: `handle_command` runs one command to the end before the next message is read, so a command is already atomic against the manager's state. `start/pause/retry/remove` loop over `file_ids(target)`; per file they use `state::apply` (a file whose status does not allow the event is ignored), `stop_running` with a `StopIntent` (`Pause`, `Remove{delete_files}`, …) and `remove_idle`. State is saved on a tick through `dirty`.
- A removed running file: its task is cancelled (`StopIntent::Remove`), the `.part` is flushed, then `remove_idle` runs and, if asked, deletes the files in the background. This is already "pause first, then remove".
- `remove_idle` leaves a game with zero files; `game_status(&[])` is `Done`.
- `extractions_before_remove(Target::File)` stops a running extraction on that game and resets it to `NotStarted`.
- `Destination { folder, filename, known_total }` feeds the engine. `agreed_total(known, reported)` returns `SizeMismatch` when both exist and differ; tests `total_different_from_the_known_total_is_size_mismatch` (`tests/download/once.rs`) and `total_changing_between_attempts_is_size_mismatch` (`tests/download/retry.rs`) pin that.
- `File { id, link: ParsedLink, status, bytes_done, bytes_total, attempts, last_error }`. `ParsedLink` has private fields and is built only by `parse_link`. `FileView` carries `link_id` and `filename`, not the URL.
- `state_file.rs`: `StoredFile` has `id, link, status, bytes_done, bytes_total, attempts, last_error`; `SCHEMA_VERSION = 1`; later additions use `#[serde(default, skip_serializing_if = …)]` and no version bump (`scheduled`, `extraction`, `delete_archives`). An unreadable saved link loads as the placeholder `UNREADABLE_LINK`, status `Failed`, and `refuse_unreadable` blocks start, retry and redownload for it.
- Frontend: `FileList.svelte` and `FileRow.svelte` (actions from `fileActions(file)` in `status.ts`, row `<li>` with `--status` colours), `Sidebar.svelte` (a tile is one `<button>` inside an `<li>`), `FocusPanel.svelte`, `RemoveDialog.svelte` (`RemoveRequest {target, name}`, "also delete files" default off, Cancel focused first), `PasteDialog.svelte` (parse, review through `ChooseFiles`, `api.addGame` per game), `Header.svelte` (`api.pause("all")`, `api.start("all")`). `selection.ts` already means "the game open in the library"; the new concept is called **checked** to avoid a clash.
- Commands cross IPC through `src-tauri/src/commands.rs`, `build.rs` `COMMANDS`, `main.rs` `generate_handler!`, `capabilities/default.json` and the tracked `permissions/autogenerated/*.toml`.

## 5. Approaches

### Bulk backend
| | Approach | Trade-off |
|---|---|---|
| **A (chosen) [agent]** | One new `Command::Bulk { action, selection }`, where `selection` is a list of file ids or a list of game ids. | One manager message, one pass, one save. The existing per-target code is reused by turning its loops into functions over a list of ids. |
| B | The UI sends N single-target commands. | Each command is atomic but the set is not: another command, a finishing download or a save tick can land between them, and the UI sees intermediate states. Rejected by the owner's wording. |
| C | Make `Target` hold a `Vec`. | `Target` is `Copy` and is used by every command and by the tauri layer; a `Vec` breaks that for no gain. |

### Link edit (owner chose option 1)
| | Approach | Trade-off |
|---|---|---|
| **1 (chosen) [owner]** | Per-action edits: replace a dead link on a row, add links through the add dialog, remove files from rows or the selection. | Each action has one clear meaning and one clear effect on progress. |
| 2 (rejected [owner]) | One text box with all links; the app diffs old and new. | Ambiguous (is a changed line a replace or a remove plus an add?) and can silently lose progress. |

### Keeping bytes on replace (the size check) **[agent]**
| | Approach | Trade-off |
|---|---|---|
| **A (chosen)** | Same name: keep the `.part`, `bytes_done` and `bytes_total`, and mark the file `link_replaced`. The engine treats a size disagreement on a `link_replaced` file as "a different file": it empties the `.part` and starts from zero. | The check uses the size the host reports at the next download, with no extra request. Needs one engine rule and one stored flag. |
| B | Same name: keep the bytes and let the existing `SizeMismatch` fail the file. | A longer replacement of the same name would append to the old bytes and finish "verified" with the wrong content, or the file fails with no way forward except REDOWNLOAD. |
| C | Always restart from zero on replace. | Simplest and safe, but discards hours of progress for the common case (the same file re-uploaded). |

## 6. Design

### 6.1 Bulk command (`fitgal-core`)

New types in `queue/api.rs`, re-exported from `queue/mod.rs`:

```rust
/// What a bulk command does to each target.
pub enum BulkAction { Start, Pause, Retry, Remove { delete_files: bool } }
/// The targets of a bulk command: files or games, never a mix.
pub enum Selection { Files(Vec<FileId>), Games(Vec<GameId>) }
// both: Debug, Clone, PartialEq, Eq, Serialize, Deserialize, snake_case
Command::Bulk { action: BulkAction, selection: Selection }
QueueHandle::bulk(&self, action: BulkAction, selection: Selection) -> Result<(), QueueError>
```

Rules:
- The manager resolves the selection to file ids (files as given, games to their files), then runs the same per-file code `Start`/`Pause`/`Retry`/`Remove` run today. A file that no longer exists is skipped; a file whose status does not allow the action is ignored by the state machine. Nothing is an error.
- `Start` with `Selection::Files` is `Target::File` semantics (only `Paused` files resume). `Start` with `Selection::Games` is `Target::Game` semantics (also retries `Failed` files), which is what the existing per-game RESUME and "Resume all" do. **[agent]**
- `Remove` with `Selection::Games` behaves like `Target::Game` (the whole game goes, with its unpacked output when `delete_files`). The UI does not use it; it exists because the implementation is shared. **[agent]**
- The per-target `Start`/`Pause`/`Retry`/`Remove` commands stay (header, keyboard shortcuts, the focus panel use them); both paths call the same internal functions that take a slice of ids.
- Atomic means: one `handle_command` call, so no other command, task report or save tick runs in the middle, and every file that has no running task changes status inside that call. A running file is told to stop in the same call and settles when its task reports (`StopIntent`), exactly like a single-file PAUSE or REMOVE today; there is no "pausing" state and snapshots are not held back (call 16). The events for the changed files are sent back to back in that call, in file order. A single combined event is not added. **[agent]**
- Tauri command `bulk_action(action: BulkAction, selection: Selection)`.

### 6.2 Replace a dead link

```rust
Command::ReplaceLink { file: FileId, link: ParsedLink, reply: oneshot::Sender<Result<(), LinkEditError>> }
QueueHandle::replace_link(&self, file: FileId, link: ParsedLink) -> Result<(), QueueError>   // LinkEditError wrapped by `QueueError::LinkEdit(#[from])`
pub enum LinkEditError { NotFound, Busy, NotReplaceable, DuplicateLink, DuplicateFilename }
```

Tauri command `replace_link(file_id, link: String)`: `parse_link` first, so the existing rules answer (wrong host, `.com`, no file id, no file name), with the existing `LinkError` messages.

Manager rules, in this order:
1. Unknown file: `NotFound`.
2. The file has a running task (`Resolving`, `WaitingForUser`, `Downloading`, `Verifying`, `Retrying`): `Busy`. The UI offers the action only where it can work and tells the user to pause first. **[agent]** (refusing is simpler and safer than swapping a link under a running task)
3. `Done`: `NotReplaceable` (nothing is dead).
4. The new link's file id belongs to another file in the queue: `DuplicateLink`. The new file name equals (ignoring case) another file's name in the same game: `DuplicateFilename`. The file's own id and name do not count.
5. Apply. The file's status stays what it was (`Failed` becomes `Paused`, so a click on RESUME or RETRY is a conscious step; `Paused`, `Queued`, `WaitingForSchedule` stay). `attempts` and `last_error` clear. **[agent]**
   - **Same file name** (exact match) **and a known `bytes_total`**: keep the `.part`, `bytes_done` and `bytes_total`; set `link_replaced = true`.
   - **Otherwise** (different name, or same name but the old total was never learned, so the sizes cannot be compared): `bytes_done = 0`, `bytes_total = None`, `link_replaced = false`; the old `.part` and nothing else is deleted in the background (a parts-only `delete_in_background`, so a finished file at the old name, as with `Failed(DestinationExists)`, is never touched), and the `deleting` key still keeps the scheduler from racing it. **[agent]**
   - The old placeholder link of an unreadable file is replaced like any other, and no delete is queued for it (there is nothing on disk under that name). This makes a damaged saved link repairable.
6. A running extraction cannot exist (the game has a non-done file), so nothing to stop.
7. Emit `FileChanged`, `GameChanged` (the release label comes from file names), set `dirty`.

**Engine rule (`download/`).** `Destination` gains `restart_on_size_change: bool` (set from `File.link_replaced`). In `negotiate`, when `agreed_total(dest.known_total, reported)` would fail with `SizeMismatch` and the flag is set, the engine empties the `.part` (if the plan appended to it), takes the reported total as the new known total and asks again from byte 0, once. A body that then disagrees with its own total still fails as before. Without the flag nothing changes: both existing size-mismatch tests keep passing. The retry loop (`download_file`) copies the new total into its own `Destination` for later attempts when the flag is set (today it only does so while the total is unknown), otherwise a retry would compare against the old total and restart again, losing the progress of the first attempt. The manager copies the new total and `bytes_done = 0` into the file through the normal progress path. The flag stays set until the file is `Done`, redownloaded or its link is replaced again; leaving it set is harmless. **[agent]**
**Progress after the restart.** When the engine empties the `.part` it sends one progress report (`bytes_done = 0`, `bytes_total = new total`) through the existing `watch` channel before it asks again, and the manager applies it through the normal progress path, which must accept `bytes_done` going down for a `link_replaced` file. If the task is cancelled or fails before the first body byte, the last report already says 0 and the new total, so the stored numbers match the empty `.part`. A crash in that window is repaired by `recover_from_disk` on load (it sets `bytes_done` from the `.part` length). **[agent]**

Why this satisfies "same file name and size": the name is compared at replace time, from the link; the size is compared by the host's own answer on the next download, which is the only moment the app learns it (FR-2a). A file whose old total was never learned cannot be compared, so its bytes are not kept (see step 5).

The engine rule covers every answer shape. The check sits where `negotiate` calls `agreed_total`, which sees the total from a 206 (`Content-Range`) and a 200 (`Content-Length`). A 206 with a differing total empties the `.part` and asks again from byte 0. A 200 (the host ignored the range) already writes from the start, so the new total is simply accepted. A 416 already restarts from zero by itself.

### 6.3 Add links to an existing game

```rust
Command::AddLinks { game: GameId, links: Vec<ParsedLink>, reply: oneshot::Sender<Result<AddedLinks, AddLinksError>> }
pub struct AddedLinks { pub added: Vec<FileId>, pub skipped: usize }
pub enum AddLinksError { GameNotFound, NoLinks, DuplicateLink, DuplicateFilename }   // wrapped by QueueError::AddLinks(#[from])
QueueHandle::add_links(&self, game: GameId, links: Vec<ParsedLink>) -> Result<AddedLinks, QueueError>
```

- A link whose file id is already in **this** game is skipped (counted in `skipped`). A link whose id is in **another** game, or is listed twice in the batch, refuses the whole call with `DuplicateLink` (the same rule as `AddGame`, atomic). After skipping, a file name equal (ignoring case) to an existing file of the game or to another new link refuses with `DuplicateFilename`. No links left after skipping is not an error: `added` is empty and the dialog says so.
- New files are `Paused` and go after the existing files, in paste order, like `AddGame`.
- The game's extraction is reset the way removing a file does it: a running run is stopped and the state returns to `NotStarted` (a game that was unpacked now has files that are not). The UI has no `FileAdded` event, so the manager emits `GameChanged(game_view)`, which carries all files. **[agent]** (no new event type; verified: `queue.svelte.ts` replaces the whole game, files included, on `GameChanged`)
- The tauri command `add_links(game_id, links: Vec<String>)` validates with `parse_link`, calls `add_links`, then starts **only the new files** with `bulk_action(Start, Files(added))`. It must not use `Start(Game)`: that would resume files the user had paused on purpose. A scheduled game follows the usual rule (`apply_schedule` turns the queued files into `WaitingForSchedule` outside the window).
- `PasteDialog` gains an optional prop `addTo: { id: GameId; name: string } | null`. With it set: the name, folder and "Only download in the schedule window" controls are hidden; the dialog title is `Add links to <name>`; all accepted rows go to that game regardless of FitGirl groups; the existing review (`ChooseFiles`) still opens for more than one file; the primary button calls `api.addLinks`. Rows already in the queue keep showing as rejected (`already_in_queue`), which is the visible form of "skip links already in the game". The game's origin is not changed. Entry point: an ADD LINKS button in the focus panel's actions. The Ctrl V shortcut still starts a new game.

### 6.4 Remove files

- The row's REMOVE and the selection bar's REMOVE open the existing `RemoveDialog`. `RemoveRequest.target` becomes `Target | { files: FileId[] }`; for `files` the dialog calls `api.bulkAction({ remove: { delete_files } }, { files })`. The text says how many files ("Remove 3 files from <game>?"). The switch "Also delete the files from disk" starts off every time, Cancel keeps first focus (unchanged).
- Downloading files: `StopIntent::Remove` already cancels the task, flushes the `.part`, and only then removes and (if asked) deletes. Nothing new. Without the switch the `.part` of a removed file stays on disk (as today). **[agent]** (documented in the dialog text: "Keeps the downloaded bytes on disk." for the off state)
- **Removing the last file of a game removes the game.** **[agent]** An empty game shows as `Done` and offers nothing useful. Applies to every file removal (row or selection), also through the old single-file `Remove`. The game is dropped through `pending_game_removal`/`finish_game_removals`. The unpacked output is **not** deleted (only a game removal that was asked for as a game does that): removing files is about the downloaded files. If a run was extracting, it is stopped first and the game goes when it has stopped. `handle_extract_finished` must call `finish_game_removals` on that path too (today only its `Remove` branch does). The dialog says "This removes the game too." when the removal covers every file of the game.
- **The library entry goes with the game.** **[agent]** Dropping the game makes the bridge send `LibraryAction::Forget`, so its library entry (chosen executable, play time, install state) is forgotten too. This stays; the dialog says so when the library holds something about the game (installed, a chosen executable or play time): "This removes the game too, and forgets it in the library (play time and the chosen executable)." Without such state the plain "This removes the game too." is shown. The pure check is `libraryHasState` in `ui.ts`, read from `libraryStore` by `RemoveDialog`.
- **Deciding "covers every file".** `bulk`/`remove` compares the resolved file ids with the game's current file ids at command time. When they are equal, the game is inserted into `pending_game_removal` in that same message, before any running task is told to stop. `finish_game_removals` then drops it once its files are gone and no extraction is running. An `AddLinks` message that arrives in between is refused (`GameNotFound`), so a game never regains files after being marked. The UI already handles `GameRemoved` for the open game (the focus panel and the list close as they do for a game removal); the remove dialog closes when the command returns. Existing tests of the old single-file `Remove` that expect an empty game to remain are rewritten, because the behaviour change is intended.
- A removal that covers all files of several games is not possible from the UI (the file list shows one game).
- **What "also delete from disk" deletes.** For each removed file: its `.part` and its finished file (the existing `delete_downloaded_files`), nothing else. Never the game folder, never other files in it, never the unpacked output, also when the last file goes and the game is dropped (the empty folder stays). The dialog says so: "Deletes the downloaded files of these N files. The game folder and unpacked files stay."
- **Unpacked output.** Removing some or all files of a game never deletes its unpacked output. If a run is active it is stopped with `Reset` and the game's state goes back to `NotStarted` (the files changed under it), so the UI offers UNPACK again once the remaining files are done; if the game is now empty it is dropped by `finish_game_removals` once the run's report arrives (the call added to `handle_extract_finished`). A finished `Done` state is kept as it is when only some files are removed: the output on disk is still valid. (Add links keeps the unconditional reset to `NotStarted`, 6.3.)

### 6.5 State and migration

- **No schema bump.** `StoredFile` gains `link_replaced: bool` with `#[serde(default, skip_serializing_if = "is_false")]`, the same recipe as `scheduled`. Files saved before this feature load with `false`; a file never replaced never writes the key. An older build reading a newer file ignores the unknown key (checked: no `deny_unknown_fields` anywhere in `fitgal-core`).
- Copy, view, bulk actions, add links write nothing new: they use existing fields.
- Restart between "replace" and the next download: the stored `link`, `bytes_done`, `bytes_total` and `link_replaced` all persist, so the size check still happens. `recover_from_disk` on load already reconciles `bytes_done` with the `.part` length; for a replaced file with a changed name it finds no `.part` under the new name and sets 0. For a file replaced and then restarted the status is `Paused` (active statuses are never written, scheduled games load as `WaitingForSchedule`): nothing starts by itself (FR-23).
- Add links then restart: new files are saved `Paused` or `Queued` like any other.
- Remove then restart: the state saves on the usual tick and at shutdown; a crash inside the tick window can bring a removed file back as `Paused`, as for every existing command.

### 6.6 Frontend

**Pure logic** in `src/lib/checks.ts` (unit tested, no DOM). The state is a `Set` of ids plus an anchor:
- `toggle(checked, id)`, `rangeTo(order, anchor, id)`: Shift-click selects every id between the anchor and the clicked row (inclusive, in list order); `applyClick(checked, anchor, order, id, shift)` merges that range into the checked set with the clicked row's new state and returns `{ checked, anchor }` (a plain click moves the anchor). `allState(order, checked)` returns `"none" | "some" | "all"` for the header (a native checkbox with `indeterminate` for `some`), `setAll(order, on)`, `prune(checked, order)` drops ids that left the list.
- `fileBulk(files: FileView[]): { action: "pause"|"start"|"retry"|"remove"; count: number }[]`: PAUSE counts `Queued`, active and `WaitingForSchedule` files; RESUME counts `Paused`; RETRY counts `Failed`; REMOVE counts all. An action with count 0 is not shown. `gameBulk(games: GameView[])`: PAUSE when any checked game has a pausable file, RESUME when any has a `Paused` or `Failed` file. **[agent]**
- `linkUrl(file)`: `https://fuckingfast.co/<link_id>` (canonical host, section 10 call 13). `linkCopyText(file)`: the same followed by `#` and the percent-encoded file name, so that pasting the copied text back into the add dialog yields a valid link (the add dialog rejects a link with no file name). `linksText(files)`: one `linkCopyText` per line. **[agent]** (the row shows the owner's form without the fragment; the copied text adds the fragment)

**File list.** `FileList` owns `checked` and the anchor and passes them down; the state resets when the game changes (the panel is already re-created per game by `{#key}`) and is pruned when files leave. Layout:
- `FileRow` gets a leading checkbox column (always visible, native `<input type="checkbox">`, `accent-color: var(--text)`, focus ring as the rest of the app). A checked row gets a `--bg-selected` background; its status dot, bar and text keep their status colours.
- A second muted line under the file name shows `https://fuckingfast.co/<link_id>` in the small size, clipped with ellipsis, full text in `title`. The row's actions gain COPY LINK (copies `linkCopyText`) and, for `Failed` and `Paused` files, REPLACE LINK. REPLACE LINK expands a small form under that row: one text field (focused), REPLACE and CANCEL, the backend's message under the field on error, Escape cancels, only one row is open at a time. On success the form closes and the row shows its new status.
- The list header gets the select-all checkbox before `FILES`. When at least one row is checked, the header's summary line is replaced by the selection bar: `3 selected`, the actions from `fileBulk` (REMOVE in the danger style used by `RemoveDialog`), and CLEAR. The bar sits above the rows, inside `.files`, and takes the place of the summary (no layout jump). It appears with a fade within `--dur-fade`.
- The focus panel gets ADD LINKS and COPY ALL LINKS in its action row next to OPEN FOLDER. COPY ALL LINKS copies `linksText(game.files)` and briefly changes its label to `COPIED` for 1.5 s.

**Sidebar.** The tile `<button>` cannot contain a checkbox (nested interactive content), so each `<li>` becomes a two-part row: the checkbox, then the existing button. The checkbox is shown on hover or keyboard focus within the row and, once any game is checked, on every row **[agent]** (keeps the tile look of the A + B direction when nothing is selected). A select-all checkbox sits in the brand row next to the game count, with the same reveal rule. The bar at the sidebar foot (above `+ Paste links`) shows `2 selected`, PAUSE and/or RESUME from `gameBulk`, and CLEAR, with the neutral rule colour as its top edge. Checks are held in `Sidebar` and pruned when games leave. Clicking the tile still selects (opens) the game; checking is only through the checkbox.

**Wiring.** `api.ts` gains `bulkAction`, `replaceLink`, `addLinks`, the `BulkAction`, `Selection` and `AddedLinks` types, and `RemoveRequest` changes in `ui.ts`. `commands.rs`, `build.rs` `COMMANDS`, `main.rs`, `capabilities/default.json` and the regenerated `permissions/autogenerated/*.toml` get the three commands. `AppError` maps the new errors with their own kinds and messages (`file_busy`: "Pause the file before replacing its link."; `not_replaceable`; `duplicate_link`, `duplicate_filename` reuse the existing messages; `game_not_found`: the existing one).

**Motion and accessibility.** Bars fade in within `--dur-fade`; checkbox reveal in the sidebar within `--dur-fast`; nothing else animates. All through tokens, so reduced motion turns them off. The count line is `aria-live="polite"`. The select-all checkboxes have labels (`Select all files`, `Select all games`). Keyboard: Space toggles a focused checkbox, Shift+Space on a row's checkbox extends the range as Shift-click does.

## 7. Edge cases

| Case | Behaviour |
|---|---|
| Replace while the file is resolving, downloading or retrying | `Busy`; the UI hides the action for active files and the error text says to pause first. |
| Replace a file whose link was never readable (placeholder) | Works, name differs, bytes cleared, nothing deleted from disk. |
| Replace with the same link | The same id and name: nothing changes except `Failed` becomes `Paused` and the error clears; no error. |
| Replace to a link used by another file | `DuplicateLink`; another name clash in the game: `DuplicateFilename`. |
| Replaced file, new size differs | Engine empties the `.part` and starts from zero on the next download; the row's bytes jump to 0 then climb. |
| Replaced file, same name and size | Resumes with a range request from the kept bytes. |
| Bulk action with a file removed meanwhile | Skipped, no error. |
| Bulk PAUSE on a mix | Running and queued files pause; done, failed and paused ones are ignored. |
| Bulk RESUME on a running file whose pause is pending | Becomes a requeue, as for the single-file command (`revive_pausing`). |
| Bulk REMOVE of a running file | Task cancelled, then removed; bytes deleted only with the switch. |
| Bulk REMOVE while extraction runs | The run stops, the game goes back to `NotStarted`; if every file went, the game is removed after the run stops. A finished (`Done`) extraction stays `Done`. |
| Remove the last file | The game goes too (6.4). |
| Add links while the game is extracting or `Done` | Extraction stops/resets; new files start `Paused`, then are started; the game shows `Active` again. |
| Add links to a scheduled game | New files follow the window rule. |
| Add links where a link is already in the game | The review shows it as rejected (`already_in_queue`); with every row rejected the add button is disabled, so the call is never made. |
| Bulk PAUSE or REMOVE that includes a downloading file | Idle files change at once; the downloading file is told to stop and settles when its task reports (call 16). The UI keeps showing it as downloading until then. |
| Add links while the game is about to be removed (last-file removal waiting for a task to stop) | Refused with `GameNotFound`; the game is dropped as planned (call 17). |
| Size changes after a replace, then the app is cancelled or crashes before any body byte | The progress report right after the `.part` was emptied says 0 bytes and the new total, so the stored numbers match the disk; after a crash `recover_from_disk` reconciles on load (call 18). |
| Shutdown with a bulk command in flight | Commands after `Shutdown` are ignored (existing rule). A bulk command is one message, so it is either applied whole or not at all. |
| Restart | Section 6.5. |
| 1,500 files | Plain rows and a `Set`: no virtualisation needed (as in the review screen). |

## 8. Testing

Rust (`CARGO_INCREMENTAL=0 CARGO_TARGET_DIR=/home/senuka/Documents/Code/FitGal-DL/target`, shared):
- `queue/manager.rs` tests and `tests/queue/manager.rs`: bulk start/pause/retry/remove on files and games, status filtering, unknown ids, idle files all changed in the one reply while a running file is only told to stop, remove of a running file with and without `delete_files`, last-file removal drops the game (also while a running file stops and while extracting; the old single-file `Remove` tests are rewritten), `AddLinks` refused for a game marked for removal, replace rules (each error, same name keeps bytes, different name clears and deletes the old `.part`, unreadable placeholder), add links (skip in game, refuse other game, refuse name clash, extraction reset, new files only started).
- `tests/download/once.rs` with `wiremock`: replaced-file resumes with a range request on the same size; on a different reported size it reports 0 bytes and the new total, empties the `.part`, requests again from byte 0 and ends with the right bytes; a cancel right after the truncation leaves the last progress at 0; without the flag the size mismatch still fails. `tests/download/retry.rs`: the flag survives a retry.
- `store/state_file.rs`: `link_replaced` round trip, omitted when false, absent key loads false.
- `src-tauri` `error.rs`: new kinds and messages.

Frontend (vitest): `checks.test.ts` (range both directions, anchor, indeterminate, prune, bulk counts per status, link text and encoding), `queue.test.ts` if `GameChanged` handling needs a case. `pnpm check` clean.

Live (ydotool allowed by the run rules): select with the mouse and Shift, bulk pause and resume on the fake or real queue, replace a link with a bad host and with a good one, add links dialog, copy links (clipboard read), remove with the switch off and on. Any real download stays under the 100 MB allowance. The UI critique runs before the UI commit.

## 9. Left to the builder

Exact CSS values inside the tokens; the internal names of helper functions and their argument order; whether `Selection` ids are checked for duplicates before the pass (harmless either way); the exact wording of dialog text not quoted here; how the tick reveal of sidebar checkboxes is expressed in CSS; the clipboard feedback implementation.

## 10. The agent's calls (check these)

1. One `Command::Bulk` with `BulkAction` and `Selection` (files or games), reusing the single-target code (section 6.1).
2. Bulk RESUME on games also retries failed files (game `Start` semantics, same as "Resume all"); on files only `Paused` resume.
3. Bulk REMOVE of games exists in the backend but has no UI.
4. No combined event: a bulk command emits its per-file events in one burst; a snapshot is never half-applied.
   Wording note (call 16): "snapshot never half-applied" means no other command interleaves and idle files change inside the message; running files settle when their tasks report.
5. Replace is refused with `Busy` while the file has a running task; allowed on `Failed`, `Paused`, `Queued`, `WaitingForSchedule`; a `Failed` file becomes `Paused` after a replace.
6. Replace keeps the bytes only on an exact same file name, and the size is checked by the engine on the next download through a stored `link_replaced` flag (restart from zero on mismatch). Stored additively, no schema bump.
7. Removing the last file of a game removes the game (without deleting unpacked output).
8. Add links: links already in the game are skipped, links in another game refuse the whole call; the new files, and only they, are started; no new event type.
9. The add dialog aimed at a game hides name, folder and schedule switch, sends everything to that game and ignores FitGirl groups.
10. The row shows `https://fuckingfast.co/<link_id>` and copies it with `#<file name>`, so the copy can be pasted back.
11. Shift-click range sets the range to the clicked row's new state; file-list checkboxes always visible, sidebar checkboxes revealed on hover, focus or when any game is checked.
12. The word for the new concept is "checked" (not "selected"), because "selected" already means the open game.
13. Copied and displayed links always use the host `fuckingfast.co`, even for a file added with the `www.` form (both are valid links; the stored URL, with its fragment, is not what the user copies). The id is the same either way.
14. REPLACE LINK is offered only on `Failed` and `Paused` files (a link is "dead" when a download failed or the user has paused it); the backend also accepts `Queued` and `WaitingForSchedule` files, with a test, because refusing them has no benefit.
15. A same-name replace keeps bytes only when the old size was already known; with no known size the file restarts from zero (nothing to compare against). The "also delete from disk" switch deletes only the removed files' `.part` and finished file, never the folder or unpacked output.
16. What "applied in one message" promises: no other command, report or save tick runs in the middle, and every file that is not running changes status inside that message. Files that have a running task are told to stop in that same message and settle to `Paused` or leave the game when their task reports back, as a single-file PAUSE or REMOVE does today. There is no new "pausing" state and no hold-back of snapshots. A snapshot taken right after the command can therefore still show a stopping file as `Downloading` for a moment (section 6.1).
17. Removal that covers every file of a game decides at command time: the manager adds the game to `pending_game_removal` in the same message, for the file-id path as well as the game path. `AddLinks` for a game that is in `pending_game_removal` is refused with `GameNotFound`. The existing single-file `Remove` tests that expect an emptied game to stay are rewritten on purpose (section 6.4).
18. When the engine empties a `.part` because the size changed, it reports `bytes_done = 0` and the new total through the progress channel before it asks again from byte 0, and the manager accepts a `bytes_done` that goes down for a `link_replaced` file. A cancel or failure after that point therefore leaves the stored numbers equal to the empty `.part` (section 6.2).
