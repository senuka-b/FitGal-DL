# Repack files, the Ctrl+K palette and cover shimmer (B12, B13, B14)

Date: 2026-11-27 · Branch: `feature/palette-and-repack-files` (from `develop`) · Owner decisions: 2026-11-27 (chat form).

## 1. Intent

Two owner requests from the same session:

- **B12 Repack files.** A game's file list shows the files the FitGirl post is made of, not the raw `.rar` pieces. FitGirl splits big files into `.partN.rar` pieces for the file host; the post's "Selective Download" box names the real files (`fg-optional-bonus-content.bin (OSTs, ArtBook, Comic, Guide)`). Today the Browse post page lists 30+ `Game_--_fitgirl-repacks.site_--_.partNN.rar` names, and the My games file list shows one row per piece. Owner choice: **every file list** groups by real file (Browse post page, My games, and the add dialog's chooser); in My games the pieces stay reachable under their file, collapsed.
- **B13 Global palette.** `Ctrl+K` (`⌘K` on macOS) opens one search box from anywhere: find a game in My games, run an app action (go to My games, Browse FitGirl, Add links, Settings, Pause all, Resume all), run a per-game action (Play, Open folder, Pause, Resume), or search FitGirl for the typed text. Owner choice: all five scopes on.

## 2. Goals, non-goals, anti-goals

Goals
- The Browse post page "Files" box lists real files with their piece count, kind and note.
- The My games file list shows one row per real file; a file of several pieces is a collapsible group with combined progress and status, its pieces nested inside.
- The add dialog's file chooser (`ChooseFiles`) shows one checkbox per real file.
- `Ctrl+K` opens the palette in every view; everything in it works by keyboard alone.
- A cover or screenshot that is still loading shows a shimmer over its stripe cover.

Non-goals
- Listing what is *inside* the main archive (`setup.exe`, `fg-01.bin` …): the post does not say, and the archive is not read before download.
- Fuzzy matching with typo tolerance; a ranked substring match is enough for a library of tens of games.
- Searching FitGirl live as the user types (one request only when the user picks that row).

Anti-goals
- A second grouping rule in TypeScript next to the Rust one. One rule, in `fitgal-core`.
- Downloads, removal, or any network request started without an explicit pick in the palette.
- Hiding a failed piece: a group with a failed piece must look failed while collapsed.

## 3. Facts (from saved live posts, no new requests)

- Cyberpunk 2077 post (fuckingfast list): `Cyberpunk_2077_--_fitgirl-repacks.site_--_.part01.rar` … `.part33.rar`, then `fg-optional-bonus-content.bin`, `fg-optional-credits.bin` (single files), then `fg-selective-<lang>-vo.bin.part1.rar` … `.part3.rar` per language.
- The Last of Us post: main `…_--_fitgirl-repacks.site_--_.partNN.rar`, then single `fg-optional-<lang>.bin` files; a "Selective Download" spoiler lists `<li>fg-optional-credits-and-bts.bin (Credits & Behind the Scenes videos)` and plain `<li>fg-optional-czech.bin`, with separator items (`—– Languages with voiceovers`).
- Small repacks link one untagged file (`setup-FIXED.exe`, `steam_api64.dll`).
- `links::release_name` already turns a tagged name into a game name (`Cyberpunk 2077`).

## 4. Design

### 4.1 Grouping rule (`fitgal-core`, new `repack.rs`, pure)

`group_files(names: &[&str]) -> Vec<FileGroup>` where `FileGroup { name: String, kind: FileKind, members: Vec<usize> }` (indices into `names`, pieces in piece-number order).

- A name ending in `.partN.rar` (case-insensitive, N ≥ 1 digits) belongs to the group keyed by the lower-cased text before `.partN.rar`. Every other name is its own group.
- Display name: tagged with the site tag → `release_name` (e.g. `Cyberpunk 2077`); otherwise the text before `.partN.rar` with original case (`fg-selective-english-vo.bin`); a lone file keeps its full name.
- Kind: `main` (tagged), `optional` (`fg-optional-` prefix), `selective` (`fg-selective-` prefix), `other`.
- Groups keep the order of their first piece in `names`. Path-like names (`/`, `\`, leading `..`) are their own group (never merged).
- `.r00`/`.7z.001` styles are not grouped (FitGirl does not use them on this host). Ruling; cost if wrong: such pieces show one row each.

### 4.2 Browse post page

- `PostDetail.files: Vec<PostFile>` replaces `Vec<String>`: `PostFile { name, kind, parts: u32, note: Option<String> }`.
- Notes come from the post's spoiler whose heading contains "selective download" (case-insensitive), wherever it sits in the post (the real one follows `Repack Features`): each list item `NAME (NOTE)` or `NAME` where NAME is the first word; an item whose name matches a file gives that file its note. Matching ignores case and a trailing `.bin`/`.rar`, because the list names a file of several pieces `x.bin` while the group is `x`. Separator items and unmatched names are ignored. Notes go through the existing text limits.
- `BrowseDetail.svelte` "Files (N)": N = real files. Each row: name, then muted `· 33 parts` when parts > 1, a small kind word for `main`/`optional`/`selective` (text, not a coloured badge), and the note on its own muted line. `canAdd` (browse.ts) keeps its rule on `files.length`.

### 4.3 My games file list

- `GameView.file_groups: Vec<FileGroupView>` with `FileGroupView { name, kind, file_ids: Vec<FileId> }`, built in `game_view` from the game's files in list order using §4.1. Every file id appears in exactly one group.
- `FileList.svelte` renders groups in order. A one-piece group renders the existing `FileRow` unchanged. A group of 2+ pieces renders a group row: chevron, name, kind word, `N parts`, combined progress (sum of `bytes_done` over sum of known `bytes_total`; unknown when any total is unknown), combined speed, and a combined status chosen by the same precedence the game status uses (failed beats active beats resolving beats waiting beats queued beats paused beats done). Collapsed by default; expanded state is per game, kept while the app runs (not saved).
- Expanding shows the pieces as normal `FileRow`s, indented. Keyboard: the group row is a button (`aria-expanded`), Enter/Space toggles.
- Select mode: a group row has a checkbox that checks or clears all its pieces (indeterminate when some are checked); select-all, shift ranges and the bulk bar keep working on piece ids. Header counts (`N selected`, colour summary) stay per piece.
- A failed piece inside a collapsed group: the group shows failed status and the failed count (`1 failed`); RETRY on the group row's hover actions is not added (select mode + RETRY covers it). Ruling; cost if wrong: one more click.

### 4.4 Palette

- Opens on `Ctrl+K`/`⌘K` from any view and from text fields; a second press or `Esc` closes. Not while another dialog is open. Focus returns to the element that had it.
- Also a header control at the right: a search field look-alike reading `Search` with the hint `Ctrl K`, which opens the palette (discoverability).
- One text input and one result list (`role="listbox"`, options `role="option"`, `aria-activedescendant`). `↑`/`↓` move (wrap), `Enter` runs, `Home`/`End`, mouse hover moves the active row, click runs. The list shows at most 12 rows; each row has a right-aligned muted kind word (`Game`, `Action`, `FitGirl`), no group headings.
- Empty query: actions (My games, Browse FitGirl, Add links…, Settings, Pause all, Resume all), then games by most recent activity (as the sidebar orders them), up to the row cap.
- Typed query: matching is case-insensitive substring on the row label; rank: label equals the query, then starts with it, then a word starts with it, then anywhere; ties keep source order. Results: matching games, then for the top 3 matching games their per-game actions (`Play <name>` when it can play, `Open folder of <name>`, `Pause <name>` when it has active or queued files, `Resume <name>` when it has paused files), then matching app actions, then last `Search FitGirl for "<query>"`.
- Running: a game opens its page (view `library`, game selected); actions call the same code as their buttons; the FitGirl row switches to Browse and runs the search with the query (one request). The palette closes after any run.
- Pure logic in `src/lib/palette.ts` (items, matching, ranking, row cap), tested with vitest; the component wires it.

### 4.5 Add dialog file chooser

- `BatchGroup` (Rust `links.rs`, TS `api.ts`) gains `files: Vec<BatchFile>` with `BatchFile { name, kind, links: Vec<String> }`, built by `group_batch` from the group's filenames with §4.1. Every link of the group appears in exactly one file.
- `ChooseFiles` shows one row per real file: checkbox, name, muted ` · N parts` and kind word. The selection stays a set of unchecked **links** (so pages fetched later arrive checked); a file row is checked when none of its links is unchecked, indeterminate when some are. Toggling a file row checks or unchecks all its links.
- "Skip optional files" unchecks the links of `optional` files (and keeps `fg-optional-*` name detection for single files). Counts read in real files: "12 of 15 files selected".

### 4.6 Cover loading shimmer (owner, 2026-11-27)

- While a cover or screenshot image is being fetched, the generated stripe cover stays and a soft light band sweeps across it (skeleton shimmer on top of the stripes), so a loading thumbnail reads differently from a game that has no image. When the image arrives it replaces the stripes; when the fetch fails or there is no image, the stripes stay still.
- `Cover.svelte` gains `loading?: boolean`. One shared `@keyframes shimmer` in `src/styles/base.css` (the Browse skeletons and BrowseDetail drop their own copies). Under `prefers-reduced-motion: reduce` there is no sweep; the stripes are drawn dimmed instead.
- Loading state comes from the stores, reactively: `browseStore.imageLoading(url): boolean` (requested, not yet settled; `image`/`images` unchanged) and `coverLoading(id): boolean` in `library.svelte.ts` (the existing `loadingCovers` set made reactive).
- Every cover place passes it: Browse cards, Browse post cover and screenshots, the add dialog's game header, My games cards, the focus panel backdrop, sidebar tiles.

## 5. Tests

- Rust `repack.rs`: tagged parts group under the release name; `fg-selective-x.bin.part1..3.rar` → one `selective` group of 3 in piece order even when listed out of order; single `fg-optional-*.bin` stays alone; case-insensitive part suffix; `part0`/`partx` not grouped; path-like names never merged; order of first appearance.
- Rust browse parse: Cyberpunk fixture → main group with all its parts, the notes from a Selective Download spoiler fixture snippet attach to the right file; separator items ignored.
- Rust `game_view`: `file_groups` covers every file id once, in list order.
- Vitest: group status/progress helper (failed wins while collapsed; unknown total gives unknown percent); group checkbox state (none/some/all); palette ranking, empty-query list, per-game actions conditions, FitGirl row only with text, row cap; `Ctrl+K` shortcut mapping in `keys.ts` (works in text fields, ignored when a dialog is open).
- Rust `links.rs`: `BatchGroup.files` covers every link of the group once, grouped by real file. Vitest `choose.ts`: checking a real file toggles all its links; a partly unchecked file reads as "some"; Skip optional unchecks every link of optional files; counts are per real file.
- Vitest: `imageLoading` is true after `image(url)` starts and false once it resolves or fails; `coverLoading` likewise for a library cover fetch.

## 6. By hand (owner)

- Browse → open a big selective post: Files lists ~15 real files with notes, not 60 `.rar` names.
- My games → a game with split files: groups collapsed, expand works, a paused piece shows in the group status, select mode group checkbox.
- `Ctrl+K` in each view and inside the Browse search field; open a game, run Add links, run Search FitGirl.
