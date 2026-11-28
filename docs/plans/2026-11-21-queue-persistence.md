# Queue manager and persistence Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One `QueueManager` task that owns all games and files, runs them through `download_file` with `max_concurrent` slots, and saves state atomically to JSON.

**Architecture:** Actor pattern: the manager owns state and reacts to commands (`mpsc`), finished tasks and ticks, and publishes events (`broadcast`). One resolver worker task owns the browser; download tasks reach it through a `ResolverHandle` that implements `LinkResolver`. Pure modules (`state.rs`, `schedule.rs`) hold the rules; `store/` holds the file format.

**Tech Stack:** Rust 2024, tokio (`rt`, `sync`, `time`, `fs`), tokio-util, serde/serde_json, uuid (new), directories, thiserror, tracing.

**Spec:** `docs/specs/2026-11-21-queue-persistence.md`

## Global Constraints

- Crate: `crates/fitgal-core`. Checks: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test -p fitgal-core` from the repo root.
- No `unwrap`/`expect` outside tests and example startup. `thiserror` errors, `tracing` logs.
- Every new module starts with a `//!` doc; every public item has `///` docs. Readability first (the owner is learning Rust): small functions, explicit types where they help, no clever macros.
- No `Mutex`/`RwLock` anywhere in the queue.
- Never write a direct URL or cookie to the state file, an event or a log.
- `max_concurrent`: default 3, clamped to 1..=8.
- Save debounce: at most once per 1 s; progress tick: 250 ms; pause takes effect within 1 s.
- Never name the private reference in code, comments, docs or commit messages.
- Commit with conventional messages; never commit `guide.html`, `CLAUDE.md`, `AGENTS.md`, `.superpowers/`.

## Review Focus

1. Pause or remove while the resolver is waiting for a click: the browser must be released, and the next file must resolve (test in Task 4 and Task 5).
2. A crash between the `.part` rename and the next save: the file must load as `Done`, not re-download over itself (test in Task 3).
3. Pause arriving just as a download finishes: the file must end `Done`, not `Paused` (test in Task 5).
4. Two quick `Redownload`s on the same running file: only one deletion and one restart (test in Task 5).
5. A state file written by a newer build: must not be overwritten (test in Task 3).

---

### Task 1: Engine phase and resolver waiting signal

**Files:**
- Modify: `src/download/mod.rs` (`Phase`, `Progress.phase`), `src/download/retry.rs`, `src/download/engine.rs`, `src/resolve/mod.rs` (`LinkResolver::set_waiting_signal`), `src/resolve/chrome.rs`, `src/error.rs` (`ResolveError::WorkerGone`).

**Interfaces:**
- Produces: `pub enum Phase { #[default] Resolving, Downloading, Verifying, Retrying { attempt: u32 } }` (derive `Debug, Clone, Copy, Default, PartialEq, Eq`), re-exported from `download`. `Progress { …, pub phase: Phase }`.
- Produces: `trait LinkResolver { fn resolve(..); fn set_waiting_signal(&mut self, _signal: tokio::sync::watch::Sender<bool>) {} }`.
- Produces: `ResolveError::WorkerGone` ("the resolver stopped"), mapped to `DownloadError::ResolverUnavailable` in `From<ResolveError>`.

- [ ] Write failing tests in `retry.rs`/engine tests: `phases_go_resolving_downloading_verifying_on_a_clean_download` (record every value the `watch` receiver sees via `changed()` in a side task, assert the order contains `Resolving`, then `Downloading`, then `Verifying`); `a_retry_reports_retrying_with_the_next_attempt_number` (503 once then 200; assert `Retrying { attempt: 2 }` was seen). Error test: `worker_gone_is_resolver_unavailable_and_not_retryable`.
- [ ] Run; expect compile failure.
- [ ] Implement: `download_file` uses `send_modify` to set `phase = Resolving` before each resolve and `Retrying { attempt: failures + 1 }` before the backoff sleep; `download_once` sets `Downloading` in its first report and `Verifying` before `finish_file`. `ChromeResolver` stores `Option<watch::Sender<bool>>`, sends `true` before `raise_window` and `false` after `wait_for_human` (on both outcomes).
- [ ] Run all crate tests; expect PASS (existing tests updated only where they build a `Progress` literal).
- [ ] Commit `feat(download): report the download phase; let the resolver signal a pending click`.

### Task 2: Domain types and pure rules

**Files:**
- Create: `src/queue/mod.rs`, `src/queue/state.rs`, `src/queue/schedule.rs`. Modify: `src/lib.rs`, `Cargo.toml` (`uuid = { version = "1", features = ["v4", "serde"] }`).

**Interfaces:**
- Produces (in `queue/mod.rs`): `GameId(Uuid)`, `FileId(Uuid)` (derive `Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize`, `fn new() -> Self` random); `Game`, `File`, `FileStatus`, `FailReason` exactly as the spec's Domain model; `FileStatus::is_active(&self) -> bool`; `FailReason::from_error(&DownloadError) -> FailReason`.
- Produces (in `state.rs`): `pub enum FileEvent { Scheduled, PhaseChanged(Phase), ResolverWaiting, ResolverDone, Finished, Failed(FailReason), Paused, Start, Retry, Reset }`; `pub fn apply(status: &FileStatus, event: &FileEvent) -> Option<FileStatus>`; `pub enum GameStatus { WaitingForUser, Active, Retrying, Failed { count: usize }, Paused, Queued, Done }`; `pub fn game_status(files: &[File]) -> GameStatus`; `pub fn status_after_restart(status: &FileStatus) -> FileStatus`.
- Produces (in `schedule.rs`): `pub fn pick_next(games: &[Game], running: usize, max_concurrent: usize, resolver_waiting: bool) -> Vec<FileId>`; `pub fn pick_to_stop(games: &[Game], stopping: &HashSet<FileId>, max_concurrent: usize) -> Vec<FileId>` (spec "Lowering `max_concurrent`"). `FileEvent` also gets `Requeued` (active → `Queued`).

- [ ] Write the tests: one per row of the spec's transition table (e.g. `queued_file_becomes_resolving_when_scheduled`, `done_file_ignores_pause`, `failed_file_retry_goes_to_queued`, `active_file_requeued_after_a_limit_cut_goes_to_queued`); one per C6 precedence rule (`waiting_beats_downloading`, `failed_shows_count_when_nothing_is_active`, `empty_game_is_done`); `active_states_become_paused_after_restart` for all five active states; `from_error` for every `DownloadError` variant; schedule tests `never_exceeds_max_concurrent`, `picks_games_in_add_order_then_files_in_paste_order`, `picks_nothing_while_the_resolver_waits`, `picks_nothing_after_max_concurrent_is_lowered_below_running`; stop tests `stops_nothing_when_within_the_limit`, `stops_files_not_moving_bytes_before_downloading_ones`, `stops_the_latest_in_queue_order_first`, `never_stops_a_verifying_file`, `files_already_stopping_are_not_counted_or_picked`.
- [ ] Run; expect compile failure.
- [ ] Implement. `apply` is a single `match (status, event)`; `Retry` on `Failed` and `Start` on `Paused` give `Queued`; the attempts reset is done by the manager, not here.
- [ ] Run; PASS. Commit `feat(queue): domain types, file state machine and scheduler rules`.

### Task 3: Persistence (`store/`)

**Review:** per-task — persisted format

**Files:**
- Create: `src/store/mod.rs`, `src/store/atomic.rs`, `src/store/state_file.rs`, `src/store/settings.rs`. Modify `src/lib.rs`, `src/error.rs` (`StoreError`).

**Interfaces:**
- Consumes: Task 2 types.
- Produces: `pub const SCHEMA_VERSION: u32 = 1;` `pub fn app_data_dir() -> Result<PathBuf, StoreError>` (`BaseDirs::data_local_dir()/FitGal-DL`); `pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()>` (blocking std I/O); `pub fn encode_state(games: &[Game]) -> Result<Vec<u8>, StoreError>`; `pub fn load_state(dir: &Path) -> Result<Vec<Game>, StoreError>` (applies corrupt-aside, newer-schema refusal, FR-23 and C8 recovery, `.part` length as `bytes_done`); `pub struct Settings { pub max_concurrent: usize }` with `Default` (3), `load_settings(dir) -> Result<Settings, StoreError>`, `save_settings(dir, &Settings) -> Result<(), StoreError>`.
- `StoreError`: `Io(std::io::Error)`, `Json(serde_json::Error)`, `NewerSchema { found: u32 }`, `NoAppDataDir`.

- [ ] Write tests (each in a `tempfile` dir): `write_atomic_replaces_old_content`, `write_atomic_ignores_a_stale_tmp_file`, `state_round_trips`, `active_status_is_saved_as_paused`, `unknown_fields_are_ignored`, `newer_schema_is_refused_and_file_kept`, `corrupt_state_is_moved_aside_and_queue_starts_empty`, `missing_state_gives_empty_queue`, `final_file_with_matching_size_and_no_part_loads_as_done`, `part_length_becomes_bytes_done_on_load`, `unparseable_link_loads_as_failed`, `settings_default_to_three_and_clamp_to_one_through_eight`, `stored_json_has_no_direct_url_fields` (assert serialized text contains only the page link).
- [ ] Run; fail. Implement with separate `StoredState`/`StoredGame`/`StoredFile`/`StoredStatus` (`#[serde(tag = "status", rename_all = "snake_case")]`). Unix: `File::open(dir)?.sync_all()` after rename, under `#[cfg(unix)]`.
- [ ] Run; PASS. Commit `feat(store): atomic JSON state and settings files`.

### Task 4: Resolver worker

**Review:** per-task — concurrency

**Files:** Create `src/queue/worker.rs`.

**Interfaces:**
- Consumes: Task 1 `set_waiting_signal`, `WorkerGone`; Task 2 `FileId`.
- Produces: `pub enum WorkerEvent { Waiting(Option<FileId>) }`; `pub fn spawn_resolver_worker<R: LinkResolver + Send + 'static>(resolver: R, events: mpsc::UnboundedSender<WorkerEvent>) -> ResolverClient` where `ResolverClient` is `Clone` and has `fn handle(&self, file: FileId, cancel: CancellationToken) -> ResolverHandle`; `ResolverHandle: LinkResolver + Send`. Dropping every `ResolverClient` and handle ends the worker, which returns the resolver via a `JoinHandle<R>` (`ResolverClient::shutdown(self) -> R` is not needed; `spawn_resolver_worker` returns `(ResolverClient, JoinHandle<R>)` so the CLI can `close()` the browser).

- [ ] Tests with a fake resolver (scripted delays, a "waiting" mode toggling the signal): `resolutions_run_one_at_a_time` (max in-flight counter == 1 with 3 concurrent handles), `cancelling_a_waiting_request_frees_the_worker_for_the_next`, `already_cancelled_requests_are_skipped`, `waiting_signal_is_reported_with_the_file_id_then_cleared`, `handle_returns_worker_gone_after_the_worker_stops`.
- [ ] Run; fail. Implement the loop: `while let Some(req) = rx.recv().await`, skip if `req.cancel.is_cancelled()` or `req.reply.is_closed()`, set "current file", `select!` resolve vs `req.cancel.cancelled()`; a separate branch of the same `select!` forwards `watch` changes as `WorkerEvent::Waiting(current)` / `Waiting(None)`.
- [ ] Run; PASS. Commit `feat(queue): resolver worker shares one browser between downloads`.

### Task 5: Queue manager

**Review:** per-task — concurrency

**Files:** Create `src/queue/manager.rs`; add `Command`, `Target`, `QueueEvent`, `GameView`, `FileView`, `FileProgress`, `QueueSnapshot`, `AddError`, `QueueError`, `QueueHandle`, `QueueConfig` in `queue/mod.rs` (or `queue/api.rs` if `mod.rs` passes ~300 lines).

**Interfaces:**
- Consumes: Tasks 1–4.
- Produces: `pub struct QueueConfig<F> { pub state_dir: PathBuf, pub fetcher: F, pub retry: RetryPolicy, pub resolver: ResolverClient, pub worker_events: mpsc::UnboundedReceiver<WorkerEvent> }`; `pub async fn spawn_queue<F: HttpFetcher + Clone + Send + Sync + 'static>(config: QueueConfig<F>) -> Result<QueueHandle, StoreError>` (loads state and settings first); `QueueHandle` methods: `add_game(name, folder, links) -> Result<GameId, QueueError>` (`QueueError::Add(AddError)` / `Stopped`), `start(Target)`, `pause(Target)`, `retry(Target)`, `redownload(Target)`, `remove(Target, delete_files: bool)`, `set_max_concurrent(usize)`, `snapshot() -> Result<QueueSnapshot, QueueError>`, `shutdown() -> Result<(), QueueError>`, `subscribe() -> broadcast::Receiver<QueueEvent>`.

- [ ] Tests (fake fetcher that serves N bytes of a fixed total or hangs; fake resolver; `tempfile` state dir): every manager test listed in the spec's Tests section, plus `pause_arriving_after_done_keeps_done` and `double_redownload_restarts_once`.
- [ ] Run; fail. Implement per spec "The manager loop", "Download tasks" (C8 adoption), "Handling TaskFinished". Save via `spawn_blocking(move || write_atomic(..))`; mark not dirty only on success. Shutdown: `Pause(All)`, wait until `running` is empty, save, reply, return.
- [ ] Run full crate suite; PASS. Commit `feat(queue): queue manager task with slots, actions and debounced saves`.

### Task 6: CLI example and requirements touch-ups

**Files:** Create `examples/queue.rs`; modify `docs/requirements/2026-11-21-fitgal-dl-requirements.md` (FR-22: location + active states saved as paused; §4: note that `Phase` drives the active states; FR-21: new games start paused).

- [ ] Implement the CLI per the spec (args parsed by hand from `std::env::args`, like `fetch.rs`). `cargo build --example queue` and `cargo clippy --all-targets -- -D warnings` clean.
- [ ] Commit `feat(examples): queue CLI; docs: requirements follow the queue spec`.

### Task 7: Guide

Not committed (gitignored). Update `guide.html` per the guide rules: §1 architecture diagram gains the manager/worker; §2 map gains every new file; §3 gains the `examples/queue.rs` entry point and step-into walkthroughs, with Mermaid `stateDiagram-v2` for `FileStatus` and a `sequenceDiagram` for command → task → `TaskFinished`; §4 adds `uuid`; §5 adds a persistence/queue prior-art row; §6 decision log and §7 changelog lines.
