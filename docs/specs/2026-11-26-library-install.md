# Library and install (Phase 3, with backlog B6 and B7)

Status: approved (overnight run, decisions recorded in the overnight decisions file) · Date: 2026-11-26 · Requirements: §11 Phase 3, B6, B7

## 1. Goal

A finished, extracted game becomes a library entry that can be installed and played:

1. The repack's own MD5 list is checked (B6).
2. When it passes, the game shows **Ready to install** and a button runs `setup.exe` (through Wine or Proton on Linux). The user finishes the installer.
3. The app finds, or is told, the install folder and the executable to start (B7).
4. A **Play** button starts the executable and the app counts play time.
5. A game can have a cover image.

Out of scope (Phase 4 and later): per-game Wine prefixes, Proton version management, DXVK or redistributable setup, killing a running game, the Dashboard grid (B5), colours taken from the cover, fetching covers from the web (FR-2a: no host outside the allowlists).

## 2. Decisions

| # | Decision | Why / alternatives |
|---|---|---|
| D1 | **B7: the executable is a per-game stored choice, pre-filled by scanning the install folder.** Start-menu shortcut detection is not built. | A shortcut is a binary `.lnk` file in a Windows folder that on Linux sits inside a Wine prefix whose place depends on the runner; it needs a parser, installers may skip it, and it only names the target the installer chose. A folder scan works the same on both platforms and the user can always overrule it. Rejected: shortcut-first (platform-specific, fragile); user-picks-only (every game needs a manual step). |
| D2 | **Library data lives in its own file `library.json` and its own actor** (`fitgal-core::library`), not in `state.json` and not inside the queue manager. | The queue manager is already large and another branch edits its commands. The library needs only a game's id and folder. Rejected: new fields on `Game` (touches every `Game` literal and the queue tests); a shared mutex (AGENTS.md forbids it). |
| D3 | **The app shell resolves the game's folder from the queue** and passes it to the library; the library never calls the queue. | Keeps the dependency one-way. |
| D4 | **Checksums are verified by the app** (a new `md-5` crate), by reading the lists in the repack's `MD5` folder. The repack's own `.bat` or `.exe` checkers are never run. | A cross-platform, cancellable check with a progress bar; running unknown helper programs is avoided. Rejected: run `QUICK-CHECK.bat` (Windows only, no progress, executes repack code). |
| D5 | **Verification runs by itself after an extraction finishes** (setting `verify_after_extract`, default on) and never at app start. Manual **Check files** is available until the game is installed. | B6 says the check follows extraction. FR-23: nothing heavy starts at app start. |
| D6 | **A missing `fg-optional-*` file is skipped**, any other missing or differing file fails. A failed check still offers **Install anyway**. | The user may have left optional files out (B3); a false failure must not be a dead end. |
| D7 | **No checksum list = `Ready` with `checked: false`** and a plain note. | Not every download is a repack with an `MD5` folder; blocking install would be wrong. |
| D8 | **Linux runner:** a Proton folder from Settings if set (`<folder>/proton run`), else `wine64` or `wine` on `PATH`, else the failure "no Wine". Windows: the program runs directly. The prefix is `wine_prefix` from Settings, default `<app data>/wine-prefix` (never `~/.wine`). | One shared app-owned prefix is enough for Phase 3; per-game prefixes are Phase 4. Rejected: use `$WINEPREFIX`/`~/.wine` (pollutes the user's own prefix). |
| D9 | **Setup exit code 0 = installed; any other = `SetupFailed`.** On success the app looks for the new install folder (4.4) and picks an executable (4.5). If nothing is found the game is `Installed` with no folder and asks the user. The user can also say "installed" and pick the folder by hand at any time. | Installers vary; the manual path is the safety net. |
| D10 | **Play is a minimal start-and-time**: spawn the program (same runner rules), measure wall-clock until it exits, add it to `play_seconds`. No stop button. | Phase 3 asks for play time; richer launching is Phase 4. |
| D11 | **Cover: a user-picked image copied into `<app data>/covers/`**, or an image named `cover`, `folder`, `poster` or `boxart` found in the install folder, repack folder or game folder. Served to the webview as a data URL (size limit 8 MiB). | No network, no extra Tauri protocol config. |
| D12 | **Installed games are never deleted by the app.** Removing a game from the queue forgets its library entry (and cancels a running check) but touches no install folder. | A destructive action nobody asked for. |

## 3. Model (`crates/fitgal-core/src/library/`)

```rust
pub struct LibraryEntry {          // stored per game in library.json
    pub install: Install,
    pub install_folder: Option<PathBuf>,
    pub executable: Option<PathBuf>,
    pub executable_chosen: bool,   // false: detected, true: picked by the user
    pub cover: Option<String>,     // file name inside <data>/covers/
    pub play_seconds: u64,
    pub last_played: Option<u64>,  // Unix seconds
}

#[serde(tag = "state", rename_all = "snake_case")]
pub enum Install {
    NotChecked,
    Verifying { percent: u8 },                       // never saved; saved as NotChecked
    VerifyFailed { bad: u32, message: String },
    Ready { checked: bool },
    SettingUp { checked: bool },                     // never saved; saved as Ready { checked }
    SetupFailed { message: String },
    Installed,
}
```

`LibraryView` (sent to the UI, one per game that has an entry or a repack layout):
`{ game: GameId, install: Install, install_folder, executable, executable_chosen, has_cover: bool, play_seconds, last_played, playing: bool, repack: Option<RepackView { setup_name, checksum_files: u32 }> , candidates: Vec<PathBuf> }`. `candidates` is the ranked executable list (empty until an install folder is known), recomputed when the folder changes or on `Probe`.

`LibraryEvent`: `Changed(LibraryView)`, `Removed(GameId)`, `VerifyProgress { game, percent }` (coalesced to 4 per second, only when the percent changed).

`library.json`: `{ "schema_version": 1, "games": { "<game id>": LibraryEntry } }`, written atomically with the existing store helper. A missing file is empty; an unreadable one is set aside as `library.json.bad` and logged (the state-file behaviour). Unknown install states load as `NotChecked`.

## 4. Modules

| File | Contents | Pure? |
|---|---|---|
| `mod.rs` | types of section 3, `LibraryError` | yes |
| `layout.rs` | `find_repack(root_dirs) -> Option<Repack { root, setup, md5_dir }>`: case-insensitive `setup.exe` in a root dir or one level below, and an `MD5` folder next to it | reads dirs |
| `md5.rs` | `parse_md5_list(text)`, `plan_checks(repack) -> Result<Vec<Check>>`, `verify(checks, progress, cancel) -> VerifyOutcome` (streaming, 1 MiB reads) | `parse_*` pure |
| `exe.rs` | `rank_executables(install_folder, game_name) -> Vec<PathBuf>` | reads dirs |
| `installdirs.rs` | `new_install_dirs(roots, since)` and `pick_install_folder(candidates, game_name)` | reads dirs |
| `runner.rs` | `Runner` (Direct, Wine, Proton), `choose_runner(options, lookup)`, `RunSpec` (program, args, env, cwd, built purely), `ProcessRunner` trait and `TokioRunner`; `prefix_drive_c(...)` | spec building is pure |
| `cover.rs` | `find_cover(dirs)`, `import_cover(src, covers_dir, game)`, `cover_data_url(path)` | reads files |
| `store.rs` | load/save `library.json` | no |
| `manager.rs` | the actor: `spawn_library(LibraryConfig) -> LibraryHandle`, commands and events | no |

### 4.1 Finding the repack (`layout.rs`)

Input: the folders to look in, in order: `<game>/extracted`, then the game folder (so both extract targets work). A candidate directory is the folder itself or any direct sub-folder. It is the repack root when it holds a file named `setup.exe` (any case). Its `MD5` folder is a directory named `md5` (any case) directly inside the root. First match wins. A game with no `setup.exe` has no repack (the UI then offers only "I installed it myself").

### 4.2 Checksums (`md5.rs`, B6)

Lists: every file ending `.md5` (any case) in the `MD5` folder, read in name order. Line format (the `md5sum` text format): `<32 hex digits><space><space or *><path>`. Blank lines and lines starting with `;` or `#` are skipped; a line that does not match is skipped and counted as `unreadable lines` in the log only. Paths use `\` or `/`; they are tried relative to the repack root first, then relative to the `MD5` folder. A path is only ever read when, after removing `.` and `..` components lexically, it stays inside the repack root; an absolute path is never read and counts as a failed line.

Each entry becomes a `Check { path, expected }`. Outcome per check: `Ok`, `Mismatch`, `Missing` (an `fg-optional-*` file name that is missing is `SkippedOptional` and not a failure), `Unreadable`. `verify` streams each file in 1 MiB reads, reports bytes hashed against the total bytes of the files that exist, polls the cancel flag between reads, and returns `VerifyOutcome { checked, bad: Vec<(PathBuf, Reason)>, cancelled }`. It runs in `spawn_blocking`. No list or no entries → `Ready { checked: false }`.

On a failed check the state is `VerifyFailed { bad, message }` where the message names the first three bad file names ("fg-02.bin differs; fg-05.bin is missing; and 4 more"). Hash comparison ignores case.

### 4.3 Runner (`runner.rs`, B6 and D10)

`choose_runner(RunnerOptions { wine_prefix, proton_path }, lookup: fn(&str) -> Option<PathBuf>, default_prefix: &Path)`:

- Windows (`cfg!(windows)`): `Direct`.
- else `proton_path` set: `Proton { proton: <folder>/proton, compat: <prefix> }`; the folder must contain a file named `proton`, else the error `ProtonMissing`.
- else `wine64` then `wine` found by `lookup`: `Wine { wine, prefix }`.
- else the error `NoRunner`, message: "To run Windows programs on Linux, install Wine, or set a Proton folder in Settings."

`RunSpec::for_program(runner, exe) -> { program, args, env, cwd }` (pure, unit-tested for all three runners):

- Direct: `exe`, no args.
- Wine: program `wine`, args `[exe]`, env `WINEPREFIX=<prefix>`, `WINEDEBUG=-all`.
- Proton: program `<proton>`, args `["run", exe]`, env `STEAM_COMPAT_DATA_PATH=<prefix>`, `STEAM_COMPAT_CLIENT_INSTALL_PATH=<~/.steam/steam when it exists, else ~/.local/share/Steam>`, `WINEDEBUG=-all`.
- `cwd` is the program's own folder. Arguments are a list, never a shell. Standard streams are null.

Install-folder search roots (`drive_c_roots`): Direct: `%ProgramFiles%`, `%ProgramFiles(x86)%`, `C:\Games`; Wine: `<prefix>/drive_c/Program Files`, `Program Files (x86)`, `Games`; Proton: `<prefix>/pfx/drive_c/...` the same three.

The prefix directory is created (`create_dir_all`) before the first run. `ProcessRunner::run(&RunSpec) -> BoxFuture<Result<ExitStatusInfo, io::Error>>` is the seam; `TokioRunner` spawns with `tokio::process`; the manager tests use a fake that returns a chosen exit code after an optional delay.

### 4.4 Install folder detection (`installdirs.rs`, B7)

After a successful setup: `new_install_dirs(roots, since)` lists the direct sub-folders of the roots whose modified time is at or after `since - 5 s` (setup start). Of those, the best is chosen by `pick_install_folder`: prefer the one whose normalised name (lowercase letters and digits only) contains or is contained by the game's normalised name; otherwise the single remaining one; otherwise none (never a guess between several unrelated folders). Windows system folders like `Common Files`, `Windows Defender`, `Internet Explorer` are excluded. No folder found → `Installed` without a folder.

`SetInstallFolder { game, folder }` (the user's choice, or a path from the dialog) sets `install_folder`, moves the state to `Installed` and re-runs executable detection when the executable was not chosen by the user (or no longer exists).

### 4.5 Executable detection (`exe.rs`, B7)

`rank_executables(folder, name)` walks the folder to depth 4, looking at at most 5000 entries, and keeps `.exe` files (any case) except installer and helper names: begins with `unins`, `setup`, `vc_redist`, `vcredist`, `dxsetup`, `dotnet`, `ndp`, `crashreport`, `crashhandler`, `unitycrashhandler`, `ue4prereq`, `oalinst`, `physx`, `directx`, `installer`, `launcher_helper`, `notification_helper`, or anything inside a folder named `redist`, `_commonredist`, `commonredist`, `directx`, `__installer`, `prerequisites`, `support`, `engine\extras`. Order (best first): name match with the game (the exe's stem and the game name share a normalised prefix of at least 4 letters, either way), then larger file, then shallower depth, then name. At most 8 are kept. The first is the detected executable. It is never run during detection; detection only reads directory entries and sizes.

### 4.6 Cover (`cover.rs`, D11)

Allowed extensions: `png`, `jpg`, `jpeg`, `webp`, `gif`, `bmp`. `find_cover(dirs)` checks, per directory (root level only), for a file whose stem (lowercase) is `cover`, `folder`, `poster` or `boxart`. `import_cover` copies the picked file (extension checked, size at most 8 MiB, source must be a regular file) to `<covers>/<game id>.<ext>` replacing an older cover of another extension. `cover_data_url` returns `data:image/<mime>;base64,...` (the `base64` crate is already a dependency). A detected cover is copied the same way as a picked one, so the entry only ever holds a file name inside the covers folder. Setting an image replaces the cover; clearing deletes the copied file only.

## 5. The actor (`manager.rs`)

```rust
pub struct LibraryConfig { data_dir: PathBuf, runner: Arc<dyn ProcessRunner>, options: LibraryOptions, lookup: fn(&str) -> Option<PathBuf>, clock: ... }
pub struct LibraryOptions { verify_after_extract: bool, wine_prefix: Option<PathBuf>, proton_path: Option<PathBuf> }
```

Commands (each a `LibraryHandle` method; the target game's folder is passed in by the shell, per D3):

| Command | Effect |
|---|---|
| `Probe { game, folder, name }` | find the repack; compute `candidates`; detect a cover when none is set; publish the view. Idempotent, no hashing. |
| `Verify { game, folder }` | start the checksum check (ignored if one is running or the game is `SettingUp`). `Verifying`, progress, then `Ready` / `VerifyFailed`. Used after extraction (when `verify_after_extract`) and by **Check files**. |
| `CancelVerify(game)` | stop; back to `NotChecked`. |
| `InstallAnyway(game)` | `VerifyFailed` or `NotChecked` to `Ready { checked: false }`. |
| `LaunchSetup { game, folder, name }` | allowed in `Ready`, `SetupFailed`, `NotChecked`-with-repack, `Installed` (reinstall). Chooses the runner (error → `SetupFailed { message }`), spawns `setup.exe`, state `SettingUp`. On exit: code 0 → 4.4 then `Installed`; else `SetupFailed { message: "Setup closed with code N." }`. |
| `MarkInstalled { game }` | any state to `Installed` (no folder yet). |
| `SetInstallFolder { game, folder, name }` | 4.4. The folder must exist and be a directory. |
| `SetExecutable { game, path }` | the path must be an existing `.exe`; sets `executable_chosen`. `ClearExecutable` goes back to detection. |
| `Play { game }` | needs an executable and `Installed`; chooses the runner, spawns it, `playing = true` in the view; on exit adds the elapsed seconds (at least 1 s after a run) to `play_seconds`, sets `last_played`, saves. A second Play while `playing` is ignored. A runner or spawn error is shown as the entry's `last_error` (not saved). |
| `SetCover { game, path }` / `ClearCover(game)` | 4.6. |
| `SetOptions(LibraryOptions)` | in memory, like the extraction options. |
| `Forget(game)` | cancel any check; remove the entry and its copied cover; `Removed(game)`. |
| `Snapshot(reply)` | all views. |
| `Shutdown(reply)` | cancel checks, add the elapsed seconds of running sessions, save, stop. Running setup or game processes are left alone. |

Every state change saves `library.json` (debounced is not needed: changes are rare; progress and `playing` do not save). A restart loads `Verifying` as `NotChecked` and `SettingUp` as `Ready`. The play time of a game still running when the app quits is added at shutdown (elapsed so far); after a crash it is lost.

## 6. App shell (`src-tauri`)

- `settings.json` gains `verify_after_extract: bool` (default true), `wine_prefix: Option<PathBuf>`, `proton_path: Option<PathBuf>`. They are forwarded to the library as `SetOptions` the way the extraction options are. The Settings view gets a **Windows games** group: the check-after-extraction switch, and (shown on Linux only) the Wine folder and Proton folder pickers with plain notes ("Empty: an app-owned prefix is used", "Empty: Wine from the system is used").
- `AppState` holds the `LibraryHandle`. Commands (listed in `build.rs`, `capabilities/default.json` and `generate_handler!` like the others): `library_snapshot`, `library_probe`, `library_verify`, `library_cancel_verify`, `library_install_anyway`, `library_launch_setup`, `library_mark_installed`, `library_set_install_folder`, `library_set_executable`, `library_clear_executable`, `library_play`, `library_set_cover`, `library_clear_cover`, `library_cover` (returns the data URL or `None`). Each takes a game id, looks the game up in the queue snapshot (error `unknown_game` if absent, `not_extracted` for verify and setup when the game's extraction is not `Done`) and calls the handle.
- The bridge forwards `LibraryEvent`s as the webview event `library-event` (resync on lag as for the queue). It also: (a) sends `Probe` for every game of the first snapshot at start-up and for every `GameAdded`/`GameChanged` with `extraction == Done`; (b) sends `Verify` when a game's extraction goes from running to `Done` and the setting is on; (c) sends `Forget` on `GameRemoved`; (d) raises a desktop notification when a check ends (passed: "Ready to install"; failed: "Files do not match"), respecting the notifications setting, with no paths in the text.
- Shutdown sends `Library::Shutdown` after the queue (it only saves).
- Folder and file pickers use the existing `tauri-plugin-dialog` from the webview (the capability for the dialog plugin is already granted; the implementer checks `capabilities/default.json`).

## 7. UI

Follows AGENTS.md "UI": no gradients, glass, eyebrow labels, emoji or generic cards; amber only for "waiting for you"; muted red only for errors; focus ring kept; targets at least 32 px high; motion tokens already in place.

- `api.ts`: types and calls mirroring section 6; `library.svelte.ts`: a store keyed by game id, filled by `library_snapshot` and `library-event`.
- `InstallPanel.svelte` inside the focus panel, under the extraction line, shown when `extraction` is `done` (or the game has a library entry past `NotChecked`). Content by state:
  - `not_checked`: line "Files not checked yet" (or "No setup.exe found" without a repack); button **CHECK FILES** (with a repack); link-style **I installed it myself**.
  - `verifying`: line `Checking files · 42%` in neutral text with a thin bar in the game colour; button **CANCEL**.
  - `verify_failed`: red line with the message; buttons **CHECK AGAIN** and **INSTALL ANYWAY**.
  - `ready`: amber **Ready to install** label (the game is waiting for the user), the note "Checksums passed (N files)" or "No checksum list found, files not checked", the primary button **LAUNCH SETUP**.
  - `setting_up`: "Setup is running. Finish the installer in its own window."; link-style **I finished installing**.
  - `setup_failed`: red message; **LAUNCH SETUP** again; **I installed it myself**.
  - `installed`: the folder (path, **CHANGE**), the executable (name, **CHANGE**, a menu of `candidates` plus **Browse...**), **PLAY** (primary; disabled with the reason when no executable or while `playing`), the line `Played 3 h 12 min · last played 2 days ago` (or "Not played yet"), and **COVER** / **REMOVE COVER**. A missing install folder shows **Choose install folder** first.
- `Cover.svelte` takes the cover data URL when present, otherwise today's generated cover. The sidebar tile and the focus panel header use it.
- Sidebar line when the game is `Done` and extracted: `ready to install` (amber text and mark), `installing`, `installed` or `installed · 3 h played`, `playing`. Pure helper `libraryLine(view)` with unit tests; the rest of the sidebar logic is unchanged.
- Settings: the group of section 6.
- Text helpers (`formatPlayTime`, `formatLastPlayed`) are pure and tested.

## 8. Testing

Pure/unit: md5 list parsing (hash cases, `*` marker, `\` paths, comments, bad lines, escape attempts, absolute paths), plan and verify with real temp files (ok, mismatch, missing, optional skipped, cancel mid-file, progress reaches 100), repack layout (cases, nesting, no setup), exe ranking (blocklist, name match, size, depth, cap), install folder pick, runner choice (all branches with a fake lookup) and `RunSpec` for each runner, cover find/import/limits/data URL, store round trips (every state, `Verifying` and `SettingUp` saved as their stable versions, unknown state, bad file set aside).
Actor (fake runner, real temp dirs): verify then ready; failed check; cancel; install anyway; launch setup success finds the folder and exe; non-zero exit; no runner; manual folder; play adds time and sets last played; second Play ignored; forget; shutdown adds running play time; restart mapping.
Shell: command validation, bridge triggers (probe, verify-after-extract only on the running-to-done edge, forget), settings round trip and defaults.
Frontend: store reducer for events, `libraryLine`, play-time formatters, install-panel state to button mapping (a pure function `installActions(view, extractionDone)` tested without a DOM).
Live (section "Live check" of the plan): a local game folder with a small fake repack (`setup.exe` stub, `MD5/fitgirl-bins.md5`, two small bins), a fake `wine` on `PATH` that creates a folder in the prefix, run the real app: check, ready, launch setup, installed, exe detected, play (the fake wine runs a short script), play time grows, cover picked.

## 9. Risks

| Risk | Mitigation |
|---|---|
| Hashing many GB blocks a thread and the disk | `spawn_blocking`, cancel flag per read, never at start-up |
| A hostile `.md5` path reads outside the repack | lexical normalisation and root check (4.2), tested |
| Wine missing or wrong | typed error shown in plain words; manual "I installed it myself" path |
| Detection picks the wrong exe | always shown and changeable; user's choice is kept (`executable_chosen`) |
| `Installed` set while setup was cancelled in Wine | exit code decides; manual overrides exist; a non-zero exit never marks installed |
| FitGirl MD5 file layout differs from the assumption | paths tried relative to root and to the MD5 folder; unknown lines skipped; no entries gives "no checksum list" instead of a failure; recorded as an unverified assumption (no real repack is downloaded here) |
