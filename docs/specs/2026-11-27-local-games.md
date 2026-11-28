# Existing games and folder scan (B15)

Date: 2026-11-27 · Branch: `feature/local-games` (from `develop`, after `feature/palette-and-repack-files` merges) · Owner decisions: 2026-11-27 (chat form).

## 1. Intent

The owner wants My games to hold games that FitGal-DL never downloaded: a game already installed on disk is added by pointing at its `.exe`, and plays later like any installed game (runner, play time, cover). Pointing at a folder finds the games in it and their likely executables. A lookup against Steam's app data can confirm the exact executable when the owner asks for it.

Owner decisions:
- Build now: add by `.exe`; scan a folder with offline rules (one candidate game per sub-folder, best `.exe` pre-picked and editable, tick which to add); a "Look up" button that asks Steam for the launch executable.
- Network: `store.steampowered.com` and `api.steamcmd.net` join the trusted hosts, used **only** on an explicit Look up click (FR-2a extension).
- Entry points: a My games toolbar button, a `Ctrl+K` action, and dropping an `.exe` or a folder on the window.
- Later (not now): Windows Start-menu `.lnk` discovery.

## 2. Goals, non-goals, anti-goals

Goals
- Add one existing game from its `.exe` in two clicks (pick file, confirm name).
- Scan a folder: list candidate games with their best `.exe`, let the user fix name/exe and choose which to add.
- Look up a candidate on Steam and, when Steam's launch executable exists inside the folder, select it.
- Local games show everywhere games show (sidebar, My games, focus panel, palette) and Play, Change executable, Change folder, Cover, Launch settings and play time work as for installed downloads.

Non-goals
- Start-menu shortcut discovery; Steam/Epic/GOG library import; reading registry uninstall keys.
- Downloading anything for a local game; checking it with MD5 lists; running a setup.
- Automatic background scans or watching folders.

Anti-goals
- Ever deleting or moving anything inside a local game's folder. Remove forgets the game; the folder is never touched, whatever the dialog's switches say.
- A network request that the user did not trigger with Look up.
- A second game list in the UI: local games are queue games (design A below), so every existing list keeps one source.

## 3. Facts (from the code)

- A queue `Game` with zero files already loads, saves and renders ("This game has no files." branch in `FocusPanel`); `game_status` and `gameStatus` give `Done` for zero files. `add_game` refuses zero links (`AddError::NoLinks`).
- Library entries are keyed by the queue `GameId`; `set_install_folder` sets `Installed` and ranks executables with `library::exe::rank_executables(folder, name)` (breadth-first, depth 4, 5000 entries, 8 results; skips unins/setup/redist/crash/launcher helpers; sort: name match, size, depth).
- Play needs `Installed` + an executable; it does not need queue files.
- Removing a game deletes only `<folder>/<OUTPUT_DIR>` when "delete files" is on; the bridge then calls `library.forget`.
- `libraryLine` (sidebar) and `installActions` (InstallPanel) assume `extraction.state === "done"`.
- No drag-and-drop handling exists; Tauri's webview drag-drop is enabled by default.
- Steam: `https://store.steampowered.com/api/storesearch/?term=<name>&l=english&cc=US` returns `items[{id, name}]`; `https://api.steamcmd.net/v1/info/<appid>` returns `data.<appid>.config.launch.{n}.{executable, type, config.oslist}` (Cyberpunk 2077, app 1091500 → `bin\x64\Cyberpunk2077.exe`, oslist windows).

## 4. Design

### 4.1 Model (design A: a queue game with no files)

- `Origin::Local` (serde `kind: "local"`); `StoredOrigin` gains it. An older build loads it as `None` (existing lenient rule).
- `Manager::add_local_game(name, folder) -> Result<GameId, AddError>`: no links, `Extraction::NotStarted`, same `FolderInUse` and name rules as `add_game`. The folder is the install folder the user chose (a local game's `folder` *is* its install folder).
- Removal of a `Local` game never runs the output-delete step, whatever `delete_files` says (guarded on origin in the queue, and the switch is hidden in the dialog).
- Library: one atomic command `adopt_local(game, name, folder, exe)` sets `install_folder`, `install = Installed`, `executable = exe`, `executable_chosen = true` and refreshes candidates. The `.exe` must exist inside `folder` (canonical path check); `folder` must be a directory.
- Tauri command `add_local_games(games: Vec<LocalGameInput { name, folder, exe }>) -> Vec<AddLocalResult>` (one call for one or many), each result `{ name, game_id | error }`. Registered in `main.rs`, `build.rs` `COMMANDS`, capabilities.

### 4.2 Finding games in a folder (offline)

- `library::discover::scan_folder(root: &Path) -> Vec<Candidate { name, folder, exes: Vec<PathBuf> }>`:
  - If `root` itself has a ranked `.exe` within depth 2, it is one candidate (the user pointed at a game folder).
  - Otherwise each direct sub-folder (not hidden, not symlinked) with at least one ranked `.exe` is a candidate; at most 200 sub-folders read.
  - `name` = folder name cleaned (`_`/`.` → space, trailing ` [FitGirl Repack]`-style bracket tags and version suffixes like ` v1.2.3` dropped, trimmed).
  - `exes` = `rank_executables(folder, name)` (existing rules; best first).
  - Folders already in My games (same canonical folder as a game) are marked `known: true` and start unticked.
- Tauri command `scan_folder(path) -> ScanResult { candidates }` runs on `spawn_blocking`.
- Adding from a single `.exe`: `name` from the exe's parent folder (cleaned), `folder` = the exe's parent; if that parent is a bin-like folder (`bin`, `binaries`, `win64`, `x64`, `x86`, `win32`, `game`), walk up to the first non-bin-like ancestor (max 3 levels).

### 4.3 Steam lookup (online, on click only)

- `trust.rs` gains `STEAM_HOSTS = ["store.steampowered.com", "api.steamcmd.net"]` with a `check_steam_trusted` (https, exact host); not part of link/page/image hosts.
- `steam::lookup(name) -> Result<Option<SteamMatch { app_id, title, launch: Vec<String> }>, SteamError>`: store search → first item whose normalised name equals the normalised query, else the first item; then app info → Windows (or no oslist) `launch` executables, `\` → `/`. Bodies capped at 2 MiB; 10 s timeout; one request at a time.
- `resolve_launch(folder, launch) -> Option<PathBuf>`: the first launch path that exists inside `folder` (case-insensitive per segment, canonical check stays inside `folder`).
- UI: each scan row and the single-exe confirm have **Look up**. On success with a found path the row's exe switches to it and shows "Steam: <title>"; a Steam title that differs is offered as the name (one click "Use name"). No match / not found / offline: a muted line, the existing pick stays.

### 4.4 UI

- **Add existing game** opens one dialog (`AddLocalDialog`, on `Modal.svelte`):
  - Start: two buttons, "Choose .exe…" and "Scan a folder…" (native pickers).
  - From an `.exe`: one row (below).
  - From a folder: one row per candidate, ticked unless `known`.
  - A row: checkbox, editable name, folder (muted, truncated with title), executable `<select>` of the ranked exes plus "Other…" (file picker inside the folder), Look up button and its result line.
  - Footer: "Add N games" (disabled at 0), Cancel. Errors per row after adding (e.g. folder already in My games).
- Entry points: My games toolbar button `ADD EXISTING` (also in the empty state next to Browse/Paste); palette action `Add existing game…` (B13 `ACTIONS` grows by one); dropping on the window: a `.exe` opens the dialog with that row, a folder opens it with the scan of that folder; other drops are ignored. While a drag is over the window, a quiet full-window outline shows "Drop a game's .exe or folder".
- Local games in lists: sidebar and card status line from the library (`libraryLine` and `installActions` treat `origin.kind === "local"` like `extractionDone`). The focus panel for a local game shows the hero and the InstallPanel (no download stats, no file list); its origin line reads "Added from disk".
- Remove for a local game: the dialog says "Removes <name> from My games. Its folder and files stay on disk." and has no delete switch.

## 5. Tests

- Rust queue: `add_local_game` creates a zero-file `Local` game; duplicate folder refused; it round-trips through `state.json`; removing it with `delete_files: true` deletes nothing on disk.
- Rust library: `adopt_local` sets installed, folder, chosen exe; an exe outside the folder is refused; Play on an adopted game spawns the runner with that exe (fake runner).
- Rust discover: root-is-a-game; sub-folder candidates; hidden/symlinked skipped; names cleaned (`Elden_Ring_v1.02 [FitGirl Repack]` → `Elden Ring`); known folders marked; bin-like parent walk-up for a single exe.
- Rust steam (wiremock): exact-name pick over first item; Windows launch filter; `\` → `/`; body cap; untrusted redirect refused; `resolve_launch` case-insensitive match, `..` refused.
- Vitest: dialog row model (tick defaults, known rows unticked, add count, exe choice), palette action present, drop classification (`.exe` / folder / other), `libraryLine`/`installActions` for local games.

## 6. By hand (owner)

- Add a game from its `.exe` and play it; restart the app, it is still there with play time.
- Scan a folder of several games; fix one exe; add two.
- Look up a Steam game: exe switches to Steam's launch path.
- Drop an `.exe` and a folder on the window.
- Remove a local game: its folder is untouched.
