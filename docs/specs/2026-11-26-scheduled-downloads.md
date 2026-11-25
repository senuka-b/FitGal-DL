# B4: Scheduled downloads

Status: approved (overnight run, owner pre-approval) · Date: 2026-11-26 · Requirements: §11.1 B4

## 1. Intent

The user sets a daily time window, for example 00:00 to 05:00. Games the user marks as *scheduled* start by themselves when the window opens and pause by themselves when it closes, so the app can be left running unattended. Games not marked scheduled behave exactly as today. A scheduled file outside the window shows its own status, **waiting for schedule**, distinct from paused and queued.

## 2. Decisions the requirements left to this spec

| Question | Decision | Why |
|---|---|---|
| Per game or per file? | **Per game.** | The add flow and the focus panel are per game; one switch per game is what a user means by "this one overnight". Per-file scheduling would need a per-file UI nobody asked for. |
| One window or several? | **One window**, with a set of weekdays. | Covers "00:00–05:00" and "weeknights only". Several windows per day are rare; the data can grow into a list later without changing the status model. |
| Days of the week | A set of seven toggles, all on by default. A window belongs to the day it **starts** on. | Friday 22:00–05:00 on a Friday-only schedule runs Friday 22:00 to Saturday 05:00. |
| Window crossing midnight | Supported: `start > end` means "from start until end next morning". | The common overnight case. |
| `start == end`, or no day selected | The window is **empty (never open)**. The settings screen says so and the schedule never starts anything. | An accidental full-day window must not start downloads surprisingly; the user can see and fix it. |
| App starts inside the window | Files of scheduled games that were running or waiting when the app closed **start by themselves** once the app is up and the window is open. | The point of the feature is unattended use. This is a deliberate, opt-in exception to FR-23 (nothing starts by itself after a restart); unscheduled games still come back `Paused`. |
| App starts outside the window | Those files come back as `WaitingForSchedule` and wait. | Same rule, window closed. |
| Sleep and wake, clock changes | The queue **re-reads the wall clock** about four times a second and acts on what it sees, with no timers set to a future instant. After wake it corrects itself within a moment. | Timers across suspend are unreliable; reading the clock is self-healing. |
| Time zone and DST | The window is in **local wall-clock time** (weekday plus minutes since midnight). No durations are computed. A skipped hour (spring forward) simply moves the boundary; a repeated hour (fall back) keeps the window open both times. | Matches what the user typed; no DST-specific code. |
| Where the choice is made | The add dialog gets a switch **Only download in the schedule window** (applies to every game added from that dialog). The game's focus panel has the same switch, so it can be changed later. | Fits the existing add flow and focus panel (B3's review screen is per file, so it is not the place). |
| Schedule switched off globally | Scheduled games keep their flag but the window no longer gates them: files that were `WaitingForSchedule` become `Paused` (nothing starts by surprise); files the user starts run normally. | Conservative: switching a feature off never starts downloads. |
| A game's switch turned off | Its `WaitingForSchedule` files become `Queued` (they start now). | The user chose "immediate" for that game. |
| User pauses a waiting file | It becomes `Paused` and will not resume by itself; **Resume** puts it back to waiting or running as the window says. | A user pause always wins. |

## 3. Goals and non-goals

**Goals:** a window setting (on/off, from, to, weekdays) in Settings; a per-game scheduled flag, set when adding and from the focus panel; automatic start at open and automatic pause at close (running files stop, keep their `.part`, and go to `WaitingForSchedule`); a distinct status with its own colour; time logic that is pure and tested with an injected clock.

**Non-goals:** several windows; bandwidth limits; per-file scheduling; shutting the computer down afterwards; a "start now" override on a waiting file (turn the game's switch off instead).

## 4. Design

### 4.1 Core (`crates/fitgal-core`)
- New module `window.rs`: `Schedule { enabled, start_minute, end_minute, days: [bool; 7] }` (minutes since local midnight 0..=1439, `days[0]` = Monday); `WallTime { weekday: u8 /* 0 = Monday */, minute: u16 }`; `Schedule::is_open(&self, now: WallTime) -> bool` (pure, ignores `enabled`); `Schedule::clamped()`; trait `Clock { fn now(&self) -> WallTime }` and `SystemClock` (local time through `chrono`, `default-features = false, features = ["clock"]`, the only new crate: `std` has no local time zone).
- `Settings` gains `schedule: Schedule` (serde default: disabled, 00:00 to 05:00, all days). `Settings::clamped` clamps it. No schema bump: the settings file is lenient and a missing field takes the default.
- `FileStatus::WaitingForSchedule`, `GameStatus::WaitingForSchedule` (precedence: waiting for user, active, retrying, failed, **waiting for schedule**, paused, queued, done). `Game.scheduled: bool`, `GameView.scheduled`.
- State machine (`state.rs`): `WindowClosed` (Queued or active to WaitingForSchedule), `WindowOpened` (WaitingForSchedule to Queued), `Paused` also applies to WaitingForSchedule. `status_after_restart(status, scheduled)`: active, Queued and WaitingForSchedule become `WaitingForSchedule` in a scheduled game and `Paused` otherwise.
- Persistence: `scheduled` saved per game (`#[serde(default, skip_serializing_if = "is_false")]`, so older files load as unscheduled); new stored status `waiting_for_schedule`. No `schema_version` bump (purely additive, lenient loading).
- Manager: `QueueConfig` gains `schedule: Schedule` and `clock: Arc<dyn Clock + Send + Sync>`. Commands `SetSchedule(Schedule)` and `SetGameScheduled { game, scheduled }` (handle methods `set_schedule`, `set_game_scheduled`). `StopIntent::Defer` (strength between Requeue and Pause) ends a running file as `WaitingForSchedule`. A sweep `apply_schedule()` runs in every loop iteration before `schedule()` and is the single place the rules live:
  - unscheduled game: `WaitingForSchedule` files to `Queued`;
  - scheduled game, schedule disabled: `WaitingForSchedule` files to `Paused`;
  - scheduled game, schedule enabled, window open: `WaitingForSchedule` to `Queued`;
  - scheduled game, schedule enabled, window closed: `Queued` to `WaitingForSchedule`; active files without a stop intent get `StopIntent::Defer`.
  The sweep does nothing while shutting down. `GameChanged` is emitted when `scheduled` changes.
- Shutdown: unscheduled games are paused as before. In a scheduled game a running file is stopped with `StopIntent::Defer`, and a queued file is moved to `WaitingForSchedule` (a waiting file stays so); all are saved as `waiting_for_schedule`, so a restart inside the window starts them by itself. A file the user paused stays `Paused`. Pausing everything instead would turn every scheduled file `Paused` on each quit and defeat the restart rule above.

### 4.2 App shell (`src-tauri`)
- `add_game` takes `scheduled: bool`; after adding it calls `set_game_scheduled` then `start` (ordered channel, so the first start already knows).
- A new command `set_game_scheduled(game_id, scheduled)`, with its permission file like the others.
- `apply_change` in `settings.rs` sends `queue.set_schedule` when the schedule changed; startup passes the loaded schedule and `SystemClock` to `spawn_queue`.

### 4.3 UI (`src`)
- Palette: **`waiting for schedule` is a seventh status colour**, orchid `#d58bc0` (fill and text), hue about 317 degrees: away from amber (38), red (0), violet (265) and the blues and greens. Token `--st-scheduled` / `--st-scheduled-text`. Contrast on `--bg` about 7.7:1.
- Words: file `waiting for schedule`, with `· opens 00:00` when the window is closed and enabled; sidebar line the same; game status word `waiting for schedule`. Count group `waiting for schedule` after active, before queued.
- Settings: a **Download window** section: `Use a download window` checkbox, `From` and `To` time inputs, seven weekday toggle buttons (`aria-pressed`), and a one-line summary ("Runs 00:00 to 05:00, every day." or "... until 05:00 the next morning." or "Never opens: pick different times." for an empty window). Saved with the rest of the settings.
- Add dialog: a checkbox **Only download in the schedule window**, disabled with a hint ("Turn on the download window in Settings first") when the window is off. With several games it applies to all.
- Focus panel: a toggle button `SCHEDULED` / `NOT SCHEDULED` showing the window ("00:00–05:00") beside PAUSE / OPEN FOLDER / REMOVE; disabled with the same hint while the window setting is off and the game is not scheduled.
- `fileActions`, `primaryAction`: a waiting file offers Pause only; the game's primary button for a waiting game is Pause.

## 5. Edge cases
- Window closes while a file is verifying: `Verifying` is not interrupted by stop (it finishes then its task ends as done); only files still downloading stop. (Same as how the limit-lowering rule treats verifying files.)
- Window closes while the resolver waits for a click: the click request is cancelled with the file's task, as for a pause.
- Two stops arrive (user pause and window close): the stronger intent wins; Pause beats Defer.
- User removes a waiting game: as today.
- Redownload of a scheduled file outside the window: reset to `Queued`, then the sweep moves it to waiting.
- Zero files or all done: no change.

## 6. Testing
- `window.rs`: `is_open` for a same-day window, a midnight-crossing window on both sides of midnight, the day-of-start rule (Friday-only overnight is open Saturday 02:00, closed Friday 02:00), `start == end` and no days (never open), boundary minutes (start inclusive, end exclusive), `clamped`.
- Manager (integration tests run in real time with a fake `Clock`, not paused tokio time): window opens starts a waiting file; window closes stops a running file with its `.part` kept and status waiting; app start inside and outside the window; user pause wins; toggling a game's flag both ways; schedule disabled; unscheduled games unaffected; shutdown saving scheduled files as waiting and unscheduled ones as paused; redownload of a scheduled file outside the window.
- Store: `scheduled` round trip, old file without it, `waiting_for_schedule` status round trip and restart mapping.
- Frontend unit tests: status text, colour key, game status, actions, count summary, time and summary text helpers.
- Live: the real app with a window a minute or two long and tiny files (total under 100 MB).
