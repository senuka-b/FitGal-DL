# UI: library and console focus — design

Status: draft for approval · Date: 2026-11-24 · Branch: `feature/ui-library`

## Intent

The app shell works end to end, but its window is a plain debug page (`src/App.svelte`). This slice replaces it with the real Phase 1 interface, built on the locked "A + B" layout (requirements §8): a game library on the left and a console-style focus panel for the selected game on the right. The owner wants it **pretty, modern and game-like, with no AI-slop look**, and the view must be **clear and detailed, with colour**: each game looks like its own title screen, and every file's state can be read at a glance.

## Goals

- Replace the debug page with the A + B interface: library sidebar, header, focus panel, file list, paste dialog, remove confirmation, settings view, and the "waiting for you" state.
- Every Phase 1 action reachable from the UI (FR-21): per file (start, pause, retry, redownload, remove, copy error), per game (the same plus open folder), global (pause all, resume all).
- The colour model below: one colour per game plus a fixed set of status colours.
- Keyboard shortcuts, motion and accessibility as in requirements §8.
- Import links from a text file (FR-5).
- Bundled fonts, plain CSS tokens, tabular numbers, no UI kit. `src/lib/api.ts` stays the **only** module that imports `@tauri-apps/*` (resolution 6).

## Non-goals

- Real cover art, a cover-art API, or extracting colour from images (a later slice; see "Game colour").
- Extraction, install, launch (later phases).
- Any change to `fitgal-core` or the Rust command set. If the UI needs data the commands do not give, stop and raise it as a spec change.
- Light theme, custom window decorations, translations.

## Anti-goals

- AI-slop tells: purple or blue-violet gradients, glassmorphism or blur panels, eyebrow labels over headings, emoji icons, generic rounded cards with drop shadows, decorative gradients other than the cover fade and the one radial glow.
- Colour as the only signal. Every status keeps its word next to its dot or bar (WCAG 1.4.1).
- A second IPC path. Components never import `@tauri-apps/*` directly.
- A game colour that reads as a status: a red game must not look "failed", an amber game must not look "waiting for you".

## Decisions (owner)

| # | Decision |
|---|---|
| U1 | Layout is the locked A + B mockup (`.superpowers/brainstorm/`, `look-ab.html`). |
| U2 | **Colour model = "B + C"**. Each game has its own colour, used for **identity** on large surfaces: generated cover, cover fade behind the title, background radial glow, sidebar selection stripe, primary button. A fixed set of **status colours** marks state on small marks: file dots, file bars, status words, counts. This replaces the "one teal accent" rule of requirements §8; §8 is updated in the same commit as this spec. |
| U3 | **The game colour will come from the game's cover image.** That happens later, either through a public cover API or by computing it ourselves from a downloaded cover. In this slice the colour comes from the game's name, behind one function, so only that function changes later. |
| U4 | **The big progress bar is split by status**, and its **done** part is drawn in the **game's colour**. Its other parts (downloading, resolving, failed, …) use their status colours. |
| U5 | **File rows always use status colours**: a done `.rar` is green, whatever the game's colour. |
| U6 | More detail than the original mockup: a stats strip (speed, time left, files done, bytes done of total), a status dot and word on every file, and per-file actions on each row. |

Mockups the owner chose from: `.superpowers/brainstorm/635321-1795500523/content/color-directions.html` (B and C) and `bc-split.html` (Y, with U4's change to the done part). They are gitignored, so the values needed are copied below.

## Colour

### Status colours (fixed tokens)

| Token | Hex | Used for |
|---|---|---|
| `--st-downloading` | `#7fd6c2` | `Downloading`, `Verifying` |
| `--st-resolving` | `#b99cf0` | `Resolving`, `Retrying` (word says "retrying, attempt n") |
| `--st-queued` | `#6f8fd8` | `Queued` |
| `--st-paused` | `#8a9299` | `Paused` |
| `--st-done` | `#8fcf7a` | `Done` |
| `--st-waiting` | `#e0a84a` | `WaitingForUser` only |
| `--st-failed` | `#e06a6a` | `Failed(_)` only |

Text versions may be lightened for contrast (mockup: `#c4adf3`, `#8fa8e0`, `#9fd98b`, `#ef8080`). Each must reach WCAG AA (4.5:1) on its background; the builder adjusts lightness, not hue, where one fails.

Surfaces: background `#0a0c0d`, sidebar `#07080a`, selected row `#12171a`, rules `#171a1f`/`#182022`, body text `#e8e6e1`, muted text `#6d737c`–`#9fb0ad`.

### Game colour

- `gameAccent(game)` in `src/lib/color.ts` returns the game's colour. It is the **only** place that decides it.
- This slice: hash the game **name** (stable string hash, e.g. FNV-1a) to a hue; fixed lightness and chroma (OKLCH, for example `L 0.74, C 0.12`, emitted as an sRGB hex) so every game colour has the same visual weight and readable dark text on the primary button.
- Excluded hues (my call, tunable): the hue bands of `--st-failed` and `--st-waiting`, about ±15° around each in OKLCH hue. A hash that lands in a band is shifted to the band's nearest edge. Orange, as in the mockup, stays allowed.
- Later: the same function picks the main colour of the cover image, with the same lightness/chroma normalisation and the same excluded bands. Name hashing stays as the fallback when there is no cover.
- The generated cover (requirements §8, Phase 1) is a pattern seeded by the name in two tones of the game colour: stripe angle, width and tone from the hash. It is shown as the sidebar tile and, faded, behind the title.

### Where each colour goes

| Element | Colour |
|---|---|
| Sidebar tile, cover fade, radial glow, selection stripe, primary button | game colour |
| Big progress bar | segments in file order of state: **done = game colour**, then downloading, resolving/retrying, waiting, failed in status colours; unfilled track for the rest |
| Sidebar 2px bar | same segmentation as the big bar (my call, so the sidebar matches the panel) |
| Sidebar status line | status colour of the game status (`GameStatus`) |
| File dot, file bar, file status word | status colour of the file |
| File-count summary ("9 done · 3 active · 1 queued · 1 failed") | each count in its status colour |
| Focus ring | a light neutral (`#d8efe9`, 2px), the same on every game, so it never disappears on a game colour (my call) |

Border and outline colours (game-colour edges on controls and frames, status-colour edges on rows and tiles) are added by [`2026-11-26-ui-polish.md`](2026-11-26-ui-polish.md) §1, which holds the edge table.

## Screens

### Library sidebar

Brand row ("FITGAL", game count), then one entry per game in queue order: tile (36×46), name, status line, 2px bar. Status line by game status: active → `62% · 27 min`; waiting → `waiting for you` (amber, entry tinted amber); failed → `n failed`; paused → `paused · 62%`; done → `done · 18.4 GB`; queued → `queued`. The selected entry has the selection stripe. A dashed "+ Paste links" button with the `Ctrl V` hint sits at the bottom. Empty library: the sidebar shows only the brand and the button; the main area shows one line and the same button.

Phase 3 note: once a game is extracted, the sidebar status line and the focus panel also follow the library state (`ready to install`, `installing`, `installed`, `playing`; an install panel under the extraction line). See `docs/specs/2026-11-26-library-install.md` section 7.

### Header (top right of main)

Global speed (sum of every file's current speed) and active count, Pause all / Resume all, Settings.

### Focus panel (selected game)

- Game folder path (muted), title in the condensed display face, uppercase, about 56–60px, over the faded cover.
- Stats strip: speed, time left, files done / total, bytes done / total (each a big tabular number with a small label). Unknown values show `—`.
- Big bar (about 10px, U4) with a caption line (states present, percent).
- Buttons: primary **PAUSE** or **RESUME** (PAUSE when any file is active or queued, otherwise RESUME = `start(game)`; hidden when every file is done), **OPEN FOLDER**, **REMOVE**.
- **Waiting for you** (game status `WaitingForUser`): one sentence ("The browser needs a click to get the next file.") and a **SHOW BROWSER** button, in amber. The OS notification already exists (app shell).
- A game with zero files (possible in existing state): the panel says so and offers only REMOVE.

### File list

Header "FILES" and the coloured count summary. One row per file in queue order: dot, filename, thin bar, status word (with percent and speed while downloading, `retrying, attempt 2`, `failed · network`, …), and row actions. **Row actions appear on hover and on keyboard focus** (my call, the owner did not object to the mockup): the actions valid for the file's state (start / pause / retry / redownload / remove; **COPY ERROR** when `last_error` is set). The list scrolls inside the panel.

### Paste dialog

Opens from the "+ Paste links" button or `Ctrl V` outside a text field. Textarea (paste text or HTML) and an **Import .txt** button (FR-5: a hidden `<input type="file" accept=".txt,text/plain">` read with `FileReader` in the webview, then the same `parse_links`; no new plugin). Parse runs on paste and on a short debounce while typing. Rows: accepted (filename, status colour done-green tick) and rejected (raw link, reason word, message, failed colour). Editable **Name** (from `suggested_name`) and **Folder** (from `suggested_folder`, with Pick… via the dialog plugin). **Add** is disabled with no accepted rows; it sends the accepted rows' `raw` (unchanged contract) and selects the new game. `Escape` closes.

### Remove confirmation

For a game or a file: "Remove <name>?" with an **Also delete downloaded files** checkbox (FR-19), Cancel / Remove.

### Settings view

Replaces the main area (not a modal); the sidebar stays. The six settings of requirements §5.5 with their ranges, each with one line saying when it applies (wording from the debug page). Save returns the clamped values and shows them; an `invalid_setting` error shows at the top of the view (resolution 5). The settings are later grouped into sections, each with an "applies when" note and a save-state line; see [`2026-11-26-ui-polish.md`](2026-11-26-ui-polish.md) §2.

### Errors

A command failure shows a dismissible strip in the failed colour at the top of main with the `AppError` message (the `kind` stays out of the visible text). Not a modal.

## Keyboard (requirements §8)

`Ctrl V` paste dialog (outside text fields), `Space` pause/resume the selected game, `R` retry the selected game's failed files, `Delete` remove confirmation, `↑/↓` move through the sidebar, `Escape` closes a dialog or settings. Shortcuts are ignored while focus is in a text field.

## Motion and accessibility

Motion may run up to 300 ms and should feel like a game launcher: the focus panel slides in on a game switch, the selected entry glows, bars change width smoothly, a finished file or extraction flashes once, and list entries fade up in a short stagger. One ambient sheen loop is allowed, on the bars of active (downloading or extracting) segments only; it is a loop, not a state change, so the 300 ms cap does not apply to it. All of it is CSS, and all of it is off under `prefers-reduced-motion` (state changes stay instant and readable). The exact effects and timings are in [`2026-11-26-ui-polish.md`](2026-11-26-ui-polish.md) §3. WCAG AA contrast for text; visible focus ring on every control; dialogs trap focus and return it on close; buttons are `<button>`, the sidebar is a list with `aria-current` on the selected game.

## Type

Rajdhani (600, 700) for the title, stats numbers and buttons; Inter (400, 500, 600) for body. WOFF2 files and their OFL licence texts under `src/assets/fonts/`, loaded by `@font-face`, no CDN. `font-variant-numeric: tabular-nums` on every figure.

## Frontend structure

- `src/lib/api.ts`: the only IPC module; gains the `listen` and folder-picker wrappers (resolution 6), and `describeError` gains a message-only variant for the error strip.
- `src/lib/queue.svelte.ts`: the queue state (games, waiting file, speeds and seconds left per file) and the event logic moved out of `App.svelte` unchanged in behaviour: listen first, then snapshot; buffer events during a snapshot and replay them in order; `queue-resync` refetches.
- Pure modules with unit tests: `status.ts` (game status from files, status → token and word, count summary, bar segments), `format.ts` (bytes, speed, duration, percent), `color.ts` (`gameAccent`, cover pattern parameters).
- Components under `src/lib/components/` (sidebar, header, focus panel, file list/row, paste dialog, remove dialog, settings view, error strip); `App.svelte` composes them and owns keyboard handling and the selected game.
- `src/styles/tokens.css` (colours, spacing, type) and `src/styles/fonts.css`; component styles are scoped `<style>` blocks using the tokens.

## Crates and packages

- **`vitest`** (dev dependency): unit tests for the pure TypeScript modules, so this slice can be built test-first. Justified in the guide's crates section. No runtime dependency is added.
- Fonts are assets, not packages.
- If `navigator.clipboard.writeText` is blocked in the webview for COPY ERROR, add `tauri-plugin-clipboard-manager` (Rust + JS, capability limited to write text) and justify it in the guide; otherwise add nothing.

## Testing

- Unit (`vitest`, `pnpm test`): game status precedence matches `game_status` in the core; bar segments (done in game colour first, then the active states, order and widths, unknown totals); status words for every `FileStatus` and `FailReason`; count summary; formatting edge cases (0, unknown total, very large, under 1 s); `gameAccent` is deterministic, never in an excluded band, and spreads different names; event replay order around a snapshot.
- `pnpm check` 0 errors, 0 warnings; `cargo` checks stay clean (no Rust changes expected).
- Manual in `LD_LIBRARY_PATH=/tmp/jxl pnpm tauri dev`: empty library; paste a mixed batch (rows, reasons, name, Add selects the game); import a `.txt`; pause/resume/redownload a game and a file; remove with and without deleting files; settings save and an `invalid_setting` error; every shortcut; reduced motion. **Network budget: at most 100 MB per session**; the two test links in `.superpowers/sdd/app-shell/test-links.txt` total about 7.2 MB. Driving the owner's desktop with synthetic input needs the owner's go-ahead each session.
- The **impeccable** skill (critique and audit) on the finished UI before each UI commit; fix what it finds.

## Left to the builder

Exact spacing and sizes, the hash function, the exact OKLCH lightness/chroma and band widths, component boundaries, wording of messages, the debounce delay, how `Ctrl V` gets the clipboard into the dialog (open and focus the textarea before the paste lands, or `navigator.clipboard.readText` if the webview allows it).

## Builder-check resolutions (my calls unless marked)

1. **Bar segments.** Each file gets an equal share of the bar (1/N): totals are unknown until a file resolves, and FitGirl parts are near-equal in size. Within its share, a file's filled part is `1` when `Done`, else `bytes_done / bytes_total` (0 when the total is unknown). The filled part is coloured by the file's status: `Done` in the **game colour**, `Downloading`/`Verifying` teal, `Resolving`/`Retrying` violet, `WaitingForUser` amber, `Paused` grey (its kept partial bytes), `Failed` red (its partial bytes; a failed file with 0 bytes gets a minimum 2px mark so a failure is never invisible). `Queued` adds nothing. Segments are drawn grouped by status in the order done, downloading, resolving, waiting, paused, failed. The percent label uses bytes when every total is known, else the same file-share figure. The sidebar bar uses the same function.
2. **Time left and active count.** Game time left = remaining bytes (needs every total known) ÷ sum of the current speeds of its files; otherwise `—`. Game speed = sum of its files' speeds. The header shows the sum over all games and the number of **files** in an active state (`Resolving`, `WaitingForUser`, `Downloading`, `Verifying`, `Retrying`).
3. **Derived game values.** The UI recomputes game status, `bytes_done` and `bytes_total` from the files on every change and ignores the snapshot's game-level values (events only carry files). Precedence matches the core's `game_status` (WaitingForUser > Active > Retrying > Failed > Paused > Queued > Done; zero files = Done). Sidebar line for `Retrying`: `retrying · 62%`. When some files failed but the game is still active, the line shows the active text plus `· n failed` in the failed colour.
4. **Action matrix.**

   | File status | Row actions |
   |---|---|
   | `Queued`, `Resolving`, `WaitingForUser`, `Downloading`, `Verifying`, `Retrying` | pause, remove |
   | `Paused` | start, redownload, remove |
   | `Failed` | retry, redownload, remove, copy error |
   | `Done` | redownload, remove |

   COPY ERROR shows whenever `last_error` is set. Game primary button: any file active or queued → **PAUSE** (`pause(game)`); else any paused → **RESUME** (`start(game)`, which also retries the failed ones); else any failed → **RETRY** (`retry(game)`); all done → no primary button. The header shows **Pause all** and **Resume all** as two buttons, not a toggle.
5. **Settings errors.** `invalid_setting` carries no field name, so its message shows once at the top of the settings view (no Rust change). Ranges shown: concurrent downloads 1–8, wait time 1–120 s.
6. **IPC wrappers.** `api.ts` gains `onQueueEvent`, `onQueueResync` (wrapping `listen`) and `pickFolder` (wrapping the dialog plugin's `open`). The rule becomes: **`src/lib/api.ts` is the only module that imports `@tauri-apps/*`.**
7. **Adding starts the game** (answered by the app-shell spec: `add_game` runs `start(game)` as the FR-11 preflight). The UI shows the new game as running.
8. **Selecting a new game.** After `add_game` resolves, its id becomes the pending selection; it is selected as soon as it is in the game list (the `GameAdded` event can land before or after the reply).
9. **`Space`.** Handled only when focus is on the page body or a sidebar entry, so a focused button keeps its native `Space`. The other shortcuts are ignored in any text field.
10. **Per-file open folder (FR-21).** A file's folder is its game's folder, so OPEN FOLDER on the game covers it; no per-file button.
