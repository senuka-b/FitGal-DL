# UI: library and console focus Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the debug page with the Phase 1 "A + B" interface: library sidebar, header, console-style focus panel, file list, paste/remove dialogs, settings view, keyboard shortcuts, per-game and status colours.

**Architecture:** Pure TypeScript modules (`format`, `color`, `status`, `selection`, `keys`) hold every rule and are unit-tested with vitest. `queue.svelte.ts` holds the reactive queue state and the event/snapshot logic moved out of `App.svelte`, with its IPC injected so it is testable. Svelte 5 components under `src/lib/components/` only render and call `api.ts`; `App.svelte` composes them and owns selection, dialogs and keyboard.

**Tech Stack:** Svelte 5 (runes) + TypeScript strict, Vite 7, vitest (new dev dependency), Tauri 2 JS API (`@tauri-apps/api`, `@tauri-apps/plugin-dialog`), plain CSS tokens, Rajdhani + Inter WOFF2.

**Spec:** `docs/specs/2026-11-24-ui-library.md` (read "Builder-check resolutions" 1–10). Also requirements §5 (FR-1…FR-24) and §8.

## Global Constraints

- Branch `feature/ui-library` only. Never merge into `develop`; the owner decides.
- `src/lib/api.ts` is the **only** module that imports `@tauri-apps/*`.
- No change to `crates/fitgal-core` or to the Rust command set. The one allowed Rust-side change is the conditional clipboard plugin in Task 11. Anything else the UI needs from Rust: stop and raise a spec change.
- `pnpm check` 0 errors, 0 warnings; `pnpm test` green. Rust checks (`cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`) stay clean.
- Strict TS, Svelte 5 runes only (`$state`, `$derived`, `$effect`, `$props`), no UI kit, no CSS framework. Component styles are scoped `<style>` blocks that use tokens from `src/styles/tokens.css`.
- Every TS module starts with a comment saying what it is for; every export has a `/** */` doc. Small functions, explicit types where they help a Rust learner read the code, no clever generics.
- Tests live next to the module (`src/lib/<module>.test.ts`), import `describe/it/expect` from `vitest` explicitly, and are named for the behaviour (`it("shows unknown totals as a dash")`).
- Status colours (fixed): `--st-downloading #7fd6c2`, `--st-resolving #b99cf0`, `--st-queued #6f8fd8`, `--st-paused #8a9299`, `--st-done #8fcf7a`, `--st-waiting #e0a84a`, `--st-failed #e06a6a`. Text variants may be lightened (mockup: `#c4adf3`, `#8fa8e0`, `#9fd98b`, `#ef8080`). Every text colour reaches 4.5:1 on its background; fix by lightness, never hue.
- Surfaces: background `#0a0c0d`, sidebar `#07080a`, selected row `#12171a`, rules `#171a1f`/`#182022`, body text `#e8e6e1`, muted text in `#6d737c`–`#9fb0ad` (only values that pass 4.5:1). Focus ring `#d8efe9`, 2px, on every control.
- Anti-goals: no purple/blue-violet gradients, no glass/blur, no eyebrow labels, no emoji icons, no generic rounded cards with drop shadows, no gradients except the cover fade and one radial glow. Every status keeps its word next to its colour.
- Motion ≤150 ms, functional only (bar widths, row action fade, dialog open); none under `prefers-reduced-motion`.
  - Superseded: the motion rule is now up to 300 ms with game-feel motion, see `docs/specs/2026-11-26-ui-polish.md` §3 and §4.
- `font-variant-numeric: tabular-nums` on every figure.
- Network: font download once (< 2 MB) in Task 5; manual checks ≤ 100 MB per session using only `.superpowers/sdd/app-shell/test-links.txt`.
- Never name the private reference anywhere tracked. Never commit `CLAUDE.md`, `AGENTS.md`, `.claude/`, `.trail/`, `.superpowers/`, `.mcp.json`, `graphify-out/`, `guide.html`, `guide-assets/`. Commit by explicit path (`git add <paths>`), never `git add -A`/`.`.
- UI tasks (6–9) run the impeccable skill's `detect` on their changed `.svelte`/`.css` files before committing and fix what it reports; Task 10 runs the full critique + audit on the finished UI.

## Review Focus

1. **The selected game disappears** (REMOVE, or a `GameRemoved` from elsewhere). Expect the game now at the same position to be selected (else the previous one, else the empty state), never a blank panel or a stale id. Test in Task 6 (`selection.test.ts`).
2. **Files whose size is not known yet** (nothing resolved). Expect `—` for time left and totals, a 0% bar, no `NaN`/`Infinity` anywhere. Tests in Task 1 (format guards) and Task 3 (`gamePercent`, `gameSecondsLeft`, `barSegments` with unknown totals).
3. **Real FitGirl names are long** ("Baldur's Gate 3 - Digital Deluxe Edition + 5 DLCs + Bonus Content", 60+ char `.partNN.rar` names). Expect the title to wrap to at most two lines, sidebar names and filenames to ellipsize with the full text in `title`, no horizontal scroll. Check in Task 10 with a long-name fixture in the preview harness.
4. **Add clicked twice / Enter held** in the paste dialog. Expect one game, not two. Task 6: Add is disabled while `addGame` is in flight; step 4 checks it in code review and Task 11 manually.
5. **Shortcuts in the wrong place**: `Ctrl V` in a settings field, `Space` on a focused button, `R` typed into the Name field, any key while a dialog is open. Expect native behaviour there and no queue command. Tests in Task 9 (`keys.test.ts`).

---

### Task 1: Test tooling and `format.ts`

**Files:**
- Modify: `package.json` (dev dep `vitest`, script `"test": "vitest run"`), `pnpm-lock.yaml`, `vite.config.ts`
- Create: `src/lib/format.ts`, `src/lib/format.test.ts`

**Interfaces:**
- Produces (`src/lib/format.ts`):
  - `export const DASH = "—";`
  - `formatBytes(bytes: number): string` — decimal units (1 KB = 1000 B), labels `B KB MB GB TB`; bytes are whole numbers; other units one decimal below 100, whole number from 100; a value that rounds to 1000 moves to the next unit; non-finite or negative → `DASH`.
  - `formatSpeed(bytesPerSecond: number): string` — `formatBytes(x) + "/s"`.
  - `formatDuration(seconds: number | null): string` — `null`/non-finite/negative → `DASH`; `< 1` → `"<1 s"`; `< 60` → `"45 s"`; `< 3600` → `"27 min"` (floor); `< 86400` → `"1 h 5 min"` (`"2 h"` when minutes are 0); else `"1 d 1 h"`.
  - `formatPercent(fraction: number): string` — floor to whole percent, clamp 0–100; non-finite → `DASH`.

- [ ] **Step 1: Add vitest.** `pnpm add -D vitest`; script `"test": "vitest run"`. In `vite.config.ts` switch to `defineConfig` from `vitest/config` with the function form `({ mode }) => ({ … })`: keep the existing settings, add `test: { include: ["src/**/*.test.ts"] }` and `resolve: mode === "test" ? { conditions: ["browser"] } : {}` (so `.svelte.ts` runes compile for the client runtime in tests). No `process` (tsconfig has no Node types).
- [ ] **Step 2: Write the failing tests** in `format.test.ts`:
  - `formatBytes`: `0 → "0 B"`, `999 → "999 B"`, `1000 → "1.0 KB"`, `1536 → "1.5 KB"`, `7_200_000 → "7.2 MB"`, `512_000_000 → "512 MB"`, `18_400_000_000 → "18.4 GB"`, `999_999 → "1.0 MB"`, `2.5e12 → "2.5 TB"`, `1e16 → "10000 TB"`, `NaN → "—"`, `-1 → "—"`.
  - `formatSpeed`: `0 → "0 B/s"`, `3_200_000 → "3.2 MB/s"`.
  - `formatDuration`: `null → "—"`, `Infinity → "—"`, `0 → "<1 s"`, `0.4 → "<1 s"`, `45 → "45 s"`, `60 → "1 min"`, `1620 → "27 min"`, `3900 → "1 h 5 min"`, `7200 → "2 h"`, `90000 → "1 d 1 h"`.
  - `formatPercent`: `0 → "0%"`, `0.623 → "62%"`, `0.999 → "99%"`, `1 → "100%"`, `1.2 → "100%"`, `NaN → "—"`.
- [ ] **Step 3: Run** `pnpm test` → FAIL (module missing).
- [ ] **Step 4: Implement** `format.ts` to the interface.
- [ ] **Step 5: Run** `pnpm test` → PASS; `pnpm check` → 0/0.
- [ ] **Step 6: Commit** `git add package.json pnpm-lock.yaml vite.config.ts src/lib/format.ts src/lib/format.test.ts` — `feat(ui): vitest and number formatting`.

---

### Task 2: `color.ts` — game colour and cover pattern

**Files:**
- Create: `src/lib/color.ts`, `src/lib/color.test.ts`

**Interfaces:**
- Consumes: vitest setup (Task 1).
- Produces:
  - `export interface Oklch { l: number; c: number; h: number }` (`h` in degrees 0–360).
  - `hexToOklch(hex: string): Oklch`, `oklchToHex(color: Oklch): string` (lowercase `#rrggbb`; out-of-gamut colours lower chroma until in sRGB, keeping hue).
  - `contrastRatio(a: string, b: string): number` (WCAG 2 relative luminance).
  - `fnv1a(text: string): number` — 32-bit FNV-1a over UTF-16 code units (`Math.imul`), unsigned.
  - `export const ACCENT_L = 0.74; export const ACCENT_C = 0.12; export const BAND_HALF_WIDTH = 15;`
  - `export const EXCLUDED_BANDS: { center: number; halfWidth: number }[]` — centres are `hexToOklch("#e06a6a").h` and `hexToOklch("#e0a84a").h`, half width `BAND_HALF_WIDTH`.
  - `accentHue(name: string): number` — `fnv1a(name) % 360`, moved to the nearest edge of a band it lands in.
  - `gameAccent(game: { name: string }): string` — `oklchToHex({ l: ACCENT_L, c: ACCENT_C, h: accentHue(game.name) })`. The **only** place that decides a game's colour (spec U3).
  - `export interface CoverPattern { angle: number; stripe: number; light: string; dark: string }` and `coverPattern(name: string): CoverPattern` — angle and stripe width from hash bits other than the hue's (`angle` an integer in ±[20, 70] degrees, `stripe` an integer 6–18 px), `light = gameAccent`, `dark` = same hue at `l 0.38, c 0.07`.

- [ ] **Step 1: Write the failing tests:**
  - `it("gives the same colour for the same name")`: `gameAccent({ name: "Elden Ring" })` twice equal, matches `/^#[0-9a-f]{6}$/`.
  - `it("never picks a hue inside a status band")`: for `Game 0`…`Game 1999`, `accentHue` is outside every band (`angular distance(h, center) >= halfWidth`).
  - `it("keeps the hue through the hex conversion")`: for 200 names, `hexToOklch(gameAccent(…)).h` within 2° of `accentHue(…)`.
  - `it("spreads different names around the wheel")`: `Game 0`…`Game 49` land in at least 8 of the 12 30° hue buckets.
  - `it("keeps dark button text readable")`: for 2000 names, `contrastRatio(gameAccent(…), "#0a0c0d") >= 4.5`.
  - `it("round-trips a known colour")`: `oklchToHex(hexToOklch("#7fd6c2")) === "#7fd6c2"`.
  - `it("seeds the cover pattern from the name")`: deterministic; `20 <= |angle| <= 70`; `6 <= stripe <= 18`; `light === gameAccent`.
  - `fnv1a("") === 0x811c9dc5`, `fnv1a("a") === 0xe40c292c`.
- [ ] **Step 2: Run** `pnpm vitest run src/lib/color.test.ts` → FAIL.
- [ ] **Step 3: Implement** `color.ts` (OKLab matrices from Björn Ottosson's reference; sRGB transfer function both ways).
- [ ] **Step 4: Run** → PASS; `pnpm check` 0/0.
- [ ] **Step 5: Commit** `src/lib/color.ts src/lib/color.test.ts` — `feat(ui): game colour from the name, cover pattern`.

---

### Task 3: `status.ts` — statuses, words, bars, actions

**Files:**
- Create: `src/lib/status.ts`, `src/lib/status.test.ts`

**Interfaces:**
- Consumes: `api.ts` types (`FileView`, `FileStatus`, `FailReason`, `GameStatus`, `FileId`, `GameView`); `formatBytes`, `formatSpeed`, `formatDuration`, `formatPercent` (Task 1).
- Produces:
  - `export type StatusKey = "downloading" | "resolving" | "queued" | "paused" | "done" | "waiting" | "failed";` — CSS uses `var(--st-${key})`.
  - `export type Speeds = Record<FileId, number>;`
  - `fileStatusKey(status: FileStatus): StatusKey` — Downloading/Verifying → downloading; Resolving/Retrying → resolving; WaitingForUser → waiting; Failed → failed; others by name.
  - `gameStatus(files: FileView[]): GameStatus` — the core's precedence: WaitingForUser > Active (Resolving/Downloading/Verifying) > Retrying > Failed{count} > Paused > Queued > Done; zero files → Done.
  - `gameStatusKey(status: GameStatus): StatusKey` — Active → downloading, Retrying → resolving, WaitingForUser → waiting, Failed → failed, rest by name.
  - `isActive(status: FileStatus): boolean` — Resolving, WaitingForUser, Downloading, Verifying, Retrying.
  - `failReasonWord(reason: FailReason): string` and `fileStatusText(file: FileView, speed: number | null): string` — exact words in Step 1.
  - `export interface CountItem { key: StatusKey; count: number; word: string }` and `countSummary(files: FileView[]): CountItem[]` — groups in order done, active (Resolving/Downloading/Verifying/Retrying, key `downloading`), waiting, queued, paused, failed; zero counts left out.
  - `export interface BarSegment { key: StatusKey; fraction: number; minMark: boolean }` and `barSegments(files: FileView[]): BarSegment[]` — resolution 1: each file 1/N; filled part 1 when Done else `bytes_done / bytes_total` (0 when total unknown or 0); grouped in order done, downloading, resolving, waiting, paused, failed; segments with fraction 0 left out, except a failed group, which is kept with `minMark: true` (the 2px mark). The component draws `done` in the game colour.
  - `gameBytes(files: FileView[]): { done: number; total: number | null }` — total `null` while any total is unknown.
  - `gamePercent(files: FileView[]): number` — 0–1; by bytes when every total is known and the sum > 0, else the file-share sum from `barSegments`; zero files → 0.
  - `gameSpeed(files: FileView[], speeds: Speeds): number`; `gameSecondsLeft(files: FileView[], speeds: Speeds): number | null` — remaining bytes ÷ game speed; `null` when a total is unknown or the speed is 0.
  - `activeFileCount(games: GameView[]): number`; `totalSpeed(speeds: Speeds): number`.
  - `export type FileAction = "start" | "pause" | "retry" | "redownload" | "remove" | "copyError";` and `fileActions(file: FileView): FileAction[]` — resolution 4 matrix, in that order, plus `copyError` last whenever `last_error` is set.
  - `export type PrimaryAction = "pause" | "resume" | "retry";` and `primaryAction(files: FileView[]): PrimaryAction | null` — any active or Queued → pause; else any Paused → resume; else any Failed → retry; else `null`.
  - `export interface SidebarLine { text: string; key: StatusKey; failedNote: string | null }` and `sidebarLine(files: FileView[], speeds: Speeds): SidebarLine`.

- [ ] **Step 1: Write the failing tests** (build `FileView`s with a small `file(status, done = 0, total: number | null = 100, lastError = null)` helper):
  - `gameStatus`: zero files → `"Done"`; Waiting + Downloading → `"WaitingForUser"`; Retrying + Downloading → `"Active"`; Retrying + Failed → `"Retrying"`; two Failed + Paused → `{ Failed: { count: 2 } }`; Paused + Queued → `"Paused"`; Queued + Done → `"Queued"`.
  - `fileStatusText` (speed 3_200_000 unless noted): Queued `"queued"`; Resolving `"resolving"`; WaitingForUser `"waiting for you"`; Downloading 45/100 `"downloading · 45% · 3.2 MB/s"`; Downloading total null `"downloading · 3.2 MB/s"`; Downloading speed null `"downloading · 45%"`; Verifying `"verifying"`; `{ Retrying: { attempt: 2 } }` `"retrying, attempt 2"`; Paused 45/100 `"paused · 45%"`; Paused 0 bytes `"paused"`; Done `"done"`; Failed → `"failed · " + failReasonWord`.
  - `failReasonWord`: file_removed `"removed by host"`, `{ http_status: 503 }` `"HTTP 503"`, size_mismatch `"size mismatch"`, incomplete `"incomplete"`, network `"network"`, unexpected_body `"unexpected page"`, destination_exists `"file already exists"`, io `"disk error"`, resolver_unavailable `"browser unavailable"`, retries_exhausted `"retries exhausted"`.
  - `countSummary` of 9 Done, Downloading, Resolving, `{Retrying}`, Queued, Failed → `[done 9, active 3, queued 1, failed 1]` with words `"done" "active" "queued" "failed"`.
  - `barSegments` of [Done, Downloading 50/100, Queued, Failed 0 bytes] → `[{done, .25, false}, {downloading, .125, false}, {failed, 0, true}]`; order is by status, not file order ([Paused 50/100, Done] → done first); Downloading with total null adds nothing; zero files → `[]`.
  - `gamePercent`: all totals known (Done 100/100 + Downloading 50/300) → 150/400 = 0.375; one total unknown → file-share (0.5 + 0) / 2 = 0.25; zero files → 0.
  - `gameSecondsLeft`: totals 100+300, done 100+100, speeds 50+0 → 200/50 = 4; a null total → `null`; all speeds 0 → `null`.
  - `fileActions`: Downloading → `["pause","remove"]`; Paused → `["start","redownload","remove"]`; Failed with last_error → `["retry","redownload","remove","copyError"]`; Done → `["redownload","remove"]`; Paused with last_error ends with `"copyError"`.
  - `primaryAction`: [Queued, Done] → pause; [WaitingForUser] → pause; [Paused, Failed] → resume; [Failed, Done] → retry; [Done] → null; [] → null.
  - `sidebarLine`: Active 62% with time → `"62% · 27 min"` key downloading; Active, unknown time → `"62%"`; Active with 2 Failed → failedNote `"2 failed"`; WaitingForUser → `"waiting for you"` waiting; Retrying → `"retrying · 62%"` resolving; `{Failed:{count:3}}` → `"3 failed"` failed, failedNote null; Paused → `"paused · 62%"`; Done → `"done · 18.4 GB"`; zero files → `"done"`; Queued → `"queued"`.
  - `activeFileCount` counts Resolving, WaitingForUser, Downloading, Verifying, Retrying across games, not Queued/Paused.
- [ ] **Step 2: Run** `pnpm vitest run src/lib/status.test.ts` → FAIL.
- [ ] **Step 3: Implement** `status.ts`. Read a variant name with one helper `statusName(status: FileStatus): string` (string → itself, object → its single key), the way the debug page did.
- [ ] **Step 4: Run** → PASS; `pnpm check` 0/0.
- [ ] **Step 5: Commit** `src/lib/status.ts src/lib/status.test.ts` — `feat(ui): status rules, words, bar segments and actions`.

---

### Task 4: IPC wrappers and `queue.svelte.ts`

**Review:** per-task — concurrency (event order around a snapshot)

**Files:**
- Modify: `src/lib/api.ts`
- Create: `src/lib/queue.svelte.ts`, `src/lib/queue.test.ts`

**Interfaces:**
- Produces in `api.ts` (the only `@tauri-apps/*` importer):
  - `onQueueEvent(handler: (event: QueueEvent) => void): Promise<() => void>` — `listen("queue-event")`, passes `message.payload`.
  - `onQueueResync(handler: () => void): Promise<() => void>` — `listen("queue-resync")`.
  - `pickFolder(): Promise<string | null>` — dialog `open({ directory: true })`, `null` when cancelled.
  - `errorMessage(error: unknown): string` — `AppError.message` only; anything else `String(error)`. `describeError` stays.
  - `copyText(text: string): Promise<void>` — `navigator.clipboard.writeText` (swap point if Task 11 needs the clipboard plugin).
- Produces in `queue.svelte.ts`:
  ```ts
  export interface QueueSource {
    snapshot: () => Promise<QueueSnapshot>;
    onQueueEvent: (handler: (event: QueueEvent) => void) => Promise<() => void>;
    onQueueResync: (handler: () => void) => Promise<() => void>;
  }
  export class Queue {
    games: GameView[];              // $state
    waitingFile: FileId | null;     // $state, from snapshot.resolver_waiting and ResolverWaiting
    speeds: Record<FileId, number>; // $state (same shape as status.ts `Speeds`), from Progress; dropped on FileRemoved and on FileChanged to a status other than Downloading
    constructor(source: QueueSource, onError: (error: unknown) => void);
    connect(): Promise<void>;       // listen to both events first, then refresh()
    disconnect(): void;             // unlisten; safe before connect() has resolved (late listeners are unlistened at once)
    refresh(): Promise<void>;       // snapshot + buffered replay; a call during a refresh runs one more round after it
  }
  ```
  Behaviour moves from `App.svelte` lines 51–159 unchanged, minus the event log and `maxConcurrent` (no reader in the new UI).

- [ ] **Step 1: Write the failing tests** with a fake `QueueSource` whose `snapshot` returns a promise the test resolves by hand and whose `onQueueEvent`/`onQueueResync` capture the handlers:
  - `it("applies events that arrive during a snapshot after it, in order")`: start `connect()`, emit `FileChanged(a → Downloading)` then `FileChanged(a → Paused)` before resolving the snapshot (which has `a` Queued); after resolve, `a` is Paused.
  - `it("applies an event at once when no snapshot is in flight")`.
  - `it("keeps one copy of a game added during the snapshot")`: `GameAdded(g)` arrives during the fetch, snapshot already contains `g` → `games.length === 1`.
  - `it("runs one more round when a resync arrives during a refresh")`: resync while the first snapshot is pending → `snapshot` called exactly twice, final state from the second.
  - `it("subscribes before it fetches")`: both `on*` called before `snapshot`.
  - `it("forgets the speed of a file that stops downloading or is removed")`.
  - `it("reports a failed snapshot and keeps listening")`: `snapshot` rejects → `onError` called once; a later event is still applied.
  - `it("unlistens listeners that resolve after disconnect")`.
- [ ] **Step 2: Run** `pnpm vitest run src/lib/queue.test.ts` → FAIL.
- [ ] **Step 3: Implement** the `api.ts` wrappers and `queue.svelte.ts`. Do not touch `App.svelte` here (Task 6 replaces it).
- [ ] **Step 4: Run** `pnpm test` → PASS; `pnpm check` 0/0.
- [ ] **Step 5: Commit** `src/lib/api.ts src/lib/queue.svelte.ts src/lib/queue.test.ts` — `feat(ui): queue store with injected IPC; listen and picker wrappers`.

---

### Task 5: Fonts, tokens and base styles

**Files:**
- Create: `src/assets/fonts/` (WOFF2 + `OFL-Rajdhani.txt`, `OFL-Inter.txt`), `src/styles/fonts.css`, `src/styles/tokens.css`, `src/styles/base.css`
- Modify: `src/main.ts` (import the three CSS files, in the order fonts, tokens, base)

**Interfaces:**
- Produces (CSS custom properties in `tokens.css`, used by every component):
  - Surfaces: `--bg`, `--bg-sidebar`, `--bg-selected`, `--rule`, `--rule-strong`, `--text`, `--text-muted`, `--text-faint`, `--focus`.
  - Status: `--st-{downloading,resolving,queued,paused,done,waiting,failed}` (fill) and `--st-{…}-text` (text, AA on `--bg`).
  - Type: `--font-display: "Rajdhani", …fallbacks`; `--font-body: "Inter", …`; sizes `--fs-title` (≈58px), `--fs-stat`, `--fs-body`, `--fs-small`.
  - Space/size: `--sp-1…--sp-6`, `--radius` (2px), `--sidebar-width`, `--dur-fast: 150ms` (0ms under `prefers-reduced-motion`).
  - Per-game: components set `--game` inline (`style="--game: {accent}"`); no default in tokens.
- `base.css`: box-sizing, body colours/fonts, `:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px }`, `.num { font-variant-numeric: tabular-nums }`, a visually-hidden `.sr-only`, button reset that keeps focus rings.

- [ ] **Step 1: Fetch fonts once** from the fontsource packages on jsDelivr (build-time download, no runtime CDN): `@fontsource/rajdhani@5/files/rajdhani-{latin,latin-ext}-{600,700}-normal.woff2`, `@fontsource/inter@5/files/inter-{latin,latin-ext}-{400,500,600}-normal.woff2`, and each package's `LICENSE` saved as `OFL-<Family>.txt`. Copy the `unicode-range` values from each package's `<weight>.css`.
- [ ] **Step 2: Check tabular digits.** If Rajdhani's digits are not equal width (no `tnum` and differing advances; check with `fc-query`/fontTools if available, else by measuring `"0000"` vs `"1111"` in Task 6's running page), stats numbers use Inter 600 instead; record the result for the guide.
- [ ] **Step 3: Write** `fonts.css` (`@font-face` per file, `font-display: swap`), `tokens.css`, `base.css`; import them in `main.ts`. Text tokens: start from the spec values and lighten any that measure under 4.5:1 on its background (WCAG formula; muted `#6d737c` fails on `#0a0c0d`, so the muted token sits higher in the spec's range).
- [ ] **Step 4: Run** `pnpm check` 0/0; `pnpm build` succeeds and `dist/assets` contains the WOFF2 files.
- [ ] **Step 5: Commit** `src/assets/fonts src/styles src/main.ts` — `feat(ui): bundled Rajdhani and Inter, colour and type tokens`.

---

### Task 6: Library shell — App, sidebar, header, paste dialog

**Files:**
- Create: `src/lib/selection.ts`, `src/lib/selection.test.ts`, `src/lib/ui.ts`
- Create: `src/lib/components/{Sidebar,Cover,ProgressBar,Header,ErrorStrip,Modal,PasteDialog}.svelte`
- Modify: `src/App.svelte` (replace the debug page entirely)

**Interfaces:**
- Consumes: `Queue` (Task 4), `status.ts` (Task 3), `gameAccent`/`coverPattern` (Task 2), `format.ts` (Task 1), tokens (Task 5), `api.*`.
- Produces:
  - `selection.ts`: `pickSelection(ids: readonly GameId[], wanted: { selected: GameId | null; pending: GameId | null; lastIndex: number }): GameId | null` — pending if present; else selected if present; else `null` for an empty list; else `ids[min(lastIndex, ids.length - 1)]`.
  - `ui.ts`: `export type Run = (action: () => Promise<unknown>) => Promise<boolean>;` (true on success; on failure shows the error strip) and `export interface RemoveRequest { target: Target; name: string }`.
  - `ProgressBar.svelte` props `{ segments: BarSegment[]; accent: string; size: "thin" | "thick"; percent: number; label: string }` — `role="progressbar"`, `aria-valuenow` = whole percent; `done` drawn in `accent`, others `var(--st-<key>)`; `minMark` → `min-width: 2px`; width transition `--dur-fast`.
  - `Cover.svelte` props `{ name: string; variant: "tile" | "backdrop" }` — inline SVG `<pattern>` from `coverPattern(name)`; `backdrop` adds the cover fade (the one allowed linear fade to `--bg`); `aria-hidden="true"`.
  - `Sidebar.svelte` props `{ games: GameView[]; selectedId: GameId | null; speeds: Speeds; onSelect: (id: GameId) => void; onPaste: () => void }` — brand row ("FITGAL", game count), `<ul>` of entries (each a `<button>` with `aria-current="true"` when selected, `data-game-id`), tile 36×46, name (ellipsis + `title`), `sidebarLine` in its status colour plus `failedNote` in failed colour, thin `ProgressBar`; waiting entries tinted amber; selection stripe in the game colour; dashed "+ Paste links" button with a `Ctrl V` hint at the bottom.
  - `Header.svelte` props `{ speed: number; activeFiles: number; run: Run }` — global speed, "n active", **Pause all** (`pause("all")`) and **Resume all** (`start("all")`) as two buttons.
  - `ErrorStrip.svelte` props `{ message: string; onDismiss: () => void }` — failed colour, `role="alert"`, Dismiss button.
  - `Modal.svelte` props `{ open: boolean; label: string; onClose: () => void; children: Snippet }` — native `<dialog>` with `showModal()` (inert background = focus trap), `cancel` event → `preventDefault()` + `onClose()`, remembers `document.activeElement` on open and focuses it again on close.
  - `PasteDialog.svelte` props `{ open: boolean; onClose: () => void; onAdded: (id: GameId) => void }` — textarea with `autofocus`; parse on `paste` at once and on input after a 300 ms debounce (`api.parseLinks`); **Import .txt** = hidden `<input type="file" accept=".txt,text/plain">` read with `FileReader.readAsText`, text put in the textarea, then parsed; rows: accepted (filename, done-green tick + word "ok") and rejected (raw link, reason word, message, failed colour); Name from `suggested_name`, Folder from `suggested_folder` with **Pick…** (`api.pickFolder`); **Add** sends the accepted rows' `raw` to `api.addGame`, disabled with no accepted rows **or while the add is in flight**; dialog-local error line via `api.errorMessage`; resets its fields after a successful add.
  - `App.svelte`: owns `queue = new Queue({ snapshot: api.snapshot, onQueueEvent: api.onQueueEvent, onQueueResync: api.onQueueResync }, showError)`, `connect` in `onMount` and `disconnect` in its cleanup; `selectedId`, `pendingId`, `lastIndex` with an `$effect` that applies `pickSelection` whenever `queue.games` changes (clears `pendingId` once selected, updates `lastIndex`); `run: Run`; `errorText` + `ErrorStrip`; `pasteOpen`; layout grid sidebar | main; main has the header and, with no games, one line ("Paste a batch of fuckingfast links to start.") and the same paste button. With a selected game, main shows nothing else until Task 7. The radial glow (one, subtle, game colour) sits behind main.

- [ ] **Step 1: Write the failing tests** in `selection.test.ts`: pending present → pending (even with another selected); pending absent → keeps selected; selected removed from the middle → the game now at `lastIndex`; selected was last and removed → the new last; empty list → `null`; nothing selected and `lastIndex 0` → first game.
- [ ] **Step 2: Run** `pnpm vitest run src/lib/selection.test.ts` → FAIL; **implement** `selection.ts`; run → PASS.
- [ ] **Step 3: Build** `ui.ts`, the seven components and the new `App.svelte`; delete the debug page code (event log included).
- [ ] **Step 4: Verify:** `pnpm check` 0/0; `pnpm test` green; `rg "@tauri-apps" src --glob '!src/lib/api.ts'` finds nothing; impeccable `detect` on the changed `.svelte`/`.css` files, findings fixed.
- [ ] **Step 5: Commit** `src/App.svelte src/lib/ui.ts src/lib/selection.ts src/lib/selection.test.ts src/lib/components` — `feat(ui): library sidebar, header and paste dialog`.

---

### Task 7: Focus panel, file list, remove confirmation

**Review:** per-task — destructive operation (remove with "also delete files")

**Files:**
- Create: `src/lib/components/{FocusPanel,FileList,FileRow,RemoveDialog}.svelte`
- Modify: `src/App.svelte` (render the panel for the selected game; own `removeRequest`)

**Interfaces:**
- Consumes: Task 6 (`Run`, `RemoveRequest`, `Cover`, `ProgressBar`, `Modal`), Task 3, Task 2, `api.*`.
- Produces:
  - `FocusPanel.svelte` props `{ game: GameView; speeds: Speeds; waitingFile: FileId | null; run: Run; onRemove: (request: RemoveRequest) => void }` — `--game` set from `gameAccent(game)`; folder path (muted); title (display face, uppercase, `--fs-title`, at most two lines, full name in `title`) over `Cover variant="backdrop"`; stats strip: speed (`gameSpeed`), time left (`gameSecondsLeft`), files done/total, bytes done/total (`gameBytes`, `—` when unknown); thick `ProgressBar` with caption = a legend of the present segment keys (dot + word; `done` dot in game colour) and `formatPercent(gamePercent)`; buttons: primary from `primaryAction` (PAUSE → `pause({game})`, RESUME → `start({game})`, RETRY → `retry({game})`, hidden when `null`), OPEN FOLDER (`openFolder(id)`), REMOVE (`onRemove({ target: { game: id }, name })`). Game status `WaitingForUser`: the sentence "The browser needs a click to get the next file." (naming `waitingFile`'s filename when it belongs to this game) and **SHOW BROWSER** (`showBrowser()`), amber. Zero files: one line saying the game has no files, only REMOVE.
  - `FileList.svelte` props `{ files: FileView[]; speeds: Speeds; run: Run; onRemove: (request: RemoveRequest) => void }` — header "FILES" and `countSummary` (each count in its `--st-*-text`); scrolls inside the panel.
  - `FileRow.svelte` props `{ file: FileView; speed: number | null; run: Run; onRemove: (request: RemoveRequest) => void }` — dot, filename (ellipsis + `title`), thin bar (status colour, `bytes_done/bytes_total`), `fileStatusText` in its status text colour, and buttons from `fileActions` (start/pause/retry/redownload → the `{ file: id }` command; remove → `onRemove`; copyError → `api.copyText(last_error)`), shown on row hover and `:focus-within`, always present in the DOM and reachable by Tab.
  - `RemoveDialog.svelte` props `{ request: RemoveRequest | null; run: Run; onClose: () => void }` — `Modal`; "Remove <name>?"; checkbox **Also delete downloaded files**, unchecked every time it opens; Cancel (focused first) / Remove → `api.remove(request.target, deleteFiles)`, then close.

- [ ] **Step 1: Build** the four components and wire `FocusPanel` + `RemoveDialog` into `App.svelte`. No new pure logic: every rule comes from `status.ts`.
- [ ] **Step 2: Verify:** `pnpm check` 0/0; `pnpm test` green; the checkbox starts unchecked on every open and Remove sends exactly `request.target` (read the diff against the Interfaces); impeccable `detect` on the changed files, findings fixed.
- [ ] **Step 3: Commit** `src/App.svelte src/lib/components/{FocusPanel,FileList,FileRow,RemoveDialog}.svelte` — `feat(ui): console focus panel, file list and remove confirmation`.

---

### Task 8: Settings view

**Files:**
- Create: `src/lib/components/SettingsView.svelte`
- Modify: `src/lib/components/Header.svelte` (Settings toggle), `src/App.svelte` (`view: "library" | "settings"`)

**Interfaces:**
- Consumes: `api.getSettings`, `api.setSettings`, `api.pickFolder`, `api.errorMessage`, `Settings`.
- Produces:
  - `Header.svelte` gains props `{ settingsOpen: boolean; onToggleSettings: () => void }` (button with `aria-pressed`).
  - `SettingsView.svelte` props `{ onClose: () => void }` — replaces the main area (sidebar stays); loads with `getSettings`; fields: Concurrent downloads (number, 1–8, "Applies now."), Download root (text + Pick…, empty = not set, "Applies to the next game you add."), Wait time for the check (number, 1–120 s, "Applies at the next browser launch."), Browser path (text, empty = not set, same line), Show browser (checkbox, same line), Notifications (checkbox, "Applies now."); Save → `setSettings`, shows the returned (clamped) values and a short "Saved" line; any error (`invalid_setting` included) shows once at the top of the view via `errorMessage`; Close button returns to the library.

- [ ] **Step 1: Build** `SettingsView.svelte`, the header toggle and the view switch in `App.svelte`.
- [ ] **Step 2: Verify:** `pnpm check` 0/0; impeccable `detect` on the changed files, findings fixed.
- [ ] **Step 3: Commit** `src/lib/components/SettingsView.svelte src/lib/components/Header.svelte src/App.svelte` — `feat(ui): settings view`.

---

### Task 9: Keyboard

**Files:**
- Create: `src/lib/keys.ts`, `src/lib/keys.test.ts`
- Modify: `src/App.svelte`

**Interfaces:**
- Produces in `keys.ts`:
  - `export type Shortcut = "paste" | "toggle" | "retry" | "remove" | "up" | "down" | "escape";`
  - `export type FocusPlace = "text" | "body" | "sidebar" | "other";`
  - `export interface KeyPress { key: string; ctrl: boolean; meta: boolean; alt: boolean; place: FocusPlace; dialogOpen: boolean; view: "library" | "settings" }`
  - `shortcutFor(press: KeyPress): Shortcut | null` — `dialogOpen` → `null` (the `<dialog>` handles Escape); `Escape` → `escape`; `place "text"` → `null`; `Ctrl`/`Meta` + `v`/`V` without Alt → `paste`; any other Ctrl/Meta/Alt combination → `null`; in `view "settings"` nothing else; `" "` → `toggle` only in `body`/`sidebar`; `r`/`R` → `retry`; `Delete` → `remove`; `ArrowUp`/`ArrowDown` → `up`/`down`.
  - `focusPlace(target: EventTarget | null): FocusPlace` — `input` (except checkbox/radio/button types), `textarea`, `select`, `[contenteditable]` → text; `null`/`body` → body; inside `[data-game-id]` → sidebar; else other. (DOM-dependent, not unit-tested.)
- `App.svelte`: one `keydown` listener on `window`. `paste`: `flushSync(() => (pasteOpen = true))` so the dialog's autofocused textarea has focus before the browser's paste lands. `toggle`: `primaryAction` of the selected game → its command. `retry`: `retry({ game })`. `remove`: open `RemoveDialog` for the selected game. `up`/`down`: select the previous/next game and focus its sidebar button. `escape`: settings → library. Each handled key calls `preventDefault()`.

- [ ] **Step 1: Write the failing tests** in `keys.test.ts`: Ctrl+V in body → paste; Ctrl+V in text → null; Meta+V → paste; Ctrl+Alt+V → null; Space in body → toggle; Space in sidebar → toggle; Space on other (a focused button) → null; `r` in text → null; `R` in body → retry; Ctrl+R → null; Delete in sidebar → remove; ArrowDown in body → down; Escape in text → escape; any key with `dialogOpen` → null; Space in settings view → null; Escape in settings view → escape.
- [ ] **Step 2: Run** `pnpm vitest run src/lib/keys.test.ts` → FAIL; **implement** `keys.ts`; run → PASS.
- [ ] **Step 3: Wire** the listener in `App.svelte`.
- [ ] **Step 4: Verify** `pnpm check` 0/0, `pnpm test` green.
- [ ] **Step 5: Commit** `src/lib/keys.ts src/lib/keys.test.ts src/App.svelte` — `feat(ui): keyboard shortcuts`.

---

### Task 10: Impeccable critique and audit on the finished UI

**Files:**
- Create, never commit, delete at the end: `preview.html`, `src/preview.ts` (mock harness)
- Modify: whatever the findings touch under `src/lib/components/`, `src/styles/`, `src/App.svelte`

- [ ] **Step 1: Build the throwaway preview harness.** `src/preview.ts` calls `mockIPC` from `@tauri-apps/api/mocks` (allowed only here, and the file is never committed) to answer `snapshot`, `parse_links`, `get_settings`, `set_settings` (one call answers an `invalid_setting` error) and `plugin:event|listen`, then mounts `App`. Fixtures: an empty-library state and a full state with at least seven games covering every `GameStatus`, one game with every `FileStatus` and several `FailReason`s, a zero-file game, the Review Focus long names, and files with unknown totals. Serve with `pnpm vite` and open `/preview.html` in the browser tool.
- [ ] **Step 2: Run** the impeccable skill: `critique` then `audit` on the preview (screenshots of each state; `detect` against the page URL; contrast of every text token measured).
- [ ] **Step 3: Fix** every finding that does not contradict the spec's locked decisions (U1–U6); list any rejected finding with its reason in the task report. Check Review Focus 3 (long names) explicitly.
- [ ] **Step 4: Verify** `pnpm check` 0/0, `pnpm test` green, a second `detect` run is clean; delete `preview.html` and `src/preview.ts`.
- [ ] **Step 5: Commit** the fixed paths only — `fix(ui): impeccable critique and audit findings`.

---

### Task 11: Manual checks in the running app (controller, with the owner)

**Files:**
- Modify only if a check fails (then a `fix(ui): …` commit by path).
- Conditional: `src-tauri/Cargo.toml`, `src-tauri/src/main.rs` (plugin registration only), `src-tauri/capabilities/default.json` (`clipboard-manager:allow-write-text` only), `package.json`, `src/lib/api.ts` — only if `navigator.clipboard.writeText` is blocked in the webview (spec "Crates and packages").

- [ ] **Step 1: Launch** `LD_LIBRARY_PATH=/tmp/jxl pnpm tauri dev` (recreate `/tmp/jxl/libjxl.so.0.13 → /usr/lib/libjxl.so.0.11.2` if missing). Ask the owner before driving the desktop with ydotool/hyprctl.
- [ ] **Step 2: Walk** the spec's manual list: empty library; paste a mixed batch (rows, reasons, name, Add selects the game, double-click Add makes one game); import a `.txt`; pause/resume/redownload a game and a file; COPY ERROR puts the text on the clipboard; remove with and without deleting files; settings save and an `invalid_setting` error; every shortcut, including `Ctrl V` landing the clipboard in the textarea; reduced motion; Rajdhani digit widths (Task 5 Step 2). Only the two test links; ≤ 100 MB.
- [ ] **Step 3: Fix** what fails; if `Ctrl V` does not land the paste in WebKitGTK, fall back to `navigator.clipboard.readText()` in the dialog; if `writeText` is blocked, add `tauri-plugin-clipboard-manager` (write-text only) behind `api.copyText`.
- [ ] **Step 4: Record** results at the end of this plan as a dated "Task 11 result" note and commit it with any fixes.

---

### Task 12: Guide

**Files:**
- Modify: `guide.html` (gitignored, never committed)

- [ ] **Step 1: Replace** the debug-page walkthrough (`#a-svelte` and its steps) with the new execution flow: `main.ts` (CSS imports) → `App.svelte` (`Queue`, `onMount` → `connect` → `refresh`, selection `$effect`, `run`, keyboard) → each component where `App` first renders it → each pure function where a component first calls it. Every new line gets its chunk and plain explanation; new concepts (class fields with `$state`, `$derived`, `$effect`, `$props`, snippets as children, `flushSync`, `<dialog>`/`showModal`, `FileReader`, CSS custom properties, `@font-face`/`unicode-range`, OKLCH, FNV-1a, dependency injection for tests) are taught at first use; later uses link back. Update `#a-ts-api` for the new wrappers. Mermaid: a component-tree flowchart and a `sequenceDiagram` for connect/snapshot/replay.
- [ ] **Step 2: Add** an off-the-main-path part for the tests (vitest, each `*.test.ts`).
- [ ] **Step 3: Crates section:** `vitest` (why, alternatives: Jest, `node:test`, none), the fonts as assets with their licences, and the clipboard plugin if Task 11 added it.
- [ ] **Step 4: Decision log** rows (dated 2026-11-24): colour model B + C, name-hash accent with excluded bands, decimal byte units, native `<dialog>`, injected `QueueSource`, Ctrl V via `flushSync` focus, mock preview harness. **Changelog** row linking the touched sections. Remove every stale debug-page name.
- [ ] **Step 5: Verify** the guide opens with no broken `#anchors` (`rg -o 'href="#[^"]+"' guide.html` vs `id="…"`) and the Mermaid blocks render.

---

### Task 11 result (2026-11-25)

Driven in the running app (`pnpm tauri dev`, Hyprland, ydotool).

- **Ctrl V failed, fixed.** The shortcut opened the dialog but the paste never reached the textarea. `navigator.clipboard.readText()` was then rejected by WebKitGTK (`NotAllowedError`). Fix: `tauri-plugin-clipboard-manager` with `allow-read-text` and `allow-write-text`; `api.readClipboard` and `api.copyText` go through the plugin, and the shortcut calls `PasteDialog.pasteClipboard()` after opening the dialog. Re-checked: Ctrl V fills the textarea and parses at once (accepted, already-in-queue, wrong-host `.com` and invalid-URL rows all shown with reasons).
- **Remove** (Delete key → dialog, Cancel focused first, Tab → Remove): the game left, the next one was selected.
- **Resume** (Space) on a paused game: resolved through the browser and finished at the exact size (7.2 MB / 7.2 MB, 2 / 2 files).

Second session (same day): the five remaining checks, with no download. COPY ERROR used a link that cannot resolve and a missing browser path, so nothing reached the network.

- **`.txt` import:** Import .txt opened the GTK file chooser; a file with one valid link and one `.com` link filled the textarea and parsed into an `ok` row and a `wrong host` row with its reason. The name and folder were filled in from the file name.
- **Settings `invalid_setting`:** saving `relative/dir` as the download root showed "The download folder must be a full path." above the form and kept the old settings. A full browser path saved with "Saved".
- **COPY ERROR:** browser path set to `/nonexistent/chromium`, then a game was added with a made-up `fuckingfast.co` link. The file retried 5 times and then failed with `failed · retries exhausted`. COPY ERROR put `gave up after 5 attempts: resolving the link failed: browser error: No such file or directory (os error 2)` on the clipboard (read back with `wl-paste`). Then the game was removed and the browser path cleared. Side note for the core: a browser path that does not exist is retried like a network error.
- **Reduced motion:** `gsettings … enable-animations false` and an app restart (WebKitGTK reads the setting at launch, not live). Screens taken every ~80 ms after Delete opened the remove dialog. With motion on, the dialog was caught half faded (title brightness 115–119 of 220) in all 4 runs. With motion reduced, it was fully shown in the first screen in all 5 runs. The setting was turned back on afterwards.
- **Digit widths:** the bundled Rajdhani 600/700 has no `tnum` and its digit widths differ (600: `1` = 327, `4` = 533 units). Inter 600 with `tnum` gives every digit 1325 units. So the figures stay on `--font-figures` (Inter) with `tabular-nums`, as Task 5 chose; in the app the stats, the header speed and the file status text render in Inter.
- **Checkbox layout failed, fixed.** In WebKitGTK a native checkbox took a very wide intrinsic width, so in Settings ("Show browser", "Notifications") and in the remove dialog the box sat mid-row and the label was pushed to the far edge. Removing `accent-color` changed nothing, and `flex: none` made it wider. Fix: `input[type="checkbox"]` gets a fixed 16 px box, `flex: none` and no margin in `base.css`. Re-checked in both places.
- **Seen once, not reproduced:** one dev launch drew the sidebar above the main panel (App's grid style missing), and the focus buttons were right-aligned in the first launch but left-aligned (as the source says) in later ones. The two launches after that were both correct. This looks like a Vite dev-server style-loading race in the webview; check it again on a production build.
