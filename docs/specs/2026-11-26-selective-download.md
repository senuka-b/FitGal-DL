# B3: Selective download

Status: approved (overnight run, owner pre-approval) · Date: 2026-11-26 · Requirements: §11.1 B3

## 1. Intent

Before anything is added to the queue, the user sees every file of the batch on one large, clear screen, each with a checkbox (checked by default). The filename is the prominent text and the link is secondary. Only checked files become part of a game. This lets the user skip optional FitGirl parts (`fg-optional-*` language and bonus files) or any other file.

## 2. Goals, non-goals, anti-goals

**Goals**
- G1. After the add dialog, a large review screen lists every accepted file with a checkbox, checked by default.
- G2. It works for every add path: plain links, a post URL, a paste URL, a `.txt` import, and several games from one input. The review replaces the old "Add N games?" confirmation.
- G3. Bulk helpers: select all, select none, and (only when the batch has optional files) skip optional files.
- G4. Only checked files are sent to `add_game`. A game with no checked file is not created. Nothing is added when no file is checked.
- G5. The footer button states exactly what will happen: `Add 37 files`, `Add 2 games · 80 files`.

**Non-goals**
- File sizes. They are not known without a network request, and the app makes none at add time (FR-2a). No size column.
- Changing a game's files after it was added (existing per-file remove covers that). (reversed by FR-73, 2026-12-04)
- A backend change. `add_game` already takes a list of links.
- Remembering the selection between dialog sessions. (reversed by FR-73, 2026-12-04)

**Anti-goals**
- A screen the user must click through when there is nothing to choose: one accepted file in one game is added at once, as before.
- Status colours or amber on the checkboxes. Amber means "waiting for you" and the status colours mark file state, not choices.

## 3. Evidence

- `parse_links` returns `rows` (each accepted row has `raw`, `filename`) and `groups` (one per game, `links` are the same `raw` strings, in paste order, plus `suggested_name`).
- FitGirl batches carry files named `fg-optional-<something>` (`fg-optional-bonus-content.bin`, `fg-optional-videos.part1.rar`) that are bonus or language content. The post's list and its paste list them in different positions, so "optional" is recognised by name, not by position.
- `add_game(name, folder, links, origin)` takes the link list verbatim, so dropping links before the call is enough.

## 4. Approaches

| | Approach | Trade-off |
|---|---|---|
| **A (chosen)** | A second, large modal opened from the add dialog. The add dialog keeps text, name and folder; the review holds only the choice. Back returns to the add dialog with the choice kept. | Stacked native dialogs already exist in this component (the old confirmation). No new route or app state. |
| B | Put the checkboxes inline in the existing 200 px rows list in the add dialog. | The list stays tiny and cramped, which the requirement ("large, clear screen") rules out. |
| C | A full-window view replacing the main layout. | Needs app-level state and navigation for a step that is part of one dialog. The add dialog's state would have to move up. |

## 5. Design

### 5.1 Flow
1. The user fills the add dialog as today. The primary button reads `Add` when there is exactly one accepted file in one game (it adds at once), otherwise `Choose files`.
2. `Choose files` opens the review modal. It is large: up to 960 px wide and nearly the window's height.
3. In the review: tick or untick files, use the bulk helpers, then the primary button adds. `Back` closes only the review.
4. Add: for each game with at least one checked file, `add_game` is called in order with that game's checked links. Several games keep the old naming: each game is named from its group, in a folder next to the first game's folder (`groupFolder`). One game uses the name and folder typed in the add dialog and `originForAdd`. After the last call the dialog resets as today.
5. A failure stops the loop, closes the review, shows the error in the add dialog and parses again (existing behaviour of `addAll`, now for one or many games).

### 5.2 Review screen
- Title `Choose files` and a live count line `37 of 40 files selected` (`aria-live="polite"`).
- A toolbar under the title: `Select all`, `Select none`, `Skip optional files` (only when at least one optional file exists; it unchecks every optional file and leaves the others as they are).
- The list scrolls; the toolbar and footer stay put.
- With several games, a heading row per game: game name (display face, as the focus panel title's smaller sibling), then `12 of 14 files · folder path`, secondary. With one game there is a single line above the list: the name and the folder, secondary.
- Each file row is one `<label>` wrapping a native checkbox, so the whole row is the hit area. Layout: checkbox, then the filename (`FileName`, normal body size and full text colour, ellipsis in the middle), then the link under it in small muted text (clipped, full text in `title`). Optional files carry a small muted word `optional` at the row's end. An unchecked row's filename turns muted, so a glance shows what will be skipped.
- Checkbox colour is neutral (`accent-color: var(--text)`), the page's focus ring applies, keyboard Space toggles.
- Footer: `Back` (secondary) and the primary button, disabled when nothing is checked. Escape = Back.

### 5.3 Rules (pure, in `src/lib/choose.ts`, unit tested)
- `isOptional(filename)`: lower-cased name starts with `fg-optional-`.
- `buildReview(groups, rows, folder)`: one entry per game with `name`, `folder` (via `groupFolder` for several games, else the given folder is shown by the caller), and `files: {link, filename, optional}` in group order. The filename comes from the accepted row with the same `raw`; if none is found, the link's `#fragment`, else the link.
- The selection is a set of **unchecked links**, so every new link (a later page fetch) is checked by default. Helpers: `toggle`, `selectAll`, `selectNone(links)`, `skipOptional(files, unchecked)`, `chosen(files, unchecked)`, `count`.
- `plan(...)`: the ordered list of `{name, folder, links, origin}` to add, dropping games with no checked link.
- Copy helpers: `selectedLine(chosen, total)` (`37 of 40 files selected`) and `addLabel(games, files)` (`Add 37 files`, `Add 2 games · 80 files`; singular `file`/`game` at 1).

### 5.4 Palette and direction
Dark surface as the other dialogs (`--bg-selected`), `--rule` hairlines between rows, muted text for the secondary line. No cards, icons, glass, gradients or eyebrow labels. The primary button is the neutral filled one used elsewhere.

## 6. Edge cases
- Rejected, page and fetching rows never appear in the review; the Choose button is disabled while pages fetch (`busy`), as Add is today.
- The user goes Back and edits the text: the unchecked set is keyed by link, so surviving links keep their state and the rest are checked.
- 1,500 files: plain rows in a scrolling list; no virtualisation needed.
- Filename with no `.partNN`/extension: `FileName` handles it already.

## 7. Testing
- `choose.test.ts`: optional detection; `buildReview` with one and several games and a missing row; toggle/select all/none/skip optional; `plan` drops empty games and keeps order and origin; labels.
- `pnpm check` and `pnpm test`. The full Rust checks must stay green (no Rust change).
- Live: drive the real app with a post URL and with pasted links; screenshots, then the AGENTS.md UI checklist critique.

## 8. Left to the builder
Exact CSS values within the tokens; the order of internal helper arguments.
