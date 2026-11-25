# Link origin (B1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every game stores how its links entered the app (pasted by hand or a `.txt` file) and shows that origin together with the FitGirl release name, which is worked out from the tagged filenames.

**Architecture:**
- The pure `release_name` and `batch_release` functions in `links.rs` also fix the suggested game name.
- A new `Origin` enum lives on `Game` as an `Option`, and is saved through a lenient `StoredOrigin` in `state_file.rs`. `schema_version` stays 1.
- `AddGame` carries the origin. `GameView` exposes `origin` and the derived `release`.
- The UI records the source in `PasteDialog` and shows one line in `FocusPanel`, built by a pure `originLine` function.

**Tech Stack:** Rust (`serde`, `serde_json`, `thiserror`, `tracing`; no new crate), Tauri 2, Svelte 5 + TS, vitest.

**Spec:** `docs/specs/2026-11-25-link-origin.md` (approved 2026-11-25).

## Global Constraints

- Branch `feature/link-origin` only. Never merge into `develop`; ask the owner first.
- Site tag: `_--_fitgirl-repacks.site_--_`. A tag at the start, `fitgirl-repacks.site_--_`, counts too (the existing `SITE_TAG_AT_START` constant).
- Wire shape: `#[serde(tag = "kind", rename_all = "snake_case")]`, giving `{"kind":"pasted"}` and `{"kind":"text_file","name":"…"}`. The same shape is used in `state.json` and over IPC.
- `SCHEMA_VERSION` stays `1`. An old `state.json` without `origin` must load. An unknown origin `kind` loads the game with `origin: None` plus `tracing::warn!`, never drops the game or the file.
- `origin: None` is written with no key at all (`skip_serializing_if = "Option::is_none"`).
- The release is never stored.
- The `.txt` name: keep only the part after the last `/` or `\`, trim it, refuse it if empty (`AppError` code `invalid_origin`), and cut it to 255 **chars**.
- No URL stored, no new network request (FR-2a). The `Origin` doc carries the B2 note: `Page { url }` must pass `trust::check_trusted` before it is stored.
- UI copy, exact:
  - `Pasted by hand`, `From <name>` and `Origin not recorded`.
  - Joined by ` · ` to `FitGirl release: <release>` when there is a release.
- No new crate. Clean `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` and `pnpm check`. `pnpm test` passes.
- `AGENTS.md` doc rules apply: `//!` module headers, `///` on every public item, tests named for the behaviour, no `unwrap`/`expect` outside tests.
- Never name the private reference. Commit by explicit path. Never commit `.superpowers/`, `guide.html` or the agent files.
- After every commit, append one line to `.superpowers/guide-backlog.md` (gitignored): `date · commit · files/symbols · what to teach (§ section)`.
- Run the Rust checks from the repo root: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`.

## Review Focus

1. **A batch whose first link is untagged** (`setup-FIXED.exe` first, as on The Last of Us page). The suggested name and the release must come from the first tagged file. Tests in Tasks 1 and 3.
2. **A state file written by a later build** (an origin `kind` of `page`). The game loads with every file, the origin is `None`, and nothing is moved aside as corrupt. Test in Task 2.
3. **A `.txt` name with a path or only spaces** (`C:\Users\x\tlou.txt`, `/tmp/a/tlou.txt`, `"   "`). The first two give `tlou.txt`; the last is refused. Tests in Task 4.
4. **A batch with no tagged file at all** (only `fg-optional-*.bin`). The release is `None`, the UI line has no release part, and the suggested name falls back to the first file. Tests in Tasks 1 and 5.
5. **The `.txt` import followed by a Ctrl V paste** that appends links. The origin must become `pasted`, because the batch is no longer only the file. This is covered by a pure helper test in Task 5.

---

### Task 1: Release name from tagged filenames

**Files:**
- Modify: `crates/fitgal-core/src/links.rs` (`suggest_name` area, about L343-391; `parse_batch` L195-214)

**Interfaces:**
- Produces:
  - `pub fn release_name(filename: &str) -> Option<String>`: `None` unless the filename has the site tag. Otherwise it returns the same cleaned text as `suggest_name`.
  - `pub fn batch_release<'a>(filenames: impl IntoIterator<Item = &'a str>) -> Option<String>`: the first `Some` of `release_name`.
- `parse_batch.suggested_name`: `batch_release` over the accepted filenames, falling back to `suggest_name(first accepted)`.

- [ ] **Step 1: Write the failing tests** in `links.rs` tests:
  - `release_name_reads_tagged_part_archives`: `The_Last_of_Us_-_Part_I_--_fitgirl-repacks.site_--_.part01.rar` gives `"The Last of Us - Part I"`. `.part1.rar`, `.part001.rar` and plain `.rar` variants of `RE4_Gold_…` give `"RE4 Gold"`.
  - `release_name_accepts_the_tag_at_the_start`: `fitgirl-repacks.site_--_Foo.rar` gives `"Foo"`.
  - `release_name_is_none_for_untagged_files`: `setup-FIXED.exe`, `steam_api64.dll`, `fg-optional-bonus-content.bin`, `fg-optional-videos.part1.rar` and `Elden Ring.rar` all give `None`.
  - `batch_release_takes_the_first_tagged_file`: `["setup-FIXED.exe", "Phantom_Blade_Zero_CHANGED_SETUP_FILES_ONLY_--_fitgirl-repacks.site_--_.rar", "Phantom_Blade_Zero_--_fitgirl-repacks.site_--_.part01.rar"]` gives `"Phantom Blade Zero CHANGED SETUP FILES ONLY"`. An empty list gives `None`.
  - `batch_suggests_the_first_tagged_name_not_the_first_file`: `parse_batch` over `https://fuckingfast.co/aaa#setup-FIXED.exe\nhttps://fuckingfast.co/bbb#The_Last_of_Us_-_Part_I_--_fitgirl-repacks.site_--_.part01.rar` has `suggested_name == Some("The Last of Us - Part I")`.
  - `batch_without_tags_still_suggests_from_the_first_file`: only `…#fg-optional-bonus-content.bin` gives `Some("fg-optional-bonus-content.bin")`, the current `suggest_name` behaviour.
- [ ] **Step 2:** Run `cargo test -p fitgal-core --lib links`. Expected: compile failure, because the new functions don't exist yet.
- [ ] **Step 3:** Implement. Lift the two tag constants to module level so `release_name` and `suggest_name` share them. `release_name` checks for a tag, then calls `suggest_name`. `parse_batch` collects the accepted filenames first, then picks the name, so the loop no longer sets `suggested_name` while it runs.
- [ ] **Step 4:** Run the Rust checks. Expected: all pass.
- [ ] **Step 5:** Commit `feat(core): suggest the game name from the first tagged file` (`links.rs`), then add a backlog line.

### Task 2: `Origin` on `Game` and in `state.json`

**Review:** per-task — persisted format

**Files:**
- Modify: `crates/fitgal-core/src/queue/mod.rs` (add `Origin` after `Game`; `Game.origin`; `test_support` builders)
- Modify: `crates/fitgal-core/src/store/state_file.rs` (`StoredGame`, `StoredOrigin`, `store_game`, `restore_game`, tests)
- Modify: every `Game { … }` literal the compiler flags (in tests, use `origin: None` or `Some(Origin::Pasted)`)

**Interfaces:**
- Produces:
  - `#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] #[serde(tag = "kind", rename_all = "snake_case")] pub enum Origin { Pasted, TextFile { name: String } }`. It is re-exported from `fitgal_core::queue`.
  - `pub origin: Option<Origin>` on `Game`, documented as "`None`: saved before origins were recorded".
- `StoredGame.origin`: `#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient_origin")] origin: Option<StoredOrigin>`.
  - `lenient_origin` reads a `serde_json::Value` and tries `StoredOrigin` on it.
  - If that fails, it logs `warn!(%error, "unknown game origin; loading the game without it")` and returns `None`.
  - `StoredOrigin` mirrors `Origin` with the same serde attributes.

- [ ] **Step 1: Write the failing tests** in `state_file.rs` tests:
  - `a_game_saved_before_origins_loads_without_one`: a hand-written v1 JSON game with no `origin` key loads with `origin == None` and its files intact.
  - `origins_round_trip`: `Some(Origin::Pasted)` and `Some(Origin::TextFile { name: "tlou.txt".into() })` survive `encode_state` and then `load_state`.
  - `an_unknown_origin_kind_loads_the_game_without_it`: `"origin": {"kind": "page", "url": "https://fitgirl-repacks.site/x/"}` loads the game with every file, `origin == None`, and no `state.json.corrupt-*` file in the dir.
  - `a_missing_origin_is_not_written`: `encode_state` of a game with `origin: None` produces text without `"origin"`.
- [ ] **Step 2:** Run `cargo test -p fitgal-core --lib state_file`. Expected: compile failure.
- [ ] **Step 3:** Implement as in the Interfaces block. `store_game` and `restore_game` convert between `Origin` and `StoredOrigin` with two small `From` impls. The manager's `add_game` sets `origin: None` for now (Task 3 changes it).
- [ ] **Step 4:** Run the Rust checks. Expected: all pass.
- [ ] **Step 5:** Commit `feat(core): games carry an optional origin, saved leniently`, then add a backlog line.

### Task 3: Origin through the queue and into `GameView`

**Files:**
- Modify: `crates/fitgal-core/src/queue/api.rs` (`Command::AddGame`, `QueueHandle::add_game`, `GameView`)
- Modify: `crates/fitgal-core/src/queue/manager.rs` (`handle_command` L266, `add_game` L292, `game_view` L1057, and the unit test at L1311)
- Modify the callers: `crates/fitgal-core/tests/queue/support.rs` (`add_game` helper passes `Origin::Pasted`), the direct `.add_game(` calls in `tests/queue/manager.rs`, `examples/queue.rs:119`, and `src-tauri/src/shutdown.rs:198`.
- Test: `crates/fitgal-core/tests/queue/manager.rs`

**Interfaces:**
- Consumes: `Origin` (Task 2) and `batch_release` (Task 1).
- Produces:
  - `Command::AddGame { name, folder, links, origin: Origin, reply }`.
  - `QueueHandle::add_game(&self, name: String, folder: PathBuf, links: Vec<ParsedLink>, origin: Origin) -> Result<GameId, QueueError>`.
  - `GameView` gains `pub origin: Option<Origin>` and `pub release: Option<String>`. `release` is `batch_release` over `file.link.filename()` in file order.

- [ ] **Step 1: Write the failing test** `a_game_view_shows_its_origin_and_release`. Add a game with `Origin::TextFile { name: "tlou.txt" }` and links `setup-FIXED.exe` then `The_Last_of_Us_-_Part_I_--_fitgirl-repacks.site_--_.part01.rar`. The snapshot's `GameView` has that origin and `release == Some("The Last of Us - Part I")`.
- [ ] **Step 2:** Run `cargo test --workspace --test queue`. Expected: compile failure.
- [ ] **Step 3:** Implement, then update every caller listed under Files.
- [ ] **Step 4:** Run the Rust checks. Expected: all pass.
- [ ] **Step 5:** Commit `feat(core): add_game takes an origin; GameView shows origin and release`, then add a backlog line.

### Task 4: Tauri `add_game` takes and checks the origin

**Files:**
- Modify: `src-tauri/src/commands.rs` (`validate_new_game`, `add_game`, tests)
- Modify: `src/lib/api.ts` (`Origin` type, `GameView.origin` and `release`, `addGame` signature)
- Modify: `src/lib/components/PasteDialog.svelte`, only the `api.addGame(…)` call, passing `{ kind: "pasted" }` for now (Task 5 makes it real)

**Interfaces:**
- Consumes: `Origin` and `QueueHandle::add_game(…, origin)` (Task 3).
- Produces:
  - `fn clean_origin(origin: Origin) -> Result<Origin, AppError>`. `Pasted` passes through. `TextFile` is cleaned as described in Global Constraints. An empty name gives `AppError::new("invalid_origin", "The text file name is empty.")`.
  - `add_game(state, name, folder, links, origin: Origin)`. JS passes `origin`.
  - TS:
    - `export type Origin = { kind: "pasted" } | { kind: "text_file"; name: string }`.
    - `GameView` gains `origin: Origin | null` and `release: string | null`.
    - `addGame = (name, folder, links, origin: Origin)`.
- If `Origin` lacks a `Deserialize` that Tauri accepts as a command argument, use the Task 2 derive. No separate DTO.

- [ ] **Step 1: Write the failing tests** in `commands.rs` tests:
  - `a_text_file_origin_keeps_only_the_file_name`: `C:\Users\x\tlou.txt` and `/tmp/a/tlou.txt` both give `TextFile { name: "tlou.txt" }`.
  - `a_blank_text_file_name_is_refused`: `"   "` gives `Err`, with code `invalid_origin`.
  - `a_long_text_file_name_is_cut_to_255_chars`: 300 `é` give 255 chars, with no panic on a char boundary.
- [ ] **Step 2:** Run `cd src-tauri && cargo test commands`. Expected: compile failure.
- [ ] **Step 3:** Implement `clean_origin`, and call it in `add_game` before `queue.add_game`. Update `api.ts` and the one `PasteDialog` call.
- [ ] **Step 4:** Run the Rust checks plus `pnpm check`. Expected: all pass, 0 TS errors or warnings.
- [ ] **Step 5:** Commit `feat(app): add_game takes the batch origin`, then add a backlog line.

### Task 5: The UI records and shows the origin

**Files:**
- Create: `src/lib/origin.ts`, `src/lib/origin.test.ts`
- Modify: `src/lib/components/PasteDialog.svelte` (the source state, `onFileChosen`, `onPasteEvent`, `pasteClipboard`, `reset`, `add`)
- Modify: `src/lib/components/FocusPanel.svelte` (the origin line in `.heading`, next to `.folder`, with the same muted small style through existing tokens)

**Interfaces:**
- Consumes: TS `Origin` and `GameView.origin`/`release` (Task 4).
- Produces (`src/lib/origin.ts`):
  - `export function originLine(origin: Origin | null, release: string | null): string`.
  - `export function sourceAfterPaste(): Origin`, which returns `{ kind: "pasted" }`.
  - `export function sourceAfterImport(fileName: string): Origin`.
  - These keep the dialog's rules pure and testable.

- [ ] **Step 1: Write the failing vitest tests** in `origin.test.ts`:
  - `originLine({kind:"pasted"}, "The Last of Us - Part I")` gives `"Pasted by hand · FitGirl release: The Last of Us - Part I"`.
  - `originLine({kind:"text_file", name:"tlou.txt"}, null)` gives `"From tlou.txt"`.
  - `originLine(null, "Stellaris")` gives `"Origin not recorded · FitGirl release: Stellaris"`.
  - `sourceAfterImport("tlou.txt")` gives `{kind:"text_file", name:"tlou.txt"}`, and `sourceAfterPaste()` gives `{kind:"pasted"}`.
- [ ] **Step 2:** Run `pnpm test`. Expected: FAIL, because the module doesn't exist yet.
- [ ] **Step 3:** Implement `origin.ts`. In `PasteDialog`:
  - Add `let source = $state<Origin>({ kind: "pasted" })`.
  - `onFileChosen`'s `onload` sets `sourceAfterImport(file.name)`.
  - `onPasteEvent` and `pasteClipboard` set `sourceAfterPaste()`.
  - `reset` sets it to pasted.
  - `add` passes `source`.
  - In `FocusPanel`, render `<p class="origin" title={line}>{line}</p>`.
- [ ] **Step 4:** Run `pnpm check && pnpm test`. Expected: all pass. Then run `pnpm tauri dev` for a visual check.
  - `add_game` starts the game right away, so use **synthetic link ids only** (for example `https://fuckingfast.co/zzzzzzzzzzzz#The_Last_of_Us_-_Part_I_--_fitgirl-repacks.site_--_.part01.rar`). They fail as `file removed`, and no bytes are downloaded. Never paste real links (AGENTS.md test-data rule).
  - Check the focus-panel line for a Ctrl V batch and for a `.txt` import.
  - Run the impeccable critique on the change.
- [ ] **Step 5:** Commit `feat(ui): record where a batch came from and show it on the game`, then add a backlog line.

### Task 6: Requirements note

**Files:**
- Modify: `docs/requirements/2026-11-21-fitgal-dl-requirements.md` (§4 Game: add `origin`, optional, "Reserved for B2: page URL"; §11.1 B1: "specified in `docs/specs/2026-11-25-link-origin.md`")

- [ ] **Step 1:** Edit both places.
- [ ] **Step 2:** Commit `docs(requirements): Game has an optional origin (B1)`, then add a backlog line.
