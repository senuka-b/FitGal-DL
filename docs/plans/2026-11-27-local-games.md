# Existing games and folder scan Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add already-installed games to My games from an `.exe`, from a folder scan, or by drag-and-drop, optionally confirming the executable via Steam app data, and play them like installed downloads.

**Architecture:** A local game is a queue `Game` with no files and `Origin::Local` (its `folder` is its install folder); one library command adopts it as installed with a chosen executable. Folder scan reuses `library::exe::rank_executables`. A new `steam` module asks two newly trusted Steam hosts, only on click. The UI adds one dialog and three entry points and teaches the library helpers about local games.

**Tech Stack:** Rust (fitgal-core: queue, library, trust; reqwest + wiremock tests), Tauri 2 commands, Svelte 5 + TypeScript, vitest.

**Spec:** `docs/specs/2026-11-27-local-games.md`

## Global Constraints

- A local game's folder is never deleted or written: removal forgets it, regardless of `delete_files`.
- Network: only `https://store.steampowered.com` and `https://api.steamcmd.net`, exact hosts, only from an explicit Look up; bodies ≤ 2 MiB; 10 s timeout; redirects only to the same trusted hosts.
- `Origin::Local` serialises as `{"kind":"local"}`.
- Scan limits: root depth 2 for "root is a game", ≤ 200 sub-folders, `rank_executables` limits unchanged; no symlinked or hidden folders.
- Bin-like folder names (case-insensitive): `bin`, `binaries`, `win64`, `x64`, `x86`, `win32`, `game`; walk-up max 3 levels.
- Rust: no `unwrap`/`expect` outside tests, `thiserror`, `tracing`, `//!`/`///` docs, fmt + clippy `-D warnings`. TS strict, `pnpm check`. Plain CSS tokens; no eyebrow labels/emoji/glass.
- Never edit `guide.html`; never name the private reference.

## Review Focus

1. Remove on a local game with "delete files" forced true by an old client or a bulk remove: nothing on disk changes — Task 1 test `removing_a_local_game_never_touches_its_folder` (bulk path too).
2. An `.exe` path that escapes the folder via `..` or a symlink: `adopt_local` refuses — Task 2.
3. Steam search returning several titles (sequels, DLC): exact normalised name wins over the first hit — Task 3.
4. Steam launch path in Windows form with different case on Linux (`Bin\X64\Game.exe`): matched case-insensitively per segment, never outside the folder — Task 3.
5. Dropping several items, or a file that is not `.exe`: first `.exe`/folder wins, others ignored, nothing else happens — Task 6 (`dropTarget` tests).

---

### Task 1: Local games in the queue

**Review:** per-task — destructive operation (removal must never delete a user's install)

**Files:** Modify `crates/fitgal-core/src/queue/mod.rs` (`Origin::Local`), `queue/manager.rs` (`add_local_game`, removal guard), `queue/manager/extraction.rs` (guard in `extraction_before_game_removal` if that is where the delete runs), `queue/api.rs` (handle method + command), `crates/fitgal-core/src/store/state_file.rs` (`StoredOrigin::Local`). Tests next to the existing manager/state tests.

**Interfaces:** Produces `QueueHandle::add_local_game(name: String, folder: PathBuf) -> Result<GameId, AddError>`; `Origin::Local`.

- [ ] **Step 1: Failing tests:** `add_local_game_creates_a_game_without_files` (status `Done`, origin `Local`, `extraction` not started); `a_local_game_folder_cannot_be_added_twice` (`FolderInUse`, also against a download game's folder); `local_origin_round_trips_in_state_file`; `removing_a_local_game_never_touches_its_folder` (temp folder with a sub-folder named like the output dir and a file; `remove_games` with `delete_files: true` → all still there; same via bulk `Selection::Games`).
- [ ] **Step 2:** `cargo test -p fitgal-core queue::` and `store::` → FAIL.
- [ ] **Step 3:** Implement; reuse `add_game`'s name/folder validation helper instead of copying it.
- [ ] **Step 4:** Same → PASS; fmt; clippy.
- [ ] **Step 5:** Commit `feat(queue): local games without files`.

### Task 2: Adopting and discovering local games in the library

**Files:** Create `crates/fitgal-core/src/library/discover.rs`; modify `library/mod.rs` (`pub mod discover;`), `library/manager.rs` (`AdoptLocal` command + `LibraryHandle::adopt_local`), `library/manager_tests.rs`.

**Interfaces:**
- Produces `LibraryHandle::adopt_local(game: GameId, name: String, folder: PathBuf, exe: PathBuf) -> Result<(), LibraryError>`.
- Produces `discover::Candidate { name: String, folder: PathBuf, exes: Vec<PathBuf> }`, `discover::scan_folder(root: &Path) -> Vec<Candidate>`, `discover::clean_name(folder_name: &str) -> String`, `discover::game_folder_for_exe(exe: &Path) -> PathBuf`.

- [ ] **Step 1: Failing tests:** manager: `adopt_local_makes_a_playable_entry` (Installed, folder, exe chosen; Play spawns the fake runner with that exe); `adopt_local_refuses_an_exe_outside_the_folder` (`..` path and a symlink to outside); discover: `a_folder_with_an_exe_is_one_game`; `sub_folders_become_candidates_in_name_order`; `hidden_and_symlinked_folders_are_skipped`; `folders_without_executables_are_skipped`; `clean_name` table: `Elden_Ring_v1.02 [FitGirl Repack]` → `Elden Ring`, `The.Witcher.3` → `The Witcher 3`, `Hades II (2025)` → `Hades II (2025)`, `  x  ` → `x`; `game_folder_for_exe`: `/g/Cyberpunk 2077/bin/x64/Cyberpunk2077.exe` → `/g/Cyberpunk 2077`, `/g/Hades/Hades.exe` → `/g/Hades`.
- [ ] **Step 2:** `cargo test -p fitgal-core library::` → FAIL.
- [ ] **Step 3:** Implement. `scan_folder` returns candidates sorted by name (case-insensitive). `known` marking is done in the command (Task 4), not here.
- [ ] **Step 4:** PASS; fmt; clippy.
- [ ] **Step 5:** Commit `feat(library): adopt and discover installed games`.

### Task 3: Steam lookup

**Review:** per-task — security (new network hosts and request path)

**Files:** Create `crates/fitgal-core/src/steam.rs`; modify `crates/fitgal-core/src/lib.rs` (`pub mod steam;`), `crates/fitgal-core/src/trust.rs` (`STEAM_HOSTS`, `check_steam_trusted`, subset/overlap tests). Tests: `crates/fitgal-core/tests/` with wiremock, following the existing fetcher test setup (base URL injection for tests).

**Interfaces:** Produces `steam::SteamMatch { app_id: u32, title: String, launch: Vec<String> }`, `steam::SteamClient::new(...)` (same construction pattern as the existing page fetcher, base URLs injectable for tests), `SteamClient::lookup(&self, name: &str) -> Result<Option<SteamMatch>, SteamError>`, `steam::resolve_launch(folder: &Path, launch: &[String]) -> Option<PathBuf>`.

- [ ] **Step 1: Failing tests:** `exact_name_wins_over_first_hit` (search items `Hades II`, `Hades` for query `hades` → app of `Hades`); `first_hit_when_no_exact_name`; `only_windows_launch_entries_are_kept` (oslist `linux` dropped, missing oslist kept); `backslashes_become_slashes`; `no_items_is_none`; `oversized_body_is_an_error`; `redirect_to_an_untrusted_host_is_refused`; `resolve_launch_matches_case_insensitively` (`Bin\\X64\\Game.exe` vs `bin/x64/game.exe` on disk); `resolve_launch_refuses_parent_dirs` (`../x.exe`); trust: Steam hosts not in link/page hosts and vice versa.
- [ ] **Step 2:** `cargo test -p fitgal-core --test <steam test file>` and `--lib trust` → FAIL.
- [ ] **Step 3:** Implement. Normalise names: lower-case, keep letters/digits, collapse spaces. Search URL `https://store.steampowered.com/api/storesearch/?term=<urlencoded>&l=english&cc=US`; info URL `https://api.steamcmd.net/v1/info/<appid>`; read `data.<appid>.config.launch.*.executable` (+ `config.oslist`). One request at a time (a `Semaphore(1)` like the browse fetcher).
- [ ] **Step 4:** PASS; fmt; clippy.
- [ ] **Step 5:** Commit `feat(steam): look up a game's launch executable`.

### Task 4: Commands

**Files:** Modify `src-tauri/src/commands.rs` (`add_local_games`, `scan_folder`, `steam_lookup`), `src-tauri/src/main.rs` (handlers, `SteamClient` in state), `src-tauri/build.rs` (`COMMANDS`), `src-tauri/capabilities/default.json`, `src/lib/api.ts` (types + wrappers).

**Interfaces:**
- Consumes Tasks 1–3.
- Produces commands and TS: `addLocalGames(games: LocalGameInput[]): Promise<AddLocalResult[]>` with `LocalGameInput { name: string; folder: string; exe: string }`, `AddLocalResult { name: string; game_id: string | null; error: string | null }`; `scanFolder(path: string): Promise<ScanCandidate[]>` with `ScanCandidate { name: string; folder: string; exes: string[]; known: boolean }`; `steamLookup(name: string, folder: string): Promise<SteamResult | null>` with `SteamResult { app_id: number; title: string; exe: string | null }` (`exe` = `resolve_launch` result inside `folder`); `gameFolderForExe(exe: string): Promise<{ name: string; folder: string; exes: string[] }>` for the single-exe path (ranked exes of that folder with the picked exe first).
- `add_local_games`: per item, `add_local_game` then `adopt_local`; if adopt fails, remove the just-added queue game (forget-only) and report the error.

- [ ] **Step 1: Failing tests** in `commands.rs` tests (existing pattern): `adding_a_local_game_adopts_it`, `a_failed_adopt_leaves_no_game`, `scan_marks_known_folders` (a folder already used by a game → `known: true`).
- [ ] **Step 2:** `cargo test -p fitgal-dl` → FAIL.
- [ ] **Step 3:** Implement; `scan_folder` and `gameFolderForExe` on `spawn_blocking`.
- [ ] **Step 4:** `cargo test -p fitgal-dl`, fmt, clippy, `pnpm check` → PASS.
- [ ] **Step 5:** Commit `feat(app): commands for local games and Steam lookup`.

### Task 5: Local games on screen

**Files:** Modify `src/lib/library.ts` (+ test), `src/lib/origin.ts` (+ test), `src/lib/ui.ts` (+ test), `src/lib/components/FocusPanel.svelte`, `src/lib/components/RemoveDialog.svelte`, `src/lib/components/Sidebar.svelte` / `DashboardCard.svelte` only where they pass `extractionDone`.

**Interfaces:** Consumes `Origin` `{ kind: "local" }` (add to `api.ts` `Origin` here if Task 4 did not). Produces `isLocal(game: GameView): boolean` in `library.ts`.

- [ ] **Step 1: Failing tests:** `libraryLine`/`installActions` for a local installed game behave as for an extracted one (PLAY primary); `originLine({kind:"local"})` → `Added from disk`; `removeText` for a local game → title `Remove <name> from My games?`, note `Its folder and files stay on disk.`, no delete switch flag.
- [ ] **Step 2:** `pnpm vitest run src/lib/library.test.ts src/lib/origin.test.ts src/lib/ui.test.ts` → FAIL.
- [ ] **Step 3:** Implement. FocusPanel: for a local game show the hero and `InstallPanel`, no download stats/buttons/file list. RemoveDialog hides the delete switch for local games (and for a bulk set, the switch only affects non-local games; its label says so when the set mixes both).
- [ ] **Step 4:** `pnpm check && pnpm test` → PASS; impeccable critique on FocusPanel local branch.
- [ ] **Step 5:** Commit `feat(ui): local games in the library views`.

### Task 6: Add existing game dialog and entry points

**Files:** Create `src/lib/localAdd.ts` (+ `localAdd.test.ts`), `src/lib/components/AddLocalDialog.svelte`; modify `src/lib/components/Dashboard.svelte` (toolbar `ADD EXISTING`, empty state), `src/App.svelte` (dialog state, palette action, drag-drop via `getCurrentWebview().onDragDropEvent`), `src/lib/palette.ts` (+ test: `ACTIONS` gains `{ action: "add-local", label: "Add existing game…" }`), `docs/requirements/2026-11-21-fitgal-dl-requirements.md` (B15 entry; FR-2a Steam hosts; new FRs for local games).

**Interfaces:** Consumes Task 4's TS API. Produces `localAdd.ts`: `type Row = { key: string; name: string; folder: string; exes: string[]; exe: string; ticked: boolean; known: boolean; steam: SteamState }`, `rowsFromScan(c: ScanCandidate[]): Row[]`, `rowFromExe(r): Row`, `addable(rows: Row[]): LocalGameInput[]`, `dropTarget(paths: string[]): { kind: "exe" | "folder"; path: string } | null` (folder decided by the caller's stat via an injected `isDir` or by "no extension"; pick the first `.exe` or folder).

- [ ] **Step 1: Failing tests** (`localAdd.test.ts`): known rows start unticked; `addable` skips unticked and empty names, trims names; changing `exe` keeps the row ticked; `dropTarget` picks the first `.exe` or folder, ignores `.txt`, returns null for none; palette `ACTIONS` includes `add-local`.
- [ ] **Step 2:** `pnpm vitest run src/lib/localAdd.test.ts src/lib/palette.test.ts` → FAIL.
- [ ] **Step 3:** Implement the dialog per spec §4.4 (start buttons, rows, Look up with its result line and "Use name", footer count, per-row errors). Drop overlay: full-window 2px dashed outline in `--rule-strong` with one centred line; reduced motion: no fade.
- [ ] **Step 4:** `pnpm check && pnpm test` → PASS; impeccable critique on the dialog, toolbar and overlay.
- [ ] **Step 5:** Requirements: B15 under §11.1 ("Specified and built", spec path), FR-2a lists the Steam hosts and the click-only rule, FRs for add/scan/lookup/drop/remove-forget.
- [ ] **Step 6:** Commit `feat(ui): add existing games by exe, scan or drop`.

## Waves

- Wave 1: Tasks 1, 2, 3 (queue / library / steam+trust; no shared file).
- Wave 2: Task 4.
- Wave 3: Tasks 5, 6 (disjoint files; both read `api.ts`, neither edits it unless Task 4 missed `Origin` — Task 5 owns `api.ts` then).
