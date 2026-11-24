# Spec: queue manager, file state machine and persistence

Status: approved · Date: 2026-11-21 · Requirements: §4 (Domain model, File states), FR-15 (`max_concurrent`), FR-19, FR-21–FR-23, NFR-2, §15 C1, C2, C6, C8 · Follows: download engine

> **Changed by the app-shell spec (2026-11-23):** the queue no longer reads or writes `settings.json`. The file now holds every §5.5 setting and is owned by the app shell. `QueueConfig` takes the starting `max_concurrent` (clamped to 1..=8), and `SetMaxConcurrent` is applied in memory and not saved. The queue loads `state.json` only.

## Purpose

The download engine turns one link into one verified file. This slice adds what sits above it: a **queue** that holds games and files, decides which file runs next, never runs more than `max_concurrent` downloads, follows the file state machine, and **saves everything to disk** so the app survives a restart or a crash. It lives in `fitgal-core` with no UI. Tauri comes in a later spec and will only send commands to the queue and listen to its events.

A CLI example (`examples/queue.rs`) drives the queue end to end, so the owner can test a real multi-file game, kill the process, restart it and resume.

## Goals

1. One `QueueManager` task owns every `Game` and `File`. Other code talks to it only through an `mpsc` command channel and listens to a `broadcast` event channel. There is no shared `Mutex` (requirements §7).
2. The file state machine of §4 is a set of pure functions with unit tests.
3. At most `max_concurrent` files hold a download slot (default 3, range 1–8, changeable live). A file takes its slot **before** it resolves (C1). Lowering the limit stops the extra running files at once (see "Lowering `max_concurrent`").
4. While the resolver waits for a human click, no queued file starts. Files that are already downloading keep going (C2).
5. Per-file, per-game and global actions from FR-21 work, including pause (within 1 s, FR-19), retry, redownload and remove.
6. State is saved to one JSON file with atomic writes, at most once per second, and flushed on shutdown (FR-22). A crash loses at most about 1 s of state and never produces a false `Done` (NFR-2).
7. On startup, every file that was active becomes `Paused`. Nothing starts until the user asks (FR-23).
8. The queue calls `download_file`. It does not reimplement downloading.

## Non-goals

- Tauri commands, events to the webview, the UI, notifications, single instance (FR-24). These come in the app-shell spec.
- Link parsing and the add dialog (FR-1–FR-5). The queue receives already parsed `ParsedLink`s.
- FR-11 preflight. This spec only provides the start command. The app shell decides to start the first file of a game first; the queue already starts files in order.
- Settings other than `max_concurrent` (download root, wait time, browser path, notifications belong to the app-shell spec). The settings file now holds every §5.5 setting and is owned by the app shell (see the note at the top); the queue does not touch it.
- Bandwidth limits, scheduling, segmented downloads.

## Anti-goals

- A `Done` file whose size was never verified.
- A state file left half-written or empty after a crash.
- A file that starts downloading after a restart without the user asking.
- A direct URL or cookie in the state file or in an event.
- A `Mutex` or `RwLock` shared between tasks.

## Changes to merged code (owner approved, additive)

The queue can only see what `download_file` reports. Two small additions give it the phases the state machine needs:

1. **`Progress` gains a `phase: Phase` field** (`download/mod.rs`). `Progress` stays `Copy`.

   ```rust
   #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
   pub enum Phase {
       #[default]
       Resolving,
       Downloading,
       Verifying,
       /// Waiting before attempt `attempt` (2, 3, ...).
       Retrying { attempt: u32 },
   }
   ```

   `download_file` sends `Resolving` before each resolve and `Retrying { attempt }` before each backoff sleep. `download_once` sends `Downloading` with its first report and `Verifying` before `finish_file`. The existing tests keep passing; new tests check the phase order.

2. **The resolver can say "a human is needed" while it waits.** `LinkResolver` gains a provided method `fn set_waiting_signal(&mut self, signal: watch::Sender<bool>) {}` whose default body does nothing, so existing implementations still compile. `ChromeResolver` overrides it and keeps the sender. It sends `true` just before `raise_window` and `false` after `wait_for_human` returns or fails. With no signal set, nothing changes.

## Module layout (in `crates/fitgal-core`)

```
src/queue/mod.rs        # module doc, public types: ids, Game, File, FileStatus, FailReason, commands, events, QueueHandle
src/queue/state.rs      # pure: the state machine (allowed transitions), game status (C6), restart rules (FR-23)
src/queue/schedule.rs   # pure: which queued files start now
src/queue/manager.rs    # QueueManager: the task that owns the state and runs the loop
src/queue/worker.rs     # ResolverWorker + ResolverHandle: shares one resolver between download tasks
src/store/mod.rs        # module doc, StoreError, app-data paths
src/store/atomic.rs     # write_atomic: temp file, fsync, rename, fsync folder
src/store/state_file.rs # the JSON shape of the state file, load and save, schema_version
src/store/settings.rs   # Settings (all §5.5 settings), load and save; used by the app shell, not the queue
examples/queue.rs       # end-to-end CLI
```

`lib.rs` gains `pub mod queue;` and `pub mod store;`.

## Domain model

```rust
pub struct GameId(Uuid);   // newtypes, so a GameId can't be passed where a FileId belongs
pub struct FileId(Uuid);

pub struct Game {
    pub id: GameId,
    pub name: String,
    pub folder: PathBuf,       // absolute
    pub created_at: u64,       // Unix seconds (std SystemTime; no date crate)
    pub files: Vec<File>,      // in paste order
}

pub struct File {
    pub id: FileId,
    pub link: ParsedLink,      // saved as the URL string, re-parsed on load
    pub status: FileStatus,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    pub attempts: u32,
    pub last_error: Option<String>,  // the error's Display text, for "copy error"
}

pub enum FileStatus {
    Queued,
    Resolving,
    WaitingForUser,
    Downloading,
    Verifying,
    Retrying { attempt: u32 },
    Paused,
    Failed(FailReason),
    Done,
}

pub enum FailReason {
    FileRemoved, HttpStatus(u16), SizeMismatch, Incomplete, Network,
    UnexpectedBody, DestinationExists, Io, ResolverUnavailable, RetriesExhausted,
}
```

- `file_id` and `filename` come from `ParsedLink`, so they are not stored twice.
- `FailReason` is made from a `DownloadError` by one function (`FailReason::from_error`). `RetriesExhausted` keeps its own reason; `last_error` holds the full text, including the last cause.
- **Derived, never stored:** the game's status (C6), its bytes done and total, its speed and time left, each file's speed and time left.
- `install_dir` and `executable` are still reserved (§4). The loader ignores unknown fields, so a later phase can add them without a migration.

### Active states

`Resolving`, `WaitingForUser`, `Downloading`, `Verifying` and `Retrying` are **active**: the file holds a download slot and has a running task. `Queued`, `Paused`, `Failed` and `Done` are **idle**.

### State machine (`state.rs`, pure)

| From | Event | To |
|---|---|---|
| `Queued` | scheduler gives it a slot | `Resolving` |
| active | `Progress.phase` changes | `Resolving` / `Downloading` / `Verifying` / `Retrying` |
| `Resolving` | resolver signals "waiting" for this file | `WaitingForUser` |
| `WaitingForUser` | signal clears | `Resolving` |
| active | task ends `Done` | `Done` |
| active | task ends with an error | `Failed(reason)` |
| active | task ends `Cancelled` after a pause | `Paused` |
| active | task ends `Cancelled` after a limit cut | `Queued` (the `.part` file stays; `attempts` unchanged) |
| `Queued` | pause | `Paused` (no task to stop) |
| `Paused` | start / resume | `Queued` |
| `Failed` | retry | `Queued`, `attempts = 0`, `last_error = None` |
| any | redownload | after the task stops and the files are deleted: `Queued`, bytes 0, total `None`, attempts 0 |
| `Done` | start, pause, retry | no change (ignored) |

Any other pair is ignored and logged at `debug`. The function is `fn apply(status: &FileStatus, event: FileEvent) -> Option<FileStatus>`, where `None` means "not allowed, ignore". Every row has a unit test.

### Game status (C6)

`fn game_status(files: &[File]) -> GameStatus`, from the highest precedence: `WaitingForUser`, then `Active` (any `Resolving`, `Downloading` or `Verifying`), then `Retrying`, then `Failed { count }`, then `Paused`, then `Queued`, then `Done` (every file done). An empty game is `Done`.

## Concurrency design

```
               commands (mpsc)                     events (broadcast)
UI / CLI ───────────────────────▶ QueueManager ───────────────────────▶ UI / CLI
                                   │   ▲   ▲
                    spawns per file│   │   │ TaskFinished (mpsc, internal)
                                   ▼   │   │ WaitingChanged (from the worker)
                            download task ─┘   │
                 download_file(ResolverHandle) │
                                   │ ResolveRequest (mpsc)
                                   ▼           │
                            ResolverWorker ────┘  owns the one ChromeResolver
```

### Sharing one resolver (`worker.rs`)

`download_file` takes `&mut R` and keeps it for the whole download, so several downloads cannot borrow the one browser. The fix uses channels, not a lock:

- `ResolverWorker<R: LinkResolver>` is a task that owns the resolver. It takes `ResolveRequest { file: FileId, link: ParsedLink, cancel: CancellationToken, reply: oneshot::Sender<Result<Resolved, ResolveError>> }` from an `mpsc` channel, **one at a time** (FR-9).
- `ResolverHandle { requests: mpsc::Sender<ResolveRequest>, file: FileId, cancel: CancellationToken }` is cheap to clone and implements `LinkResolver`. Each download task gets its own handle. Its `resolve` sends a request and awaits the reply.
- The worker races each resolve against the request's `cancel` token (`select!`). A pause or remove during `WaitingForUser` therefore drops that resolution and frees the browser for the next request (C2). A request whose token is already cancelled is skipped. A request whose reply receiver is gone is skipped too.
- The worker gives the resolver a `watch::Sender<bool>` through `set_waiting_signal` and watches the receiver. When it changes, the worker sends `WaitingChanged { file: Option<FileId> }` (the file it is resolving, or `None`) to the manager.
- If the worker has stopped, `ResolverHandle::resolve` returns a new `ResolveError::WorkerGone`, which `From<ResolveError> for DownloadError` sorts into `ResolverUnavailable` (not retryable).

### The manager loop (`manager.rs`)

`QueueManager::spawn(config) -> QueueHandle` starts the task. The loop is a `tokio::select!` over:

1. a command from `QueueHandle`;
2. a `TaskFinished { file, result }` from a download task;
3. a `WaitingChanged` from the resolver worker;
4. a 250 ms tick: read each running file's `watch::Receiver<Progress>`, update `bytes_done`, `bytes_total`, `status` from `phase`, and send one `Progress` event with all changed files (at most 4 per second per file, FR-20; coalesced, NFR-3);
5. a 1 s save tick: if the state is dirty, save it (FR-22 debounce).

After every command or finished task the manager runs `schedule`, then marks the state dirty if anything changed.

Each running file has a `Running { cancel: CancellationToken, progress: watch::Receiver<Progress>, stop: Option<StopIntent> }` entry in a `HashMap<FileId, Running>` that only the manager touches. `StopIntent` is `Pause`, `Requeue` (a limit cut), `Remove { delete_files: bool }` or `Redownload`. A stop **cancels the token and records the intent**; the file's new state is set when `TaskFinished` arrives, so a slot is freed only once the task has really stopped. When a second stop arrives before the task ends, the stronger intent wins: `Remove` > `Redownload` > `Pause` > `Requeue`. Two `Remove`s keep `delete_files = true` if either asked for it. So "pause, then remove" removes, and a pending limit cut never hides a user's pause.

### Scheduling (`schedule.rs`, pure)

`fn pick_next(games: &[Game], running: usize, max_concurrent: usize, resolver_waiting: bool) -> Vec<FileId>`:

- returns nothing while `resolver_waiting` is true (C2);
- otherwise returns up to `max_concurrent - running` `Queued` files, games in add order and files in paste order.

### Lowering `max_concurrent`

`SetMaxConcurrent(n)` with `n` below the number of running files stops the extra ones straight away. They go back to `Queued`, not `Paused`: the user did not pause them, so they start again on their own when a slot frees, resuming from their `.part` files.

`fn pick_to_stop(games: &[Game], stopping: &HashSet<FileId>, max_concurrent: usize) -> Vec<FileId>` (pure, in `schedule.rs`) picks which. Files that already have a stop intent (`stopping`) don't count as running and aren't picked again. It stops `running - max_concurrent` files, choosing in this order:

1. **Files that are not moving bytes first:** `Retrying`, `WaitingForUser`, `Resolving`. Stopping them throws nothing away: no connection is open and no bytes are in flight. Stopping a `WaitingForUser` file also frees the resolver (C2).
2. **Then `Downloading` files.** Stopping one closes its connection; its bytes stay in the `.part` file, so the cost is one re-resolve and one new request later.
3. **Within each group, the file that comes last in queue order first** (the latest game, then the latest file in it). That is exactly the reverse of `pick_next`, so the files left running are the earliest ones in the queue, and when slots free up later, the scheduler restarts the stopped files in the same order. Choosing by "least progress" instead would fight the scheduler: it would stop a file that `pick_next` restarts first.
4. **`Verifying` files are never stopped.** They are a moment from `Done`, and stopping one would only repeat the size check. If only `Verifying` files are over the limit, the queue runs over it briefly, until they finish.

Raising the limit just runs `pick_next` again.

### Download tasks

For each picked file the manager creates a token and a `watch` channel, sets the status to `Resolving` (the slot is taken here, C1), and `tokio::spawn`s:

1. **C8 adoption.** If `<final>` exists and `<final>.part` does not, rename `<final>` to `<final>.part`. The engine then asks the server for the bytes after it. A `416` whose total equals the size verifies and renames it back (`Done` with no body). A shorter file resumes. A longer one fails with `SizeMismatch`, which offers redownload. If both exist, the final file is left alone and the engine reports `DestinationExists`.
2. `download_file(&mut handle, &fetcher, &link, &dest, &policy, &cancel, &progress_tx)` with `dest.known_total = file.bytes_total`.
3. Send `TaskFinished { file, result }`.

The fetcher is shared by clone (`F: HttpFetcher + Clone + Send + Sync + 'static`; `ReqwestFetcher` wraps a `reqwest::Client`, which is a cheap handle). The manager is generic over the fetcher. The resolver type is hidden behind the worker, so the manager does not name it.

### Handling `TaskFinished`

| Result | Stop intent | New state |
|---|---|---|
| `Ok(Done { total })` | none, `Pause` or `Requeue` | `Done`, `bytes_done = bytes_total = total` (a pause that came too late loses: the file is done) |
| `Ok(Done { total })` | `Remove` / `Redownload` | the intent is honoured as in the rows below (the user asked for the file to go or to start over) |
| `Ok(Cancelled { bytes_done })` | `Pause` | `Paused` |
| `Ok(Cancelled { bytes_done })` | `Requeue` | `Queued` |
| `Ok(Cancelled)` or `Err` | `Remove { delete_files }` | removed from its game; if `delete_files`, delete `.part` and the final file |
| `Ok(Cancelled)` or `Err` | `Redownload` | delete `.part` and the final file, reset, `Queued` |
| `Err(e)` | none | `Failed(FailReason::from_error(&e))`, `last_error = e.to_string()`, `attempts` from `RetriesExhausted` or 1 |
| `Ok(Cancelled)` | none | `Paused` (should not happen; logged) |

Remove and redownload on an idle file need no download task to stop first. File deletion ignores "not found". **Deleting never runs inside the manager loop:** unlinking a multi-GB file can take a noticeable time, and while the loop waits, no pause, progress or save is handled (FR-19). The manager updates its state first and hands the deletion to a spawned task. A redownloaded file does not become schedulable until its delete task reports back, so a restart can never race its own delete. The game's folder is never deleted (it may hold the user's own files); a game with no files left is removed only by a game-level remove.

Other rules from the concurrency review: a `Start` on a running file whose stop intent is `Pause` turns the intent into `Requeue` (the last request wins). While shutting down, every command except `Snapshot` and `Shutdown` is ignored (`add_game` sees `Stopped`). A failed final save makes `shutdown()` return `QueueError::SaveFailed`. A resolve cancelled in the worker returns `ResolveError::Cancelled`, not `WorkerGone`.

## Commands and events

```rust
pub enum Target { File(FileId), Game(GameId), All }

pub enum Command {
    AddGame { name: String, folder: PathBuf, links: Vec<ParsedLink>, reply: oneshot::Sender<Result<GameId, AddError>> },
    Start(Target),      // Paused → Queued; for a game or All also Failed → Queued as a retry (C6)
    Pause(Target),
    Retry(Target),      // Failed → Queued
    Redownload(Target),
    Remove { target: Target, delete_files: bool },
    SetMaxConcurrent(usize),        // clamped to 1..=8, applied in memory; not saved
    Snapshot(oneshot::Sender<QueueSnapshot>),
    Shutdown(oneshot::Sender<()>),  // pause everything, wait for the tasks, save, stop
}
```

`QueueHandle` wraps the sender with one `async fn` per command (`add_game`, `start`, `pause`, …, `snapshot`, `shutdown`) and `subscribe() -> broadcast::Receiver<QueueEvent>`. If the manager has stopped, the methods return `QueueError::Stopped`.

"Resume all" is `Start(Target::All)` and "pause all" is `Pause(Target::All)`. "Open folder" and "copy error" need no command: the UI reads `folder` and `last_error` from the snapshot.

`AddError`: `FolderInUse` (another game has the same folder, C8), `DuplicateLink` (a link already in the queue, by `file_id`), `DuplicateFilename` (two links in one game with the same file name, compared without case), `NoLinks`. **New games start with every file `Paused`** until a `Start`, so adding never starts a surprise download. The app shell sends `Start` right after the add dialog's confirm (builder call; it keeps "nothing starts without the user asking" true everywhere).

```rust
pub enum QueueEvent {
    GameAdded(GameView),
    GameRemoved(GameId),
    FileRemoved(FileId),
    FileChanged(FileView),            // status, bytes, attempts or error changed
    Progress(Vec<FileProgress>),      // the 250 ms batch: id, bytes_done, bytes_total, speed, seconds_left
    ResolverWaiting(Option<FileId>),  // C2: Some while a click is needed
}
```

Events go over `tokio::sync::broadcast` (capacity 1024). A slow listener that lags gets `RecvError::Lagged` and should ask for a fresh `Snapshot`; the manager never waits for a listener. `GameView`/`FileView` are plain `Clone + Serialize` copies with the derived game status included.

## Persistence (`store/`)

### Location

`directories::BaseDirs::data_local_dir()/FitGal-DL/`, the same app-data folder the resolver uses for the browser profile. Files:

- `state.json` — games and files.
- `settings.json` — `{ "schema_version": 1, "max_concurrent": 3, "download_root": null, "token_wait_secs": 15, "browser_path": null, "show_browser": false, "notifications": true }`. Owned by the app shell; a missing field takes its default. The queue never opens it.

`QueueConfig` takes the folder **and the starting `max_concurrent`** as parameters, so tests use a `tempfile` folder and any limit.

### Format

```json
{
  "schema_version": 1,
  "games": [
    {
      "id": "6f1c…", "name": "Some Game", "folder": "/home/u/Games/Some Game",
      "created_at": 1795000000,
      "files": [
        { "id": "…", "link": "https://fuckingfast.co/abc#Some_Game.part01.rar",
          "status": "paused", "bytes_done": 1048576, "bytes_total": 524288000,
          "attempts": 0, "last_error": null }
      ]
    }
  ]
}
```

- Pretty-printed, with `serde` derives on separate `Stored*` structs in `state_file.rs`, so the on-disk shape can stay stable while the in-memory types change.
- `status` is a lowercase tag; `failed` carries `"reason"`. **Active states are never written.** The saver maps them to `paused` (with `bytes_done` as known), so the restart rule holds even if the app dies a moment after a save. FR-23 is then applied on load anyway, for older files.
- Not stored: direct URLs, cookies, speed, game status.

### Atomic write (`atomic.rs`)

`write_atomic(path, bytes)`: write `<name>.tmp` in the same folder, `sync_all` it, `rename` over `path`, then on Unix open the folder and `sync_all` it so the rename itself survives a power loss (on Windows the folder sync is skipped; `rename` uses `MoveFileEx` with replace). A crash at any step leaves either the old file or the new one. A leftover `.tmp` is ignored and overwritten next time.

Saving runs on the manager task with `tokio::task::spawn_blocking` for the file I/O; the manager serializes first, so the blocking task owns its bytes and nothing is shared. A save that fails is logged, the state stays dirty, and the next tick tries again.

### Load and startup

1. No `state.json`: an empty queue.
2. Unparseable JSON: rename it to `state.json.corrupt-<unix seconds>`, log an error, start empty. The user's files on disk are untouched.
3. `schema_version` greater than ours: refuse to start (`StoreError::NewerSchema`), so an older build never overwrites a newer file.
4. A stored link that no longer parses: the file is kept as `Failed(Io)` with `last_error` saying so (builder call; it should not happen because links were valid when saved).
5. FR-23: every active status, and `Queued`, becomes `Paused`. `Queued` is included because the scheduler would otherwise start it on its own after a restart. `Queued` is still written as `queued`, so the file says what the user asked for; only loading changes it.
6. C8 crash recovery: for a non-`Done` file whose final file exists with size equal to its `bytes_total`, and no `.part`, mark it `Done`. If a `.part` exists, set `bytes_done` to its length (the `.part` is the truth for resume).

## The CLI example (`examples/queue.rs`)

```
cargo run -p fitgal-core --example queue -- [--add <links.txt> --name <name> --dir <folder>] [--show]
```

- Loads the state from the normal app-data folder (or `--state-dir <folder>`), and the settings from the same folder for the starting limit and the browser options.
- With `--add`, parses the file's links with `parse_link` and adds a game.
- Sends `Start(All)` and prints one line per file about once a second (status, percent, MiB/s), plus a line when a click is needed.
- Ctrl-C sends `Shutdown`: everything pauses, state is saved, the browser closes. Running it again (without `--add`) and it resumes from the `.part` files.
- `kill -9` during a download, then a re-run, shows the files as paused and resumes them (acceptance §13 item 3).

## Crates added

- `uuid` (`v4`, `serde`) for game and file ids. Justified in the guide: random ids that never collide across restarts; a counter would need its own persisted state.
- No new `tokio` features in normal deps: the library needs only `rt` (`spawn`, `spawn_blocking`). The example uses the existing dev-dependency `rt-multi-thread`.

## Tests

Unit (pure):
- `state.rs`: every row of the transition table, including ignored pairs; `game_status` precedence for each C6 rule; FR-23 restart mapping.
- `schedule.rs`: respects `max_concurrent`, game then paste order, nothing while waiting (C2), nothing when over the limit after lowering it.
- `FailReason::from_error` for every `DownloadError` variant.
- `state_file.rs`: round trip; active states saved as `paused`; unknown fields ignored; newer `schema_version` refused; corrupt file renamed aside.
- `atomic.rs`: the new content replaces the old; a stale `.tmp` doesn't break it.

Manager (tokio tests with a fake `LinkResolver` and a fake `HttpFetcher` that streams a chunk and can hang, like the engine tests; each test in a `tempfile` folder):
- with 5 queued files and `max_concurrent = 2`, never more than 2 are active, and all 5 finish `Done`;
- lowering `max_concurrent` from 3 to 1 stops two running files within 1 s, they end `Queued` with their `.part` files kept, the earliest file keeps downloading, and the stopped ones restart (resuming) after it finishes;
- a slot is taken before resolving (C1): with `max_concurrent = 1`, the second file is not even resolved until the first ends;
- while the fake resolver reports waiting, no new file starts, a running download keeps progressing, and `ResolverWaiting` is sent (C2);
- pausing the waiting file releases the resolver, and the next file resolves (C2);
- pause during a download gives `Paused` within 1 s, keeps the `.part`, and a later `Start` resumes from its length;
- a `FileRemoved` file fails and the rest of the game still finishes (acceptance §13 item 5);
- retry resets `attempts` and `last_error`;
- redownload deletes the `.part` and starts from 0; remove with `delete_files` deletes both files; remove without it keeps them;
- `AddGame` rejects a folder in use and a duplicate link;
- restart: state saved with a downloading file loads as `Paused` with the `.part` length;
- C8: a final file with the right size and no `.part` becomes `Done` on load; an existing final file at add time is adopted and verified by a 416;
- debounce: many changes within one second produce one save (tokio paused clock, counting writes through a test hook in `QueueConfig`);
- shutdown pauses everything and writes the state before replying.

Engine additions: `Progress.phase` goes `Resolving → Downloading → Verifying` on a clean download and shows `Retrying { attempt: 2 }` after one retryable failure. Resolver: no live test; the signal is covered by the fake.

## Done when

1. Every test above passes; `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test -p fitgal-core` are clean.
2. `examples/queue.rs` downloads a real multi-file game; Ctrl-C and a re-run resume; `kill -9` and a re-run resume with correct final sizes. The owner provides links; they are never committed.
3. `guide.html` is updated under the guide rules: `examples/queue.rs` `main` becomes the third entry point and the walkthrough steps into the manager, the worker, the store and the pure modules line by line. New concepts are taught where first met (newtypes, `HashMap`, `oneshot`, `broadcast`, `spawn_blocking`, `serde` derives and attributes, `impl` of a trait for a handle, the actor pattern). Crates, decision log and changelog are updated.
4. Requirements updated where this spec refines them: FR-22 location and active states saved as paused; §4 `Phase` vs status.

## Calls made by the spec author (owner can override)

- New games start `Paused`; the app sends `Start` after confirm.
- `Progress.phase` and the resolver waiting signal are additive changes to merged code (owner approved the direction).
- One resolver shared through a worker task and a `LinkResolver` handle, not a lock.
- Active states are saved as `paused`.
- A corrupt state file is moved aside, not deleted, and the queue starts empty.
- C8 "exists" is handled by adopting the final file as `.part`, so the engine's own 416/resume rules verify it. A shorter existing file resumes instead of asking.
- Lowering `max_concurrent` stops the extra running files and requeues them (not pauses), idle ones first, then the latest in queue order; `Verifying` files are never stopped.
- Events go over `broadcast`; a lagging listener re-reads a snapshot.
- `created_at` is Unix seconds from `SystemTime`, no date crate.
- The game folder is never deleted by the app.
