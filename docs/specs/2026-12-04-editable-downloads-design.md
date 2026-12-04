# Editable downloads: reopen a game's file checklist

Status: design for approval · Date: 2026-12-04 · Requirements: new FR-73; reverses the B3 non-goals "Changing a game's files after it was added" and "Remembering the selection" (`docs/specs/2026-11-26-selective-download.md` §2) · Builds on: B3 (`ChooseFiles.svelte`, `choose.ts`), B1/B2 origin, B17/FR-72 move refusals

## 1. Intent

The B3 review lets the user leave files out when a game is added (a language pack, bonus content), but only the ticked links are saved, so the choice is forgotten. Getting a skipped file later today means finding the post again and pasting it into **Add links**, where every file shows ticked, including ones the game already has.

The owner wants each game to remember the files left out and to reopen the same checklist from the game, so a file can be ticked back in, or an unwanted one taken out, at any time.

## 2. Goals, non-goals, anti-goals

**Goals**
- G1. Every game added from links remembers the links the user left out.
- G2. **CHOOSE FILES** on a game reopens the B3 checklist: files the game holds are ticked, left-out files are unticked.
- G3. Ticking a left-out file adds it to the game; unticking a held file removes it **and deletes it from disk** after one confirmation that names how many files go.
- G4. Old games added from a FitGirl post or paste URL get their left-out files back by re-reading that page once, on the click.
- G5. The whole change is one queue command, all or nothing: it is refused as a whole or applied as a whole, then saved once.

**Non-goals**
- Local games (FR-65): they have no links; they get no **CHOOSE FILES**.
- Deleting unpacked game output. It cannot be traced back to one archive.
- Fetching file sizes (B3 non-goal stands).
- Re-reading pasted links or a `.txt` file: their text was never saved.

**Anti-goals**
- Any deletion without the confirmation.
- A partial apply: some files deleted while the add part fails.
- Any network request the user did not click for (FR-2a).

## 3. Approaches

| | Approach | Trade-off |
|---|---|---|
| A | The frontend diffs and calls `remove_files`, `add_links` and a new `set_left_out` in a row. | Little Rust, but not atomic: a refused add after a delete leaves the game half-edited and the list stale. |
| **B (owner, 2026-12-04)** | One new queue command `EditFiles { game, add, remove, left_out }`. The `QueueManager` checks everything first, then removes, adds, records `left_out`, saves once. | More Rust, one place for the rules, fits "one task owns all state". Chosen because the delete cannot be undone, so the edit must not half-succeed. |

## 4. Design

### 4.1 Stored data
- `Game` gets `left_out: Vec<ParsedLink>` (in-memory, in the order the checklist showed them).
- `StoredGame` gets `left_out: Vec<String>`, `#[serde(default, skip_serializing_if = "Vec::is_empty")]`. Old files load with an empty list; a game with nothing left out writes nothing, so the file is unchanged for it. No schema version bump.
- Loading is lenient per link: a stored link that no longer parses, or that is also a file of any game, is dropped with a `tracing::warn!` that does not print the link. **(builder call; cost if wrong: one stale entry silently gone.)**
- `GameView` gets `left_out: Vec<LeftOutView>` with `{ link, filename }` so the checklist can draw rows without the network.

### 4.2 Who writes `left_out`
- `add_game(…, left_out)`: the add dialog sends the unticked links of that game (one game: all unticked links; several games: each game's own unticked links).
- `add_links`: links it adds are removed from the game's `left_out`.
- `EditFiles` (below): sets the list from the checklist.
- Removing a file through the existing per-file **Remove** does **not** add it to `left_out`. **(builder call: that action means "gone"; the checklist still shows it for a page game through the re-read.)**
- A left-out link never counts as a duplicate for another game (it is not a file).

### 4.3 The command
`Command::EditFiles { game: GameId, add: Vec<ParsedLink>, remove: Vec<FileId>, left_out: Vec<ParsedLink>, reply }` returning `Result<EditedFiles { added: Vec<FileId>, removed: usize }, EditFilesError>`.

Checks, in order, before anything changes:
1. Game exists and is not marked for removal, else `GameNotFound`.
2. Not a local game, else `LocalGame`.
3. Not moving, else `Moving`.
4. Every `remove` id is a file of this game, else `FileNotFound`.
5. At least one file remains (`files − remove + add ≥ 1`), else `NoFilesLeft`. Removing the whole game stays the job of **REMOVE**.
6. `add` links: same rules as `add_links` (`DuplicateLink` against other games and within the batch, `DuplicateFilename` within the game after the removals, links already held are skipped).

Then: removed files go through the existing removal path with `delete_files: true` (a running file is stopped first, its `.part` and finished file deleted); added files are appended `Paused`; `left_out` is replaced; extraction is reset as `add_links`/`remove_files` already do; one `GameChanged`; saved once. An empty `add`, `remove` and an unchanged `left_out` is a no-op `Ok`.

The Tauri command `edit_files(game, add, remove, left_out)` parses links like `add_links`, then starts the added files the same way `add_links_and_start` does (scheduled games wait for the window). Error kinds reuse the existing ones where they exist (`game_not_found`, `local_game`, `game_moving`, duplicates) plus `file_not_found` and `no_files_left`.

### 4.4 The checklist on a game
- **Where:** **CHOOSE FILES** in the game panel's everyday zone after **ADD LINKS** (FR-64), **Choose files…** in the game's right-click menu, **Choose files of X** in the palette. Hidden for local games. Disabled, with the reason as a tooltip, while the game moves.
- **Rows:** the game's files (ticked) plus `left_out` (unticked), grouped by real file as B3/B12 does (`repack.rs` grouping, `· N parts`, `optional` word).
- **Page re-read (G4):** if the game's origin is a page, opening runs the same parse the add dialog runs on that URL (`parse_links` with the origin URL, FR-58 cache). Any file it lists that the game neither holds nor has in `left_out` is added as an unticked row. While it runs, the list shows the known rows and a muted `Reading the post…` line. A failure keeps the known rows and shows a muted `Could not read the post; showing the files this game knows.` Pasted / text-file games with an empty `left_out` show a muted `Files left out before this version were not recorded.`
- **Footer:** `Back` and the primary `Apply`, disabled when nothing changed or when no file would remain (with `At least one file must stay. To remove the game, use Remove.`). The label states the change: `Add 2 files`, `Remove 3 files`, `Add 2 · Remove 3 files`.
- **Confirmation (owner, 2026-12-04):** when the change removes held files, Apply opens a confirm dialog: title `Remove 3 files?`, body `They will be deleted from disk permanently.`, then the file names (real-file rows, max 8, then `and N more`) and, when known, `1.2 GB already downloaded`. Buttons `Cancel` (focused) and `Delete files` (danger style). Cancel returns to the checklist unchanged. Only-add changes need no confirmation.
- On success the checklist closes; on refusal the message shows in the checklist, which stays open.

### 4.5 Palette and direction
Reuses `ChooseFiles.svelte` and `Modal.svelte` as they are. The confirm dialog follows the existing remove dialog. No new colours; danger only on `Delete files`. Run `impeccable` on the change.

## 5. Edge cases
- A file running when Apply runs: stopped, then deleted (existing `StopIntent::Remove`).
- Extraction running or done: reset as removal already does; unpacked output stays.
- The user unticks every held file and ticks nothing: Apply disabled (check 5 also refuses it in Rust).
- The re-read lists a link that belongs to another game: shown unticked; ticking it is refused with the duplicate message. **(builder deviation, kept: the page parse already rejects such a link as a duplicate, so it never becomes a row and is not shown at all.)**
- The post changed and no longer lists a held file: the held file still shows, ticked.
- Two windows of state cannot race: the queue manager applies commands one at a time.

## 6. Testing
- Rust `state_file`: old file without `left_out` loads empty; empty list not written; round trip keeps order; bad link dropped and logged.
- Rust queue manager: every refusal in §4.3 changes nothing on disk or in memory; add + remove + left_out applied together with one save; running file stopped and deleted; extraction reset; `add_links` trims `left_out`; `add_game` stores it; a left-out link is not a duplicate for another game.
- Tauri `commands.rs`/`error.rs`: new error kinds; added files start, scheduled ones wait.
- Vitest: diff from checklist state to `{add, remove, left_out}`; Apply label; confirmation text and the `and N more` cap; page re-read merge (new rows unticked, held stay ticked, known left-out not doubled).
- By hand (owner, isolated data dir, tiny files, ≤100 MB, no real downloads without permission): open the checklist on a page game, tick one, untick one, confirm, see the file gone from disk.

## 6a. Settled after the builder check (my calls unless marked)
- **Atomicity boundary.** "All or nothing" covers the queue state: every check runs before anything changes. Disk deletes then follow the existing removal path (`remove_idle` / `StopIntent::Remove`): the file leaves the game at once, deletion runs in the background, best effort, a failure is logged. No new error variant. Cost if wrong: a locked `.part` can stay on disk, exactly as with today's **Remove**.
- **Game state after an edit.** No new rules: the removal part behaves as `remove_files`, the add part as `add_links` (new files `Paused`, extraction reset). The Tauri command starts the added files as `add_links_and_start` does, for any game, scheduled games waiting for the window. Auto-extract then follows its normal FR-26 rule on the resulting file set.
- **Matching links.** Re-read rows, held files and `left_out` entries are matched by `ParsedLink::file_id()`, the key `add_links` already uses for duplicates; never by filename.
- **Which origins re-read.** Only `Origin::Page { url }`, which covers both post URLs and paste URLs (the add dialog stores either as the page origin). `Pasted`, `TextFile` and `None` show the "not recorded" note when `left_out` is empty and make no request.
- **Re-read-only findings.** Rows found only by the re-read do not enable Apply. When the user applies any real change, the full unticked set (re-read rows included) is sent as `left_out` and saved. Otherwise they are re-read on the next open (cheap: FR-58 cache).
- **Overlaps in one request.** Rust normalises silently: `left_out` drops any link that is in `add`, held by this game after the edit, or listed twice. No new error.
- **Multi-part files.** A real file toggles as a whole (`toggleFile` in `choose.ts` already does). A mixed state shows the existing half-tick; Apply sends the exact per-link state.

## 7. Left to the builder
Exact CSS within the tokens, the order of helper arguments, the file split of the new frontend helpers, and the icon for **CHOOSE FILES** (from the existing set).
