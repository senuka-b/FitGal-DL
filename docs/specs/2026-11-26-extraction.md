# Extraction (Phase 2)

Status: approved (owner answers 2026-11-26, overnight run) · Date: 2026-11-26 · Requirements: §5.6 (FR-25 to FR-36), §11

## 1. Goal

When a game's files have all finished downloading, unpack its archives, show progress, report failures in plain words, and optionally delete the archives afterwards. It works unattended, survives a restart, and never leaves half-written output that looks finished.

Out of scope: install folders, executable detection, running installers (Phase 3), an archive library linked into the app, a settings path override for the tools, creating archives.

## 2. Decisions (see also the overnight decisions file)

| # | Decision |
|---|---|
| D1 | **Owner:** the output target is a user setting. Default: `<game folder>/extracted`, staged in `<game folder>/extracted.partial` and renamed on success. Alternative: extract straight into the game folder (no staging; see 4.5). |
| D2 | **Owner:** automatic extraction is a setting, on by default. |
| D3 | Passwords: typed per run, in memory only, sent on the tool's stdin. |
| D4 | Free space is read with a small cross-platform dependency (`fs4`), behind the trait so tests fake it. |
| D5 | A restart mid-extraction gives `Interrupted`; in subfolder mode the staging folder is deleted (in place mode partial files remain and are overwritten by the next run); nothing restarts by itself. |
| D6 | 7-Zip first; unrar only as a `.rar` fallback. No path override. |
| D7 | **Owner:** cleanup is a per-game switch (not global), off by default. |
| D8 | New status colour for extracting: rose `#e58fb0`. |

## 3. Model

```rust
// queue/mod.rs
pub struct Game { ..., pub extraction: Extraction, pub delete_archives: bool }

// extract/mod.rs
pub enum Extraction {
    NotStarted,
    Extracting { percent: u8 },          // never saved: saved as Interrupted
    Interrupted,
    Done { archives_removed: bool },
    Failed(ExtractFailure),
}

pub enum ExtractFailure {                // saved as snake_case text
    NoExtractor, NeedsPassword, WrongPassword, MissingParts,
    NotEnoughSpace, Corrupt, Io, Other,
}
```

`Cancelled` is not a stored state: a cancel deletes the staging folder and returns the game to `NotStarted`. A failure carries its plain-words text inside the `Failed` variant (`message`), used by the UI and the "copy error" button.

`GameView` gains `extraction: Extraction` (serialised as the tagged object above, so the UI reads state, percent, reason and message from it) and `delete_archives`. `GameStatus` is **not** changed; extraction is a second layer that the UI shows only when the status is `Done` (C6 precedence is untouched). `QueueEvent::GameChanged(GameView)` carries every change; `QueueEvent::ExtractProgress { game, percent }` is the coalesced 250 ms progress event (only sent when the percent changed).

### State file

`StoredGame` gains `extraction` (absent = `not_started`), saved as a tag: `{"state":"done"}`, `{"state":"failed","reason":"needs_password","message":"…"}`, `{"state":"interrupted"}`. `Extracting` is saved as `interrupted` (FR-22 pattern). An unknown value loads as `not_started` with a warning. Older files load unchanged. `schema_version` stays; the field is optional in both directions (an older build ignores unknown game fields).

On load, a game whose state is `Interrupted` keeps it; in subfolder mode the manager deletes the game's `extracted.partial` in the background at start (D5). `Game::delete_archives` is stored per game (`delete_archives`, absent = false).

### Settings

`Settings` gains `auto_extract: bool` (default true) and `extract_target: ExtractTarget` (`subfolder`, default, or `in_place`). The app shell owns the file; it forwards both to the queue through `Command::SetExtractOptions`, the same way the schedule is forwarded. The queue keeps them in memory. Cleanup is **not** a setting: it is a per-game switch (3, below).

## 4. Modules (`crates/fitgal-core/src/extract/`)

| File | Contents | Pure? |
|---|---|---|
| `mod.rs` | types above, `Extractor` trait, `ExtractJob`, `ExtractError` | - |
| `detect.rs` | `find_tools(lookup)`: candidate names and Windows folders, injected path lookup | yes |
| `sets.rs` | `archive_sets(filenames) -> Vec<ArchiveSet>`; `missing_volumes(set)` | yes |
| `output.rs` | parse a `-bsp1` progress chunk; classify tool exit code and output into `ExtractFailure`; parse `7z l -slt` total size | yes |
| `tool.rs` | `ToolExtractor`: the real `Extractor`, spawns with `tokio::process::Command` | no |
| `run.rs` | `run_extraction(...)`: pre-flight, staging, per-set extraction, rename, cleanup | no |
| `fs_ops.rs` | the only code that deletes: staging folder removal, archive removal (paths vetted) | no |

### 4.1 Detection (FR-25)

`find_tools` returns `Tools { seven_zip: Option<PathBuf>, unrar: Option<PathBuf> }`. 7-Zip names, in order: `7z`, `7zz`, `7za`, `7zr` (and on Windows `7z.exe` plus `C:\Program Files\7-Zip\7z.exe`, `C:\Program Files (x86)\7-Zip\7z.exe`). unrar names: `unrar`, `unrar-free` is skipped on purpose (it does not read RAR5), and on Windows `UnRAR.exe` on `PATH` or in `C:\Program Files\WinRAR`. The lookup walks `PATH` itself with a `fn(&str) -> Option<PathBuf>` injected for tests; no `which` crate. Detection runs when extraction starts, not at app start, so installing 7-Zip needs no restart. Choice per set: a `.rar` set uses 7-Zip if it is a full build (`7z`/`7zz`; never `7za` or `7zr`, which cannot read RAR), else unrar; a `.zip` set uses any 7-Zip except `7zr`; a `.7z` set uses any 7-Zip. Some distributions ship `7z` without RAR support (it needs an extra package). So when a `.rar` set run by 7-Zip fails with "can not open the file as archive" or "unsupported" text and unrar exists, the run clears what that set wrote (only in a folder the app owns: the staging folder or `extracted`) and runs the set once more with unrar.

### 4.2 Archive sets (FR-29)

From the filenames of the game's files (case-insensitive):

| Pattern | Set | First volume |
|---|---|---|
| `name.partN.rar` (N with any digits) | volumes 1..max | `part1`/`part01`/`part001` |
| `name.rar` + `name.r00`, `.r01`... | `.rar` then `.rNN` | `name.rar` |
| `name.7z.NNN` | 001..max | `.7z.001` |
| `name.zip`, `name.7z`, lone `name.rar` | one | itself |

Anything else (`.bin`, `.exe`, `fg-optional-*`) is not an archive and is ignored. `missing_volumes` returns the volume numbers absent from 1..=max (`part02` missing among 01, 03). The runner also checks that each part exists on disk with the size the queue recorded (`bytes_total`), so a deleted or truncated part is `MissingParts` before the tool runs. Sets are extracted in name order. A game with no archive set has no extract button and no automatic run.

### 4.3 Trait (FR-27)

```rust
pub trait Extractor: Send + Sync {
    fn tools(&self) -> Tools;                        // detection result
    fn unpacked_size(&self, job: &ListJob) -> BoxFuture<'_, Result<u64, ExtractFailure>>;
    fn extract(&self, job: ExtractJob, progress: mpsc::Sender<u8>, cancel: CancellationToken)
        -> BoxFuture<'_, Result<(), ExtractFailure>>;
    fn free_space(&self, path: &Path) -> io::Result<u64>;   // D4, faked in tests
}
```

Boxed futures (the `futures` crate is already a dependency) keep the trait object-safe; the queue holds an `Arc<dyn Extractor>` in `QueueConfig`, the way `fetcher` is generic today but without making the manager generic twice. `ToolExtractor` is the real one; tests use `FakeExtractor`.

### 4.4 Running a tool (FR-28, FR-31)

`ToolExtractor::extract` runs, for 7-Zip:

```
7z x -bsp1 -bso1 -bse1 -y -aoa -o<staging> -- <first volume>
```

`-y` and `-aoa` make a re-run overwrite instead of asking. The password, when set, is written to stdin followed by a newline (7-Zip reads it from stdin on its `Enter password:` prompt; verified locally). With no password stdin is closed, so an encrypted archive ends with the break exit code instead of hanging, and the output text `Enter password` classifies it as `NeedsPassword`. `kill_on_drop(true)` is set on the child, and on cancel the child is killed and awaited.

unrar fallback: `unrar x -y -o+ -p- <first> <staging>/` (`-p-` means "no password, fail instead of asking"); with a password `-p` is given and the password goes to stdin. There is no `-idp`: that switch turns the percentage display off. unrar's bare `NN%` text is read by the same parser (it redraws with backspaces, which count as redraw separators).

Output is read as raw bytes (not lines): `-bsp1` redraws with carriage returns. A redraw starts after a `\r`, `\n` or `\b`; the parser takes the first `NN%` of the last redraw in each chunk, because the file name that follows the percentage may hold a `%` of its own (`100% Orange Juice/x`). The stream is mapped through `String::from_utf8_lossy`. Percent only moves forward within a set; with several sets, set `i` of `n` contributes `[(i)/n, (i+1)/n)` of the whole bar.

Exit code → failure (7-Zip: 0 ok; 1 is a warning and counts as success unless the output has a CRC or data error text; 2 fatal; 255 break):

| Signal | Failure |
|---|---|
| output has `Wrong password` or `Can not open encrypted archive` | `WrongPassword` if a password was given, else `NeedsPassword` |
| `Enter password` seen and exit 255 | `NeedsPassword` |
| `Unexpected end of archive`, `Missing volume`, `Cannot find volume` | `MissingParts` |
| `CRC Failed`, `Data Error`, `Headers Error`, `is not archive` | `Corrupt` |
| `There is not enough space`, `No space left`, `ERROR_DISK_FULL`, unrar exit 5 | `NotEnoughSpace` |
| unrar exit 11 | `WrongPassword`/`NeedsPassword` as above |
| anything else non-zero | `Other` (the last lines of output are the message) |

### 4.5 The run (`run_extraction`)

Steps, each one cancellable:

1. Tools: pick per set (4.1). Missing → `NoExtractor`, message names 7-Zip (`7-zip.org`, or `p7zip`/`7zip` from the package manager) and, for `.rar`, WinRAR's unrar.
2. Sets and parts on disk (4.2) → `MissingParts`.
3. Subfolder mode: delete a stale `extracted.partial`, create it; it is the output (`-o`). In place mode: the output is the game folder itself, and the run records a snapshot (in memory) of the top-level entry names present before it starts. Existing files are overwritten (`-aoa`).
4. Space: `needed = sum(unpacked_size per set) * 1.05 + 64 MiB`; if `free_space(game folder) < needed` → `NotEnoughSpace`, message in MiB/GiB. If the listing fails, the size is unknown and the check is skipped (the tool's own error still maps).
5. For each set: `extract`. First failure stops the run, deletes staging, state `Failed`.
6. Subfolder mode: rename `extracted.partial` → `extracted` (after removing an old `extracted`), state `Done`. In place mode: nothing to rename, state `Done`.
7. If the game's `delete_archives` switch was on when the run started and every set succeeded, delete exactly the files of the sets extracted (paths the queue recorded for those files, inside the game folder, nothing else) and set `Done { archives_removed: true }`; see 4.6.
8. On cancel or failure: kill the child; subfolder mode deletes `extracted.partial`; in place mode deletes only the top-level entries that are not in the snapshot, not tracked by the queue **and** named in the archives' own listing (`7z l -slt`, the first path component of every entry). The game folder may be shared with other programs, so a new file that no archive contains (a browser download, a screenshot) is never removed; when the listing gave no names (it failed, was too big, or the set is unpacked with unrar) nothing is removed and a warning is logged. Cancel → `NotStarted`; failure → `Failed`. A crash or restart in place mode leaves partial files (D5): state `Interrupted`, nothing deleted, and the next Extract overwrites.

### 4.6 Cleanup and the queue (FR-33)

After a cleanup the files no longer exist, but the game still lists them as `Done`. The state-file recovery (`recover_from_disk`) would otherwise reset a `Done` file whose bytes vanished. Decision: the game's `Extraction::Done` carries `archives_removed: bool`: `Done { archives_removed }`. Recovery skips its repair for a game with `archives_removed`, and Extract is disabled for it ("archives were removed"). Remove with "delete files" also removes the `extracted` folder (subfolder mode only; in place mode it removes only what the queue tracks, as today). The per-game switch `Game::delete_archives` is read when the run **starts** and saved with the game (`delete_archives: true`, omitted when false).

### 4.7 Deleting code is reviewed

`fs_ops.rs` is the only code that deletes. Rules in code and tests: it only removes `<game folder>/extracted.partial`, `<game folder>/extracted`, the archive parts of the sets, and (in-place mode) top-level entries that the run created; every path must be `starts_with(game folder)` and must not be the game folder itself; a symlink is removed as a link, never followed. In-place cleanup never removes a file that existed before the run, and never an archive part or a file the queue tracks. Every task touching `tool.rs`, `run.rs` or `fs_ops.rs` gets a dedicated review for process spawning and deletion safety.

### 4.8 Cleanup mode: after each set (owner, 2026-11-26)

`Game` gains `delete_mode: DeleteMode` (`after_all`, default, or `after_each_set`, snake_case, omitted when default); it matters only while `delete_archives` is on. The extracted output (`setup.exe`, `.bin` files, the MD5 folder) is never deleted.

- `after_all`: steps 1 to 8 above, unchanged (archives are deleted once, after every set succeeded and the output is published).
- `after_each_set`: right after a set extracts successfully its files are deleted through `fs_ops::delete_archives`, before the next set starts. This frees disk space early, but it means an earlier set's archives are gone when a later set fails, so the staging design cannot discard the earlier output. Therefore in this mode **the output is written directly into the target folder** (`extracted` in subfolder mode, created if missing, never replaced; the game folder in in-place mode), with `-aoa` overwrite and no staging rename. A snapshot of the output folder's top-level names is taken **before each set**; when that set fails or is cancelled, only entries that appeared since that snapshot and are not tracked archive names are removed, so earlier sets' output survives.
- Retry after a failure in this mode: a set whose files are **all** missing on disk is treated as already extracted and skipped (it counts as done in the percent); a set with only some files missing is `MissingParts`, as before. The skip applies only when the game's `delete_archives` is on with `after_each_set`.
- `Done { archives_removed: true }` is set when every set's files were deleted. A failed run keeps whatever was already deleted; `Failed` is shown and the next Extract continues with the sets that remain.
- A restart or crash in this mode leaves the interrupted set's partial output in the target folder; the next Extract overwrites it (same as in-place, D5). The start-up cleanup of `extracted.partial` stays harmless.
- Command `SetGameDeleteMode { game, mode }`; UI: when the per-game switch is on, a two-choice control **After all extraction** / **After each archive set**.

## 5. Manager integration

New manager fields: `extractor: Arc<dyn Extractor>`, `extracting: HashMap<GameId, RunningExtraction { cancel, progress: watch, ... }>`, `auto_extract`, `extract_target`, a `extract_finished` channel. `Game` gains `delete_archives: bool`.

- A file turning `Done` calls `maybe_auto_extract(game)`: `auto_extract && all files Done && has an archive set && extraction == NotStarted` (Failed/Interrupted/Done do not auto-restart).
- `Command::Extract { game, password: Option<SecretString-like String> }`: refuses (ignored) if the game is not all-`Done`, an extraction is already running, the game is being removed, or archives were removed. Works from `NotStarted`, `Failed`, `Interrupted`, `Done`.
- `Command::CancelExtract(game)`.
- `Command::SetExtractOptions { auto_extract, target }` (settings, forwarded like the schedule) and `Command::SetGameDeleteArchives { game, delete_archives }` (per game).
- The password is a `String` in the command only; it is moved into the task and dropped after the run. `Command` derives `Debug`, so the field's `Debug` is redacted by a small newtype `Password(String)` that prints `Password(…)`.
- Progress: the task sends percents on an mpsc channel; the manager copies the last into `Extraction::Extracting` on the 250 ms tick and emits `ExtractProgress`.
- `Remove` of a game with a running extraction cancels it first, then removes (staging deleted).
- Shutdown: running extractions are cancelled and their children killed; state saved as `Interrupted` (the staging folder is deleted at shutdown if the task finished stopping; if not, at next start, D5). Shutdown waits for extraction tasks like it waits for downloads.
- Redownload of a file of the game sets the game's extraction to `NotStarted` and, if a run is active, cancels it.

## 6. UI

- `api.ts`: `ExtractionView`, `extract(game, password?)`, `cancelExtract(game)`, settings fields, the new event.
- `status.ts`: `extractionKey`/`extractionText`: only used when the game status is `Done`. Words: `extracting · 42%`, `extracted`, `extraction failed: <short reason>`, `needs password`, `extraction interrupted`, `no extractor found`. New StatusKey `extracting` with `--st-extracting: #e58fb0` in the token file.
- Sidebar line: the extraction word replaces `done` when status is `Done`. Mark colour follows the key.
- Focus panel: primary button for a `Done` game with archives: **EXTRACT** (NotStarted/Interrupted), **EXTRACTING… CANCEL** while running, **RETRY EXTRACT** after a failure, none after `Done`. `NeedsPassword`/`WrongPassword` open a small password dialog (a `Modal`, password input, no echo, nothing stored); its submit calls `extract(game, password)`. The bar shows the percent in the status colour while extracting.
- Settings view: two controls (extract automatically; **extract into** `A subfolder (extracted)` or `The game folder itself`, with a one-line note that the game folder mode leaves partial files after a crash).
- Focus panel: a per-game switch **Delete archives after extracting** (default off, saved with the game, shown next to the schedule switch), with a one-line warning.
- Notifications: a desktop notification when an extraction finishes or fails (respecting the existing notifications setting).
- The impeccable critique runs before the UI commit (AGENTS.md "UI").

## 7. Testing

Unit (pure): detection with an injected lookup (Linux and Windows layouts), set grouping (all patterns above, mixed case, gaps), progress parsing from real captured chunks, failure classification table, listing size parse, state-file round trips for each extraction state including `Extracting → interrupted`, status text.

Queue (with `FakeExtractor` and a fake clock): auto-extract starts exactly when the last file is `Done`; not when a file is paused/failed; not when `auto_extract` is off; manual Extract; retry after failure; cancel returns to `NotStarted`; restart gives `Interrupted`; the staging folder is removed at start; a second Extract while running is ignored; cleanup deletes only archive parts and only on success; a failure deletes nothing.

Integration (real tools, gated: skipped when `7z` is missing, named `needs_7z`): build fixtures with `7z a -v1m` in a temp dir (multi-volume `.7z`, an encrypted one with `-mhe=on`, a zip), then: extraction succeeds with progress ending at 100; no password → `NeedsPassword`; wrong → `WrongPassword`; a removed volume → `MissingParts`; cancel kills the child (no `7z` left running) and leaves no staging folder. No `rar` binary exists on the dev machine, so RAR specifics (naming, exit codes) are covered by pure tests only; this is recorded as a known gap.

Live check: run the real app (`pnpm tauri dev`), add a game whose files are replaced with locally built multi-volume archives, watch it auto-extract, then password, cancel, restart-in-the-middle and cleanup.

## 8. Risks

| Risk | Mitigation |
|---|---|
| A tool prints a password prompt and hangs | stdin is always piped and closed; the child is killed on cancel and on drop |
| Archive named like a path escape | tool arguments are a list after `--`; destination is our staging folder; 7-Zip/unrar strip `..` |
| Deleting the wrong files | `fs_ops` vetting and its dedicated tests and review |
| Disk fills mid-run | pre-flight check, and the tool's own error mapped |
| RAR-specific behaviour untestable here | pure tests, recorded gap |
| Cleanup invalidates download recovery | `Done { archives_removed }` (4.6) |
| In-place mode cannot stage | snapshot of top-level names before the run; cancel/failure delete only new entries (4.5); an interrupted run leaves partial files and says so |
