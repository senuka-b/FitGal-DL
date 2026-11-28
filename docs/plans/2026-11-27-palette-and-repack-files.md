# Repack files, Ctrl+K palette and cover shimmer Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Show FitGirl repacks as their real files (Browse post page, My games file list, add dialog chooser), add a `Ctrl+K` palette for games, actions and FitGirl search, and shimmer covers while they load.

**Architecture:** One pure grouping rule in `fitgal-core` (`repack.rs`) feeds `PostDetail.files`, a new `GameView.file_groups` and `BatchGroup.files`; the UI only renders groups. The palette is a pure ranking module (`palette.ts`) plus one component wired into `App.svelte`. Cover loading state comes from reactive pending sets in the two image stores.

**Tech Stack:** Rust (fitgal-core, serde), Tauri 2, Svelte 5 + TypeScript, vitest.

**Spec:** `docs/specs/2026-11-27-palette-and-repack-files.md`

## Global Constraints

- Only `fitgal-core::repack::group_files` decides grouping; no TypeScript re-implementation.
- Grouped suffix: `.partN.rar`, case-insensitive, N all digits and ≥ 1. Tag: `_--_fitgirl-repacks.site_--_` (existing `links` constants). Kinds: `main`, `optional` (`fg-optional-`), `selective` (`fg-selective-`), `other`; serde `snake_case`.
- No network request from the palette except the FitGirl search row, when picked.
- Palette row cap 12; per-game actions for the top 3 matching games only.
- Rust: no `unwrap`/`expect` outside tests, `//!` on new modules, `///` on pub items, `cargo fmt`, `cargo clippy --all-targets -- -D warnings`. TS strict, `pnpm check` clean. Plain CSS with existing tokens; no eyebrow labels, no emoji icons, no glass.
- Never edit `guide.html`; never name the private reference.

## Review Focus

1. A game whose files were added in an odd order (part10 before part2, or optional files first): groups follow first appearance and pieces sort by number — tested in Task 1.
2. A group with one failed piece, collapsed: it must read as failed — tested in Task 3 (`groupStatus`).
3. A piece removed or replaced while its group is expanded: the expansion state must not throw and the remaining pieces stay listed — Task 3 keys expansion by group name, test `expanded state survives a piece leaving`.
4. `Ctrl+K` pressed while typing in the Browse search box or while a dialog is open — tested in Task 2 (`keys.ts`).
5. A palette query with regex-special or mixed-case text (`C++`, `ELDEN`) — tested in Task 2 (plain substring, case-insensitive).

---

### Task 1: Grouping rule in fitgal-core

**Files:**
- Create: `crates/fitgal-core/src/repack.rs`
- Modify: `crates/fitgal-core/src/lib.rs` (add `pub mod repack;`), `crates/fitgal-core/src/links.rs` (make `SITE_TAG`/`SITE_TAG_AT_START` `pub(crate)` if needed)

**Interfaces:**
- Produces: `pub enum FileKind { Main, Optional, Selective, Other }` (`Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq`, `#[serde(rename_all = "snake_case")]`); `pub struct FileGroup { pub name: String, pub kind: FileKind, pub members: Vec<usize> }`; `pub fn group_files(names: &[&str]) -> Vec<FileGroup>`.

- [ ] **Step 1: Failing tests** in `repack.rs` `#[cfg(test)]`:
  - `tagged_parts_form_one_main_group`: `["Cyberpunk_2077_--_fitgirl-repacks.site_--_.part01.rar", "…part02.rar", "…part03.rar"]` → one group, `name == "Cyberpunk 2077"`, `kind == Main`, `members == [0, 1, 2]`.
  - `split_bin_groups_in_piece_order`: `["fg-selective-english-vo.bin.part3.rar", "fg-selective-english-vo.bin.part1.rar", "fg-selective-english-vo.bin.part2.rar"]` → one `Selective` group named `fg-selective-english-vo.bin`, `members == [1, 2, 0]`.
  - `single_files_stay_alone`: `["fg-optional-credits.bin", "setup-FIXED.exe"]` → two groups, kinds `Optional`, `Other`, names unchanged.
  - `order_is_first_appearance`: `[opt.bin, main.part01.rar, sel.bin.part1.rar, main.part02.rar]` → group names in order `opt`, main, sel; main members `[1, 3]`.
  - `part_suffix_is_case_insensitive`: `G_--_fitgirl-repacks.site_--_.PART1.RAR` and `.part2.rar` → one group.
  - `bad_part_numbers_are_not_grouped`: `g.part0.rar`, `g.partx.rar`, `g.part.rar` → three groups, each its own name.
  - `path_like_names_never_merge`: `a/b.part1.rar`, `a/b.part2.rar` → two groups.
  - `single_tagged_rar_is_main`: `Phantom_Blade_Zero_CHANGED_SETUP_FILES_ONLY_--_fitgirl-repacks.site_--_.rar` → `Main`, name `Phantom Blade Zero CHANGED SETUP FILES ONLY`.
- [ ] **Step 2:** `cargo test -p fitgal-core --lib repack` → FAIL (module missing).
- [ ] **Step 3:** Implement. Key = lower-cased text before `.partN.rar` (or the whole lower-cased name when not a part, or the index for path-like names). Name via `links::release_name` when tagged, else the original-case stem (part) or full name (single). Kind from the tag, then lower-cased prefixes.
- [ ] **Step 4:** Same command → PASS; `cargo fmt`, `cargo clippy --all-targets -- -D warnings`.
- [ ] **Step 5:** Commit `feat(core): group repack pieces into real files`.

### Task 2: Palette logic and the Ctrl+K shortcut

**Files:**
- Create: `src/lib/palette.ts`, `src/lib/palette.test.ts`
- Modify: `src/lib/keys.ts`, `src/lib/keys.test.ts`

**Interfaces:**
- Produces (palette.ts):
  - `type AppAction = "games" | "browse" | "add" | "settings" | "pause-all" | "resume-all"`
  - `type GameAction = "open" | "play" | "folder" | "pause" | "resume"`
  - `type PaletteItem = { kind: "action"; action: AppAction; label: string } | { kind: "game"; action: GameAction; gameId: string; label: string } | { kind: "fitgirl"; query: string; label: string }`
  - `interface PaletteGame { id: string; name: string; canPlay: boolean; canPause: boolean; canResume: boolean }` (caller builds it from `GameView` + library view, in sidebar order)
  - `const ACTIONS: { action: AppAction; label: string }[]` — labels: `My games`, `Browse FitGirl`, `Add links…`, `Settings`, `Pause all`, `Resume all`.
  - `function paletteItems(query: string, games: PaletteGame[]): PaletteItem[]` (≤ 12 items)
  - `function matchRank(label: string, query: string): number | null` (0 starts-with, 1 word-start, 2 anywhere, null no match; case-insensitive; plain substring)
- Produces (keys.ts): `Shortcut` gains `"palette"`; `shortcutFor` returns it for `Ctrl+K`/`⌘K` (no Alt) in every view and focus place, still `null` while `dialogOpen`.

- [ ] **Step 1: Failing tests** (`palette.test.ts`):
  - empty query → first six items are `ACTIONS` in order, then `open` items for games in given order, total ≤ 12.
  - `matchRank("Elden Ring", "ring") === 1`, `("Elden Ring", "eld") === 0`, `("Elden Ring", "den") === 2`, `("C++ Game", "c++") === 0`, `("Elden", "x") === null`, `("ELDEN", "elden") === 0`.
  - query `"eld"` with games Elden Ring (canPlay, canPause) and Shelden → order: `open Elden Ring`, `open Shelden`, then `Play Elden Ring`, `Open folder of Elden Ring`, `Pause Elden Ring`, then folder action for Shelden, then the FitGirl row last with label `Search FitGirl for "eld"`.
  - `Resume <name>` only when `canResume`; `Play` only when `canPlay`.
  - per-game actions for at most 3 games; total capped at 12 with the FitGirl row always kept last when the query is non-empty.
  - whitespace-only query behaves as empty (no FitGirl row).
  - matching app actions appear after game rows: query `"brow"` → `Browse FitGirl` then FitGirl row.
  `keys.test.ts`: `Ctrl+K` in `text`, `body`, `other`, view `browse` and `settings` → `"palette"`; with `dialogOpen` → `null`; `meta+k` → `"palette"`; `ctrl+alt+k` → `null`; `Ctrl+V` unchanged.
- [ ] **Step 2:** `pnpm vitest run src/lib/palette.test.ts src/lib/keys.test.ts` → FAIL.
- [ ] **Step 3:** Implement; within one rank, keep source order (stable sort).
- [ ] **Step 4:** Same command → PASS; `pnpm check`.
- [ ] **Step 5:** Commit `feat(palette): ranking and the Ctrl+K shortcut`.

### Task 3: Real files on the Browse post page

**Files:**
- Modify: `crates/fitgal-core/src/browse/model.rs` (`PostFile`, `PostDetail.files`), `crates/fitgal-core/src/browse/parse.rs` (build files + notes; update existing `files` tests), `src/lib/api.ts` (`PostFile`, `PostDetail.files`), `src/lib/components/BrowseDetail.svelte`, `src/lib/browse.ts` only if `canAdd` needs it (it should not).
- Test: `parse.rs` tests; fixture snippet inline in the test (no new live fetch).

**Interfaces:**
- Consumes: `repack::{group_files, FileGroup, FileKind}` (Task 1).
- Produces: `pub struct PostFile { pub name: String, pub kind: FileKind, pub parts: u32, pub note: Option<String> }`; TS `interface PostFile { name: string; kind: "main" | "optional" | "selective" | "other"; parts: number; note: string | null }`.

- [ ] **Step 1: Failing tests** in `parse.rs`:
  - `witcher_files_and_paste_match_the_import_reader` updated: fixture 2 → `files.len() == 1`, `files[0].kind == Main`, `files[0].parts == 4`.
  - `selective_download_notes_attach_to_files`: a post body with fuckingfast links `fg-optional-bonus-content.bin`, `fg-optional-czech.bin`, `G_--_fitgirl-repacks.site_--_.part01.rar`, `.part02.rar` and a spoiler titled `Selective Download` with `<ul><li>fg-optional-bonus-content.bin (OSTs, ArtBook, Comic, Guide)<li>&#8212;&#8211; Languages with voiceovers<li>fg-optional-czech.bin</ul>` → three files; bonus note `Some("OSTs, ArtBook, Comic, Guide")`, czech note `None`, main `parts == 2`, note `None`.
  - `notes_match_case_insensitively`: `FG-Optional-Bonus.bin (x)` in the list matches link `fg-optional-bonus.bin`.
- [ ] **Step 2:** `cargo test -p fitgal-core --lib browse::parse` → FAIL.
- [ ] **Step 3:** Implement: filenames from the existing `post_links` + `parse_link`, `group_files`, `parts = members.len()`; notes from the parsed `sections` (heading contains `selective download`, case-insensitive; list items' text: first whitespace-separated word = name, trailing `(…)` = note).
- [ ] **Step 4:** UI: `BrowseDetail.svelte` "Files (N)" rows: name; muted ` · N parts` when > 1; muted kind word (`main`, `optional`, `selective`) after it; note on a second muted line. Keep the existing scroll region and `aria-label`.
- [ ] **Step 5:** `cargo test -p fitgal-core --lib browse && cargo test -p fitgal-core --test import`, `cargo fmt`, clippy, `pnpm check`, `pnpm vitest run src/lib/browse.test.ts` → PASS.
- [ ] **Step 6:** Commit `feat(browse): list a post's real files with notes`.

### Task 4: The palette on screen

**Files:**
- Create: `src/lib/components/CommandPalette.svelte`
- Modify: `src/App.svelte` (open state, `palette` shortcut, run handlers), `src/lib/components/Header.svelte` (search control at the right), `src/lib/browse.svelte.ts` only to call its existing search entry (no API change), `docs/requirements/2026-11-21-fitgal-dl-requirements.md` (backlog entries B12, B13, B14, "Specified" lines pointing to the spec).

**Interfaces:**
- Consumes: Task 2's `paletteItems`, `PaletteItem`, `PaletteGame`, `ACTIONS`, `Shortcut "palette"`; existing `Modal.svelte`, `api.bulkAction`, the game page/open-folder/play/pause handlers the focus panel and sidebar already use, `browseStore` search.
- Produces: `CommandPalette` props `{ open: boolean; games: PaletteGame[]; onRun: (item: PaletteItem) => void; onClose: () => void }`.

- [ ] **Step 1:** Build `CommandPalette.svelte` on `Modal.svelte` (same dialog convention): input with `role="combobox"`, `aria-expanded`, `aria-controls`, `aria-activedescendant`; `ul role="listbox"`; rows `role="option"` with `aria-selected`; right-aligned muted kind word (`Game`, `Action`, `FitGirl`). Keys: ↑/↓ wrap, Home/End, Enter runs, Esc closes; hover sets active; click runs. Active row resets to 0 when the query changes. Input focused on open; focus returns to the previous element on close.
- [ ] **Step 2:** Wire `App.svelte`: `palette` shortcut toggles; build `PaletteGame[]` in sidebar order (`canPlay` from the same rule as the PLAY button, `canPause`/`canResume` from `gameBulk([game])`); `onRun` dispatches each `PaletteItem` to the code its button already calls; the FitGirl row switches to Browse and searches `query`.
- [ ] **Step 3:** Header control: a button styled as a quiet field reading `Search` with a `Ctrl K` hint (`⌘K` on macOS via the existing platform helper), `aria-keyshortcuts="Control+K"`; click opens the palette.
- [ ] **Step 4:** Requirements doc: add B12 (repack files), B13 (palette) and B14 (cover shimmer) under §11.1 after B11 with the owner date 2026-11-27 and a "Specified" line naming the spec.
- [ ] **Step 5:** `pnpm check && pnpm test` → PASS. Run the impeccable critique on the palette and header change; fix what it flags.
- [ ] **Step 6:** Commit `feat(palette): Ctrl+K palette for games, actions and FitGirl search`.

### Task 5: Grouped files in My games

**Files:**
- Modify: `crates/fitgal-core/src/queue/api.rs` (`FileGroupView`, `GameView.file_groups`), `crates/fitgal-core/src/queue/manager.rs` (`game_view`), `src/lib/api.ts` (`FileGroupView`, `GameView.file_groups`), `src/lib/components/FileList.svelte`, `src/lib/status.ts` (group helpers), `src/lib/status.test.ts`, every TS test fixture that builds a `GameView` (add `file_groups`).
- Create: `src/lib/components/FileGroupRow.svelte`

**Interfaces:**
- Consumes: Task 1's `group_files`, `FileKind`.
- Produces: Rust `pub struct FileGroupView { pub name: String, pub kind: FileKind, pub file_ids: Vec<FileId> }`; TS `interface FileGroupView { name: string; kind: "main" | "optional" | "selective" | "other"; file_ids: FileId[] }`; `status.ts`: `groupStatus(files: FileView[]): GameStatus` (reuse `gameStatus` — a group is a small game), `groupPercent(files: FileView[]): number | null` (null when any total is unknown).

- [ ] **Step 1: Failing tests**:
  - Rust `manager.rs`: `game_view_groups_every_file_once_in_list_order` — files `opt.bin`, `G_--_fitgirl-repacks.site_--_.part01.rar`, `…part02.rar` → groups `[opt.bin: [id0]], [G: [id1, id2]]`, kind `Main`.
  - Vitest `status.test.ts`: `groupStatus` of [Done, Failed, Done] is failed (`gameStatusKey(...) === "failed"`); of [Done, Paused] matches `gameStatus` of the same files; `groupPercent` with one unknown total → `null`; all known → integer percent of the sum.
  - Vitest (FileList helpers, new pure function in `status.ts` or a `fileGroups.ts`): `visibleRows(groups, files, expanded)` → for a collapsed 2-piece group one `group` row; expanded → group row then its two `file` rows; a 1-piece group → one `file` row; `expanded state survives a piece leaving`: an expanded group name whose ids shrink to 1 renders one `file` row and no error.
- [ ] **Step 2:** `cargo test -p fitgal-core --lib queue::manager` and `pnpm vitest run src/lib/status.test.ts` → FAIL.
- [ ] **Step 3:** Implement Rust: `game_view` calls `group_files` on the filenames in file order and maps member indices to ids.
- [ ] **Step 4:** Implement UI: `FileList.svelte` iterates `visibleRows`; `FileGroupRow.svelte` shows chevron button (`aria-expanded`), name (`FileName`), kind word, `N parts`, `ProgressBar` with combined percent, combined status text from `groupStatus` and the existing status words, summed speed of its pieces. Expanded pieces render as `FileRow` with an indent class. Expansion is a `Set<string>` of group names per game held in a module-level `$state` map keyed by game id (kept while the app runs). Select mode: the group row checkbox uses `allState(group ids, selectStore.files)` with `indeterminate`, and toggles all ids via `selectStore.setAllFiles(ids, on)`; shift-range and select-all keep using the full piece `order`.
- [ ] **Step 5:** `cargo test -p fitgal-core`, fmt, clippy, `pnpm check && pnpm test` → PASS. Impeccable critique on the file list; fix what it flags.
- [ ] **Step 6:** Commit `feat(files): group a game's pieces under their real files`.

### Task 6: Real files in the add dialog's chooser

**Files:**
- Modify: `crates/fitgal-core/src/links.rs` (`BatchFile`, `BatchGroup.files`, `group_batch`), `src-tauri/src/commands.rs` (test fixture building `BatchGroup`), `src/lib/api.ts` (`BatchFile`, `BatchGroup.files`), `src/lib/choose.ts`, `src/lib/choose.test.ts`, `src/lib/pages.test.ts` (fixture), `src/lib/components/ChooseFiles.svelte`.

**Interfaces:**
- Consumes: Task 1's `group_files`, `FileKind`.
- Produces: Rust `pub struct BatchFile { pub name: String, pub kind: FileKind, pub links: Vec<String> }`; TS `interface BatchFile { name: string; kind: "main" | "optional" | "selective" | "other"; links: string[] }`; `choose.ts`: `ReviewFile` becomes `{ name: string; kind: BatchFile["kind"]; links: string[]; optional: boolean }`, `fileState(file: ReviewFile, unchecked: ReadonlySet<string>): "none" | "some" | "all"`, `toggleFile(file, unchecked): Set<string>`; existing `skipOptional`, `chosen`, `count` keep their names and work per real file (`chosen` still returns links).

- [ ] **Step 1: Failing tests**:
  - Rust `links.rs`: `batch_groups_carry_real_files` — `parse_batch` of three fuckingfast links `…#G_--_fitgirl-repacks.site_--_.part01.rar`, `…#G_--_fitgirl-repacks.site_--_.part02.rar`, `…#fg-optional-bonus.bin` → one group, `files.len() == 2`, first `{ name: "G", kind: Main, links: [first two raw links] }`, second `Optional` with one link.
  - Vitest `choose.test.ts`: `buildReview` makes one `ReviewFile` per `BatchFile`; `fileState` all/some/none; `toggleFile` on a "some" file checks all its links; `skipOptional` unchecks all links of optional files; `count` counts real files; a link without a `BatchFile` (fragment fallback) still becomes its own file.
- [ ] **Step 2:** `cargo test -p fitgal-core --lib links` and `pnpm vitest run src/lib/choose.test.ts` → FAIL.
- [ ] **Step 3:** Implement `group_batch` filling `files` via `group_files` on the group's filenames in link order. Update `choose.ts` and `ChooseFiles.svelte` (row: checkbox with `indeterminate`, name, muted ` · N parts`, kind word; label "N of M files selected").
- [ ] **Step 4:** `cargo test -p fitgal-core`, `cargo test -p fitgal-dl`, fmt, clippy, `pnpm check && pnpm test` → PASS. Impeccable critique on ChooseFiles; fix what it flags.
- [ ] **Step 5:** Commit `feat(add): choose real files, not pieces`.

### Task 7: Shimmer while covers load

**Files:**
- Modify: `src/lib/components/Cover.svelte`, `src/styles/base.css` (shared `@keyframes shimmer`), `src/lib/components/BrowseView.svelte` and `BrowseDetail.svelte` (drop their own keyframes; pass `loading`), `src/lib/browse.svelte.ts` (`imageLoading`), `src/lib/library.svelte.ts` (`coverLoading`), `src/lib/components/BrowseCard.svelte`, `GameHeader.svelte`, `DashboardCard.svelte`, `FocusPanel.svelte`, `Sidebar.svelte` (pass `loading`).
- Test: `src/lib/browse.test.ts` or a new `src/lib/coverLoading.test.ts`.

**Interfaces:**
- Produces: `Cover` prop `loading?: boolean` (default `false`); `browseStore.imageLoading(url: string): boolean`; `coverLoading(id: GameId): boolean` exported from `library.svelte.ts`. `browseStore.image`/`images`/`retryFailedImages` unchanged.

- [ ] **Step 1: Failing tests**: with the store's request function stubbed by a controllable promise: `imageLoading(url)` is false before, true after `image(url)` is called, false after it resolves, and false after it rejects; a second `image(url)` while pending does not start another request. Same shape for `coverLoading(id)` around the library cover fetch (stub `api` the way existing library tests do; if the cover loader is not reachable without Tauri, extract the pending-set bookkeeping into a pure helper and test that).
- [ ] **Step 2:** `pnpm vitest run <test file>` → FAIL.
- [ ] **Step 3:** Implement: reactive pending sets (`SvelteSet` from `svelte/reactivity` or `$state` set replaced on change, matching what the stores already use). `Cover.svelte`: when `loading && !src`, keep the stripes and add an `::after` band (`linear-gradient(100deg, transparent, color-mix(in srgb, white 18%, transparent), transparent)`, `animation: shimmer 1.4s linear infinite`); reduced motion: no animation, stripes at `opacity: 0.6`. Move the keyframes to `base.css`; BrowseView/BrowseDetail reuse them.
- [ ] **Step 4:** Pass `loading` at every call site listed above (screenshots: `loading={store.imageLoading(url)}`).
- [ ] **Step 5:** `pnpm check && pnpm test` → PASS. Impeccable critique on the shimmer; fix what it flags.
- [ ] **Step 6:** Commit `feat(ui): shimmer over covers while they load`.

## Waves

- Wave 1: Tasks 1, 2 (no shared files).
- Wave 2: Tasks 3, 4 (Task 3 owns `api.ts` in this wave; Task 4 does not touch it).
- Wave 3: Tasks 5, 7 (Task 5 owns `api.ts`, `FileList`; Task 7 owns `Cover`, stores, cover call sites; Task 7 edits `BrowseDetail.svelte` after Task 3 merged).
- Wave 4: Task 6 (`api.ts`, `links.rs` after Task 5).
