# B3 Selective download: implementation plan

Spec: `docs/specs/2026-11-26-selective-download.md` (binding). Frontend only; no Rust change.

## Global constraints
- Work in `/home/senuka/Documents/Code/FitGal-DL` on branch `feature/selective-download` (in place, no worktree). Commit by explicit path. Never commit `.superpowers/`, AGENTS.md, guide.html, `OVERNIGHT-*`.
- Svelte 5 + strict TS, plain CSS with the tokens in `src/styles/tokens.css`, no UI kit. UI rules: AGENTS.md "UI" and `docs/specs/2026-11-24-ui-library.md` (no purple gradients, glass, eyebrow labels, emoji icons, generic cards; amber only for "waiting for you").
- Never name the private reference in tracked content.
- Checks: `pnpm check && pnpm test`. Do not run cargo.
- Comments: plain, full sentences; the owner is learning.

## Task 1: Pure selection rules (`src/lib/choose.ts` + `choose.test.ts`)
**Review:** at final. TDD: write the failing tests first.
- Implement the rules of spec §5.3: `isOptional`, `buildReview`, `toggle`, `selectAll`, `selectNone`, `skipOptional`, `chosen`, `plan`, `selectedLine`, `addLabel`. Reuse `groupName`, `groupFolder`, `originForGroup`, `originForAdd`, `fileCount` from `src/lib/pages.ts`.
- Suggested shapes: `interface ReviewFile { link; filename; optional }`, `interface ReviewGame { name; folder; files: ReviewFile[]; group: BatchGroup }`, `unchecked` is a `ReadonlySet<string>` of links; the set helpers return a new `Set` (they never mutate).
- `plan(games, unchecked, several, singleName, singleFolder, source)` returns `AddPlan[] = { name, folder, links, origin }[]`; one game uses the single name/folder and `originForAdd([group], source)`, several use each game's own name, folder and `originForGroup`. Games with no checked link are dropped.
- Tests: optional detection (`fg-optional-bonus-content.bin`, `FG-Optional-x.rar`, not `my-fg-optional-x`, not `setup-FIXED.exe`); `buildReview` one game, several games, a link without a row (fragment fallback, then the link); selection helpers (immutability, skip optional keeps other unchecked); `plan` drops empty games, keeps order, origins, names and folders; label strings including singular forms.
- Acceptance: `pnpm test src/lib/choose.test.ts` and `pnpm check` pass. Commit `feat(ui): selection rules for choosing files before adding`.

## Task 2: Review screen and dialog wiring
**Review:** per-task (UI, replaces the add path).
- `Modal.svelte`: add an optional `size?: "large"` prop; large = `width: min(960px, calc(100vw - var(--sp-6)))` and `height: calc(100vh - var(--sp-6))`, laid out as a column so a child can scroll. Existing callers unchanged.
- New `src/lib/components/ChooseFiles.svelte`: props `open`, `games: ReviewGame[]`, `several`, `unchecked`, `busy` (adding), `singleName`, `singleFolder`, `onChange(next: Set<string>)`, `onBack`, `onAdd`. Layout and copy per spec §5.2: title, live count line, toolbar (`Select all`, `Select none`, `Skip optional files` only if any optional), scrolling list (game heading rows when several, a name/folder line when one), label-wrapped native checkbox rows with the filename prominent (`FileName`), the link secondary and clipped with a `title`, a muted `optional` word, a muted filename when unchecked, footer `Back` and the primary `addLabel` button disabled when nothing is chosen or while adding. Autofocus the first toolbar button or first checkbox (dialog default is fine). Keep the AGENTS.md palette; `accent-color: var(--text)` for checkboxes.
- `PasteDialog.svelte`: delete the "Add N games?" confirmation modal and its CSS and the `addAll`/`add` split. New state `unchecked`, `choosing`. `submit()`: if `several` or `accepted.length > 1` open the review (`choosing = true`), else add at once with the same single-game path. One `addChosen()` runs `plan(...)` through `api.addGame` in order, resets, calls `onAdded(first)`, closes; a failure closes the review, sets `addError`, and parses again. The primary button label is `Add` for one file in one game, otherwise `Choose files`. `reset()` clears `unchecked` and `choosing`. Remove now-unused imports (`groupsSummary` and `fileCount` stay only if still used; delete them from `pages.ts` and its tests if not).
- Acceptance: `pnpm check && pnpm test` pass. Commit `feat(ui): choose which files to add before anything starts`.

## Task 3: Docs
**Review:** at final.
- `docs/requirements/2026-11-21-fitgal-dl-requirements.md` §11.1 B3: mark specified and built, link the spec, summarise the behaviour (review screen, bulk helpers, no sizes, single file skips it). Check §5 UI flow text for "Add N games" confirmation wording and update it.
- Commit `docs(requirements): selective download as built (B3)`.
