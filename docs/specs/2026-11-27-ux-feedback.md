# B11: UX feedback round (navigation, menus, Browse lists, select mode, add dialog, game panel, settings)

Status: draft for owner approval · Date: 2026-11-27 · Requirements: §11.1 B11 (new), changes FR-53, FR-55 to FR-58, adds FR-59 to FR-64 · Builds on: B2 (`docs/specs/2026-11-25-fitgirl-page-import.md`), B3 (`docs/specs/2026-11-26-selective-download.md`), bulk actions (`docs/specs/2026-11-26-bulk-actions-design.md`), B5 (`docs/specs/2026-11-26-launcher.md`), B8 (`docs/specs/2026-11-27-fitgirl-browse.md`), B9 (`docs/specs/2026-11-27-header-icons.md`)

## 1. Intent

The owner used the app end to end and listed what gets in the way. All of it ships as one spec, on one branch (`feature/ux-feedback`), because most items touch the same few screens:

1. **Navigation.** "Dashboard" and "Browse" look like two more rows in the game list. Nobody can tell what they do or that they are places. The app also opens on a game's page instead of on the overview.
2. **Right-click.** Right-clicking shows the webview's own menu (Reload, Inspect…). It should offer the app's actions for the thing under the pointer.
3. **Browse.** The first load looks stuck. The site's top lists (today, this week, top 50 of the month, top 150 of the year) should be their own pages. Every game must show its size where it can be seen.
4. **Search.** The best matches should come first. Today they do not (§3).
5. **Selecting games.** The check boxes in the sidebar are hidden until hover and do little. Selecting should be a clear mode entered from a button.
6. **Add links.** Pressing Download in Browse should start a clean add dialog, not append to whatever batch was there before. When a batch holds two games, the dialog must make clear which game is which, with each game's cover and an estimate of its size.
7. **Popups and Back.** Clicking outside a popup should close it. Back buttons should carry an arrow.
8. **Game panel.** The action row reads as one flat row of equal buttons, two of which are settings in disguise, with a permanent hint line under it. The hint should become a tooltip, and the layout should make clear what is an action, what is a setting and what is dangerous.
9. **Settings.** One long scrolling form should become tabs, like a game's options screen. Wine and Proton exist only on Linux; on Windows a game's `.exe` runs directly.

## 2. Goals, non-goals, anti-goals

**Goals**
- G1. Two clearly named places, **My games** and **Browse FitGirl**, as tabs in the top bar. The app opens on My games.
- G2. One app-styled right-click menu that offers only actions the app already has, for whatever was clicked, including text fields.
- G3. Browse tabs **Latest · Top today · Top this week · Top 50 this month · Top 150 this year**, animated skeletons while loading, and the repack size visible on every card and on every opened post.
- G4. Search results in the site's relevance order.
- G5. A **SELECT** mode on My games and in the file list, with a bulk bar that includes **Remove**.
- G6. An add dialog that shows one block per game (cover, title, sizes, file count) and a total size estimate, and that starts clean when opened from Browse.
- G7. Popups close on an outside click, back buttons show an arrow, and a hint can live in a tooltip.
- G8. A game panel split into three action zones and a row of labelled switches.
- G9. Tabbed settings, with Wine & Proton as a Linux-only tab.

**Non-goals**
- Exact per-file sizes before a download. They would need a request per file to the file host before the user commits, which the app never makes (B3 non-goal "File sizes" stands). The estimate is the post's own figure.
- Remembering the view, the Browse tab or the settings tab across restarts.
- Other FitGirl lists (A–Z, upcoming repacks, updates digest), genre filters, bookmarks.
- Typo-tolerant or fuzzy search, or a ranking of our own on top of the site's.
- Native OS menus, user-configurable menus.
- Bulk actions for games beyond Pause, Resume and Remove (no bulk extract, schedule or play).
- Changes to the install panel's buttons (Install, Play, Check files…).
- Turning the existing `title` tooltips (full names on truncated text, shortcut hints) into the new tooltip.
- A redesign of the "Add links to <game>" dialog (adding to an existing game).
- Renaming code identifiers. `Dashboard.svelte`, the view value `"dashboard"` and the like keep their names; only what the user reads changes.

**Anti-goals**
- Any request on a keystroke, on scroll, or in the background. Opening a Browse tab loads its first page once; more pages load only on **Load more**.
- The webview naming a URL for a list. A list is an enum value; the backend owns the two list addresses.
- A new host. Everything still comes from `fitgirl-repacks.site` and the image hosts named by its posts (FR-2a).
- Webview menu items (Reload, Back, Inspect) in a release build.
- A popup that closes because a text selection was dragged past its edge.
- Emoji icons, glass, gradients, eyebrow labels, or a status colour used for navigation.

## 3. Evidence (2026-11-27, about ten requests to the site, nothing downloaded)

- **The REST search is sorted by date, not relevance.** B8 assumed "the site's own relevance order is kept", but WordPress's REST route sorts by `date` unless `orderby` is given. `GET /wp-json/wp/v2/posts?search=witcher&per_page=10&_fields=link,title` returned, in order: *Updates Digest for October 29*, *REKA*, two more digests, *The Witcher 3: Wild Hunt – Remastered*, *Train Sim World 7*, *Total War: Rome 2*… The same request with `&orderby=relevance` returned *The Witcher 3 – Remastered*, *The Witcher 3 – Complete Edition*, *Thronebreaker: The Witcher Tales*, *The Witcher: Enhanced Edition*, *The Witcher 3 – GOTY*, *The Witcher 2*, then two non-game posts and a patch. `X-WP-Total` (51) and `X-WP-TotalPages` (6) are the same with and without it.
- **Top lists.** `https://fitgirl-repacks.site/popular-repacks/` (200, 116 KB) holds three Jetpack "Top Posts" widgets, each a `div.jetpack_top_posts_widget` with an `h2.widgettitle` and `div.widget-grid-view-image > a[href][title] > img` entries in rank order:
  - "Most Popular Repacks of the Month": 50 entries, in the page content;
  - "Most Popular Repacks of the Week": 30 entries, in the content sidebar;
  - "Today's Most Popular Repacks" (`Today&#8217;s`): 10 entries, in the footer.
  `https://fitgirl-repacks.site/popular-repacks-of-the-year/` has "Top 150 Repacks of the Year" with 150 entries, and the same week and today widgets. Entry links are post URLs on the site; thumbnails are 150×200 copies on `i0.wp.com` (a host the app does not fetch from). The list pages carry no sizes or genres.
- **Ten posts by slug in one request, in list order.** `GET /wp-json/wp/v2/posts?slug=cyberpunk-2077,bloodborne,elden-ring&orderby=include_slugs&per_page=10&_fields=link,title` returned the three posts in exactly that order. So a page of ten ranked cards costs one request and carries the same body (cover, facts, links) as a search page.
- **The size is already on Browse cards, but buried.** `cardMeta` puts the repack size first in a small muted line under the title (`37.3 GB · RPG, Open world`).
- **Wine and Proton are already Linux-only in the UI and the backend.** `SettingsView.svelte` and `LaunchSettings.svelte` each test `navigator.userAgent.includes("Linux")`. `choose_runner` returns `Runner::Direct` when `is_windows`. On Windows the settings section is still titled "Windows games" and holds only "Check files after extracting".
- **The add dialog keeps its text when closed.** `PasteDialog` is always mounted; `openWith(url)` appends the URL to `text`, and only `reset()` (after an add, or when the dialog opens for another target) clears it.
- **The backend already removes a set of games.** `BulkAction::Remove { delete_files }` with `Selection::Games` exists in the queue manager. A bulk Remove for games needs no backend change.
- **The webview supports the top layer.** WebKitGTK on the owner's machine is 2.54.3; `popover` elements (top layer) are supported there and in WebView2. A modal `<dialog>` makes everything outside its own subtree inert, popovers included, so a menu used inside a dialog must live inside that dialog.
- **Post pages use the theme's standard markup.** The list page above has `header.entry-header > h1.entry-title` and `div.entry-content` (theme `twentyfourteen-fg`); posts are served by the same theme. B2 reads post links from the whole HTML page today, through `fetch_post` with its redirect checks and 4 MiB cap, and its tests (`tests/import/main.rs`) pin that path.

## 4. Approaches and decisions

| Question | Options | Picked |
|---|---|---|
| Navigation | **A.** Tabs in the top bar, Steam-style. **B.** Two tall buttons with hints at the top of the sidebar. **C.** A two-part switch under the logo. | **A (owner).** The tabs stay full size when the sidebar is a rail, which it is on My games (FR-55). B and C shrink to icons there. |
| Names | "My games" / "Browse FitGirl"; "Library" / "Store"; keep "Dashboard" / "Browse". | **My games / Browse FitGirl (owner).** |
| Selecting games | **A.** SELECT at the top right of My games (photo-gallery pattern). **B.** "Select games" in the top bar on every page. **C.** SELECT in the sidebar header. | **A (owner)**, plus bulk **Remove** and the same SELECT pattern for files (owner). |
| Browse lists | Latest, today (10), week (30), month (50), year (150). | **All five (owner).** |
| List card data | **A.** One list-page fetch, then one REST request per 10 cards by slug. **B.** Show only the list page's title and thumbnail. **C.** One post request per card. | **A (builder call).** B needs `i0.wp.com` as a new image host and has no size, which the owner asked for. C is 50 to 150 requests. |
| Right-click menu | App-drawn menu; native Tauri menu. | **App-drawn (builder call).** The native GTK menu ignores the app's palette and cannot sit inside a modal dialog. |
| Game panel | **A.** Three zones and a row of switches. **B.** Primary action and a MORE menu. **C.** An action column beside the stats. | **A (owner).** It keeps the locked "PAUSE / OPEN FOLDER / REMOVE" console look; B hides the two settings' state; C leaves the locked mockup. |
| Post facts in the add dialog | Read the post through the REST route on a cache miss (as Browse does); or keep B2's HTML page fetch and parse the card from the page's `h1.entry-title` and `div.entry-content`. | **Keep the HTML fetch (builder call).** The REST route would only find posts by the last path segment, so post URLs that import today (renamed or redirected posts, other permalink shapes) could start failing, and B2's tested redirect and size rules would be bypassed. The card parse reuses `parse_post` on the entry content, so both paths share one parser. |

## 5. Design

### 5.1 Navigation and the start view

- **Top bar** (`Header.svelte`). The left side gets a `<nav aria-label="Main">` with two buttons:
  - **MY GAMES** with a four-square grid icon;
  - **BROWSE FITGIRL** with a magnifier icon.
  The labels are in the display face, uppercase, about 16 px. Icons are 16 px inline SVG with `currentColor`, `aria-hidden="true"` and `focusable="false"`, as in B9. The active button has `aria-current="page"`, `--text` colour and a 3 px bar under it in `--text`. Inactive buttons are `--text-muted` and turn `--text` on hover. No game or status colour is used.
- The speed and active-count readout moves from the left of the top bar to the right group, before **Pause all**.
- **Which tab is active.** MY GAMES is active on the grid (`view === "dashboard"`) and on a game's page (`view === "library"`), because a game's page is inside My games. BROWSE FITGIRL is active on `"browse"`. On `"settings"` neither is active; the Settings button shows pressed, as today.
- **Clicks.** MY GAMES always shows the grid, so pressing it on a game's page goes back to the grid. BROWSE FITGIRL shows Browse; pressed while a post is open, it closes the post and returns to that tab's results.
- **Sidebar.** The Dashboard and Browse rows (and their rail icons) are removed. The sidebar is only the game list, the brand row and **+ Paste links**.
- **Start view.** `view` starts as `"dashboard"`. Selecting a game in the sidebar, or opening a card, shows that game's page, as today. Because My games collapses the sidebar (FR-55), the app opens with the sidebar as a rail; a manual expand on My games holds until the user leaves the page, as today.
- **Empty state.** With no games, My games shows `No games yet.` and two buttons: **Browse FitGirl** and **+ Paste links** (with the `Ctrl V` key cap the current empty state shows). The old empty block in the game-page area is removed. When the last game disappears while its page is open, the view goes to My games.
- **Settings return.** Closing Settings (its Close button or Esc) returns to the view that was open before it, instead of always going to a game's page.

### 5.2 Esc, step by step

One pure helper (`escapeStep`, in a `src/lib` module) decides what Esc does, in this order. The first rule that applies wins:

1. A menu or tooltip is open: it closes. Menus handle their own Esc.
2. A modal dialog is open: the dialog handles it, as today.
3. A select mode is on (games or files): the mode ends and the selection is cleared.
4. A Browse post is open, or one is opening: it closes, back to the results.
5. Settings is open: back to the view before it.
6. A game's page is open: back to My games.
7. Otherwise nothing happens. Esc never switches between My games and Browse.

### 5.3 Right-click menu

- **One component** (`ContextMenu.svelte`), drawn in the app's style, as a `popover="manual"` element so it sits in the top layer. A pure module (`src/lib/menus.ts`) builds the item list for a target. The component only places, draws and runs it.
- **Two mounts.** A modal dialog makes everything outside its own subtree inert (§3), so one global menu cannot serve a dialog. `App.svelte` mounts one instance for the page. `Modal.svelte` mounts its own instance inside its `<dialog>`, handles `contextmenu` on the dialog element itself (text-field and selected-text menus only), and stops the event there. The window listener ignores any event whose target is inside an open `<dialog>`.
- **Suppressing the default.** A `contextmenu` listener on `window` calls `preventDefault()` on every right-click, then looks for a menu target. In a dev build (`import.meta.env.DEV`), Shift+right-click is let through, so the webview's Inspect stays reachable while developing. A release build never shows the webview menu.
- **Finding the target.** Elements that offer a menu carry a `data-menu` attribute naming their kind, plus the id they need (for example `data-menu="game" data-game-id=…`). The listener walks up from the event target with `closest("[data-menu]")`. Editable fields and text selections are recognised without an attribute.
- **Items per target.** Labels are sentence case. Each item runs the same code as the visible control it mirrors, and an item whose control is hidden or disabled in the current state is left out, using the existing rules (`primaryAction`, `gameExtraction`, `fileActions`, the schedule lock, `showDeleteSwitch`, install state):
  - **Game** (sidebar row, My games card, the game page's hero): Open (not on its own page) · Play (installed, not playing) · Pause / Resume / Retry · Extract / Cancel extracting / Retry extract / Enter password · Open folder · Add links… · Copy all links · *Only download in the window* (a check item) · *Delete archives after extracting* (a check item) · Select (on cards and sidebar rows: goes to My games in select mode with this game ticked) · separator · Remove….
  - **Game in select mode** (right-click on a ticked card): the bulk actions for the selection: Pause N games · Resume N games · separator · Remove N games…. On an unticked card, the card is ticked first.
  - **File row**: the row's `fileActions` (Start, Pause, Retry, Redownload, Copy link, Replace link…, Copy error, separator, Remove…). In file select mode on a ticked row: the bulk file actions for the selection.
  - **Browse card**: View · Download… · Copy page address.
  - **Open Browse post**: Download… (when `canDownload`) · Back to results · Copy page address.
  - **Editable text field** (input, textarea): Cut · Copy · Paste · Select all. Cut and Copy are disabled without a selection. Cut and Paste are left out on read-only or disabled fields. Copy uses `api.copyText`. Paste reads `api.readClipboard`, inserts with `setRangeText(text, start, end, "end")` and dispatches an `input` event; in the add dialog's links box, a menu Paste parses at once, as a keyboard paste does.
  - **Selected text elsewhere** (for example a post's description): Copy.
  - **Anywhere else**: Paste links… · My games · Browse FitGirl · Settings · separator · Pause all · Resume all.
  - **Inside an open modal dialog**: only the text-field and selected-text menus, from the dialog's own instance. Elsewhere in a dialog nothing opens (the default is still suppressed).
- **Keyboard.** The Menu key and Shift+F10 open the menu for the focused element, placed at its bottom-left corner. Inside the menu (`role="menu"`, items `role="menuitem"` or `menuitemcheckbox` with `aria-checked`), focus starts on the first item. Up and Down move and wrap, Home and End jump, Enter or Space runs an item, and Esc closes the menu and returns focus to where it was. The menu's Esc handler calls `preventDefault()` and `stopPropagation()`, so an open dialog behind it does not also cancel and App's Esc step does not also run.
- **Closing.** The menu closes after an item runs, and on Esc, a pointer press outside it, scroll, window resize or window blur.
- **Look.** `--bg-selected` surface, 1 px `--border` (or the existing dialog edge token), items at least 32 px tall, a 1 px separator. Remove is in the same style as the remove dialog's danger button. It fades in over `--dur-fast`, and not at all under reduced motion. Placed at the pointer, then flipped or shifted to stay inside the window.

### 5.4 Popups: outside click, tooltips, back arrows

- **Outside click** (`Modal.svelte`, so every dialog gets it). A press counts as outside when `pointerdown` lands outside the dialog's box (`getBoundingClientRect`). A click on the `::backdrop` has the `<dialog>` itself as its target, as does a click on the dialog's padding, so the box test is required. The dialog then closes on the matching `pointerup` or `click` only if that also lands outside. Closing calls the same `onClose` as Esc (Modal's `cancel` handler), so each dialog behaves exactly as it does on Esc: the add dialog keeps its text, "Choose files" goes back to the add dialog, the remove and password dialogs cancel.
- The context menu and the tooltip close on an outside press as well (§5.3, below).
- **Tooltip** (new: a Svelte action `use:tooltip={text}` and a small popover element). It shows after 400 ms of hover, or at once when the control gets keyboard focus (`:focus-visible`). It hides on pointer leave, blur or Esc. It sits above the control, flips below near the top edge, and fades only when motion is allowed. The text is also in a visually hidden element referenced by `aria-describedby`, so screen readers read it without hovering. Used for hints that move off the page (§5.9). Existing `title` tooltips stay as they are.
- **Back arrows.** "Back to results" (`BrowseDetail.svelte`) and "Back" (`ChooseFiles.svelte`) get a 14 px left-arrow icon before the text: inline SVG, `currentColor`, `aria-hidden`, a `--sp-2` gap, the B9 pattern. The text stays.

### 5.5 Browse: tabs, top lists, skeletons, sizes

**Tabs.** Across the top of Browse, in the display face: **LATEST · TOP TODAY · TOP THIS WEEK · TOP 50 THIS MONTH · TOP 150 THIS YEAR**. The search field and Search button sit to the right on the same row and wrap below on a narrow window. The tabs use the WAI-ARIA tabs pattern (`role="tablist"`, Left/Right/Home/End, automatic activation), with the same look as the top bar's tabs.

- A search shows its results as a sixth, temporary tab at the end, **RESULTS FOR "query"**, with a × button. The × clears the search and returns to the tab that was open before.
- Each tab keeps its own cards, page count, error and scroll position in `browseStore` for the app run. Switching tabs costs nothing once a tab is loaded.
- Browse opens on Latest the first time, and on the last tab used after that (same app run).
- Opening a tab for the first time loads its page 1. Nothing else loads without **Load more**.
- The status line under the tabs says what is shown: `Latest repacks`, `Top 50 repacks this month`, `12 results for "witcher"`, and so on. List tabs name the list, not a count, because skipped posts can make the cards fewer than the entries.
- **Short and empty lists.** A page with fewer than ten cards shows what it has; **Load more** stays while `page < total_pages`. A list with no entries, or a first page with no cards, shows `This list is empty right now.` A list missing from its page (`BadResponse`) shows the error line with **Try again**, as any failed load does.

**Top lists** (backend, `crates/fitgal-core/src/browse/` and `import/fetcher/browse.rs`):
- `TopList` enum: `Today`, `Week`, `Month`, `Year` (serde `snake_case`).
- Source pages: `Today`, `Week` and `Month` come from `/popular-repacks/`; `Year` from `/popular-repacks-of-the-year/`. Their URLs are built like `rest_posts_url` (the test origin when set, else `SITE_ORIGIN`), fetched through the same trusted `PageFetcher` client and check, under the same `Semaphore(1)`, with the 4 MiB page body cap.
- **Parsing** (pure, `browse/lists.rs`, using `scraper`): every `div.jetpack_top_posts_widget` is read, and its list is named by its `.widgettitle` text, case-insensitively: it contains `today` → Today, `week` → Week, `month` → Month, `year` → Year. Each entry is a `div.widget-grid-view-image a[href]`, in document order:
  - the `href` must pass `check_page_trusted` and have `page_kind == Post`, else the entry is skipped;
  - a URL already seen in the same list is skipped;
  - at most 200 entries per list.
  A source page parses into all the lists it holds. If the wanted list is missing, the result is `ImportError::BadResponse`.
- **List cache**: source page → parsed lists, 10 minutes, so Today, Week and Month together cost one page fetch.
- `PageFetcher::top_list(list: TopList, page: u32) -> Result<ListPage, ImportError>`:
  - 10 entries per page, so page `p` is entries `10(p-1)` to `10p-1`. A page past the end is an empty `ListPage`.
  - One REST request: `/wp-json/wp/v2/posts?slug=<s1>,<s2>,…&orderby=include_slugs&per_page=10&_fields=id,link,date,title,content`, built with `query_pairs_mut`. Each slug is the entry URL's last path segment (`last_segment`).
  - The reply is handled exactly as a search reply: link trust checked, bodies into the post cache, images into the registry, cards parsed off the async worker. A post missing from the reply, or not a game, is skipped. The other cards keep their **rank**, which is their 1-based position in the list.
  - `ListPage { hits: Vec<ListHit>, page, total_pages, total }` with `ListHit { rank: u32, card: PostCard }`. `total` is the number of entries and `total_pages = ceil(total / 10)`.
  - Hydrated pages are cached as `(list, page)`, 10 minutes, at most 30 entries.
- Command `browse_list(list: TopList, page: u32) -> ListPage`: `page` must be 1 to 20, else an `AppError`. The command is added to `COMMANDS` in `src-tauri/build.rs` and to `generate_handler!` in `main.rs`, and `allow-browse-list` to `capabilities/default.json`.
- Requests: opening a top tab costs 2 requests the first time (list page + 10 posts), 1 when its source page is cached, and each **Load more** costs 1.

**Skeletons.**
- Skeleton cards get a shimmer: a soft highlight band that moves across each card (about 1.2 s per pass, `--surface` tones, no colour). It is static under reduced motion.
- They show on a tab's first load (8 cards), while a search runs, and as 4 extra cards after the grid while **Load more** runs.
- Opening a post shows a skeleton of the detail header (cover block, title bar, facts lines) in place of `Opening post…`. The screen-reader status text stays.

**Sizes.**
- **Card**: the repack size is a solid chip at the bottom-left of the cover, for example `from 37.3 GB` (the text as the post writes it, brackets already removed). It is in tabular numbers, on `--bg` at full opacity with `--text`. There is no chip when the post has no size. The muted line under the title keeps genres and `Selective`, no longer the size. Top-list cards also show their rank as a chip at the top-left (`#1`).
- **Post**: the repack size is shown in the display face at the same height as **Download**, next to it (`37.3 GB`, with `from` in a smaller line when present). The facts list keeps both sizes.

### 5.6 Search order

`PageFetcher::search` adds `orderby=relevance` when the query is not empty. "Latest" (empty query) keeps the default date order. Nothing else changes: posts that are not games are still dropped, and the cache key is unchanged (the cache lives in memory, so no old entry survives an upgrade).

### 5.7 Select mode and bulk Remove

**Games, on My games.**
- A toolbar row above the grid holds `N games` on the left and **SELECT** on the right (outlined; its label becomes **DONE** in the mode).
- In select mode:
  - every card shows a 20 px check box at its top-left;
  - Play and the hover lift are off, and clicking anywhere on a card ticks or unticks it;
  - Enter or Space on a focused card does the same, and Shift+click ticks a range (`applyClick` from `checks.ts`);
  - a bar pinned to the bottom of the main area shows `N selected` (or `Nothing selected`), **SELECT ALL** / **SELECT NONE** (per `allState`), **PAUSE** and **RESUME** (shown per `gameBulk`), **REMOVE…** and **DONE**. The actions are disabled while nothing is ticked.
- The mode ends on DONE, Esc, or leaving My games, and the selection is cleared. Games that leave the list drop out of the selection (`prune`).
- **Sidebar.** The game rows lose their check boxes. The select-all box in the brand row and the sidebar's bulk bar are removed; their state and handlers move to My games.
- **Bulk Remove** (reverses the bulk-actions spec's non-goal "Bulk REMOVE of games", owner 2026-11-27). `RemoveDialog` gains a game-set request:
  - title `Remove 3 games?`;
  - the check box `Also delete downloaded files`, unchecked on every open;
  - when any of the games has library state (`libraryHasState`), the note `2 of them are in the library: removing forgets their play time and chosen executable. Install folders are never touched.`;
  - Cancel has focus first.
  Confirming calls `api.bulkAction({ remove: { delete_files } }, { games })` once. The mode ends after a successful remove.

**Files, in a game's file list.**
- The FILES header gets **SELECT** / **DONE**. Outside the mode, rows show no check box and the select-all box is hidden.
- In the mode, the boxes show, clicking a row ticks it, Shift+click ticks a range, and the existing file bulk bar shows, unchanged: its actions come from `fileBulk` (which already includes Remove) and its Remove keeps today's file-set wording in `RemoveDialog`. Only the gate (shown in the mode only) is new.
- The mode ends on DONE, Esc, or switching games.

### 5.8 Add links: clean start, one block per game, size estimate

**Clean start from Browse.** `openWith(url)` calls `reset()` before it sets the text, so the dialog holds only the post being downloaded: no earlier text, rows, name, folder, choices or schedule switch. This applies to **Download** on a post and **Download…** in a card's menu. Every other way in (Paste links, Ctrl+V, Import .txt, ADD LINKS on a game) keeps today's behaviour. B8's sentence "an already-open dialog keeps its text (the URL is appended)" is dropped.

**Post facts for the dialog.**
- `PageFetcher::fetch_post` (B2) keeps its sources: the post cache when the post was browsed, else the HTML page with B2's redirect checks and size cap. It now also returns the post's card:
  - from the cache: `parse_post` on the cached REST body and title, as Browse does;
  - from the HTML page: `parse_post(url, title, date, content)` where `title` is the text of the first `h1.entry-title`, `date` the first 10 characters of the first `time.entry-date`'s `datetime` attribute (empty when absent), and `content` the inner HTML of the first `div.entry-content`. A page without `div.entry-content` has no card; its links are still read from the whole page, as today.
  The card's cover and screenshots go into the image registry, so `browse_image` can load the cover. When the post lists no links and its paste is read, the card is still the post's.
- The `fetch_page` command returns `PageReply { page: FetchedPage, card: Option<PostCard> }`. Pastes have no card. `FetchedPage` and `links.rs` do not change.
- The dialog keeps `cards: Map<page URL, PostCard>` beside `known`, cleared by `reset()`.

**Blocks.** After parsing, the rows list is replaced by one block per `BatchGroup`, in `groups` order. A group finds its card through `origin_url`.
- **Header**: the cover (2:3, 56 px wide, `Cover.svelte`, the generated cover until or instead of the picture) and the title in the display face. The picture loads through `browseStore.image(url)` and is read from `browseStore.images`. The store is one app-wide instance, so its 3-at-a-time image queue is shared with Browse, and a cover is requested only for a block that is on screen in the open dialog. The title is the card's title, else the group's `suggested_name`, else `Loose links`.
- **Facts line**: `Repack from 37.3 GB · Original 65.4 GB · 63 files`. A missing part is left out. With no repack size the line reads `Size unknown · 63 files`.
- **Page state** goes in the block header: `Reading the post…` while fetching, or the failure message with **Retry**.
- **Files**: a `<details>` titled `63 files`, closed by default, holds the accepted rows (`✓ ok` and the file name) as today.
- While a page is still being read and no group exists for it yet, a placeholder block shows a skeleton cover, the page address and `Reading the post…`.
- Rejected and duplicate rows go in a final block, **Not added**, always open, with their reasons as today.
- With one game, the Name and Folder fields stay under its block, as today. With several, the "These links are N games: …" line is removed, because the blocks say it.

**Size estimate.** A pure helper (`src/lib/size.ts`) reads FitGirl size text:
- `parseSize("from 37.3 GB")` returns `{ bytes, atLeast: true }`. It accepts the first `<number> <KB|MB|GB|TB>` in the text, case-insensitive, with `,` or `.` as the decimal mark. Units are decimal (1 GB = 10⁹ B), the same as `formatBytes`, so `37.3 GB` formats back to `37.3 GB`. Text it cannot read gives `null`.
- `sizeTotal(cards)` sums what it can read.

The line above the buttons then reads:
- `About 52.1 GB to download` when every size was read and none is "from";
- `At least 52.1 GB to download` when any is "from";
- `… plus 1 game of unknown size` appended when some have no size;
- nothing when no size is known.

**Review screen** (`ChooseFiles.svelte`). Each game's `<h3>` becomes the same header (cover, title, facts line), and the footer shows the same total. When the user unticks files, the line adds `(N files left out, so less than this)`: the post only gives the whole repack's size.

### 5.9 Game panel actions

The `files.length > 0` branch of `FocusPanel.svelte` gets two rows. The no-files branch (REMOVE only) and `InstallPanel` are unchanged.

- **Row 1, actions, in three zones**:
  1. **Main**: SHOW BROWSER (amber, while waiting), the primary button (PAUSE / RESUME / RETRY), and the extraction button.
     - The primary button is 40 px tall, filled in the game colour, with a solid pause, play or retry glyph before the label.
     - The extraction button keeps today's rule: filled unless it is CANCEL EXTRACTING.
  2. **Everyday**, after a 1 px divider: OPEN FOLDER (folder icon), ADD LINKS (plus icon), COPY ALL LINKS (two-sheets icon; COPIED for 1.5 s, as now). Each has a 14 px icon and the B9 icon rules.
  3. **Remove**, pushed to the far right (`margin-left: auto`): REMOVE with a bin icon. It has the neutral outline at rest and the remove dialog's danger style on hover and focus.
  The zones wrap as whole groups on a narrow window, keeping 32 px minimum targets.
- **Row 2, settings**, under a hairline (`--border`): two labelled switches (`<button role="switch" aria-checked>`, 32 px tall target, in the game colour when on):
  - **Only download in the schedule window** followed by the window text (`00:00–05:00`, tabular numbers, muted). It is disabled under the existing lock rule, and the `Turn on the download window in Settings first` line stays visible under the row when locked, because it explains a disabled control.
  - **Delete archives after extracting**, shown under the existing `showDeleteSwitch` rule. The line `Permanently deletes the archive files once extraction succeeds.` is removed from the page and becomes this switch's tooltip (§5.4). When the switch is on, a compact `<select>` with **After all extraction** / **After each archive set** sits next to it. It replaces the "Delete archives" fieldset and radio group and calls the same command.
- The context menu offers the same actions (§5.3).

### 5.10 Settings: tabs, and Wine & Proton on Linux only

- **Tabs** across the top of the settings view, the same look as the Browse tabs and the WAI-ARIA tabs pattern:
  - **DOWNLOADS**: Concurrent downloads, Download root, Notifications;
  - **SCHEDULE**: the download window;
  - **BROWSER**: wait time, browser path, Show browser;
  - **EXTRACTION**: extract target, and **Check files after extracting** (moved here from "Windows games");
  - **WINE & PROTON**: Wine folder, Proton folder. Shown on Linux only.
- The "Windows games" heading is removed. On Windows there are four tabs.
- **One form, one Save.** All panels stay in the DOM (inactive ones `hidden`), and the Save bar is pinned under the panels, always visible. A tab whose fields differ from the saved values shows a small dot after its label. A pure `dirtyTabs(settings, baseline)` maps each field to its tab and reuses the comparison `settingsDirty` makes.
- The view opens on the tab used last in this app run, DOWNLOADS the first time. At the default window size (1100×760) no tab needs to scroll.
- **One platform test.** `src/lib/platform.ts` exports `onLinux`, read from the user agent as today. `SettingsView.svelte` and `LaunchSettings.svelte` import it instead of each keeping its own copy. The runner scan still runs only on Linux. A game's run settings (`LaunchSettings`) already hide the runner and prefix choices off Linux; that stays.

### 5.11 Contract summary

| Change | Where |
|---|---|
| `orderby=relevance` on non-empty search | `PageFetcher::search` |
| `TopList`, `ListPage`, `ListHit`; list parser; `top_list`; list and list-page caches | `browse/`, `import/fetcher/browse.rs` |
| `browse_list(list, page)`; `allow-browse-list` | `commands.rs`, `main.rs`, `capabilities/default.json`, `api.ts` |
| `fetch_post` also returns the post's card (cache body, or the HTML page's `h1.entry-title`, `time.entry-date`, `div.entry-content`); `fetch_page` returns `PageReply { page, card }` | `import/fetcher.rs`, `browse/parse.rs` (if a helper is needed), `commands.rs`, `api.ts` |
| Removed: sidebar nav rows and check boxes, the add dialog's "These links are N games" line, the delete-archives hint line and fieldset, the "Windows games" section, the game-page empty state, two `onLinux` copies | frontend |

## 6. Tests

**Rust**
- `browse/lists.rs` (pure, fixtures `crates/fitgal-core/tests/fixtures/browse-popular.html` and `browse-popular-year.html`). The builder saves them once from the real pages (2 requests; the markup in §3 was observed on 2026-11-27) and trims them to the widgets with a few entries each, plus one off-host and one duplicate entry added by hand:
  - the month page gives Today, Week and Month in order with their trimmed counts;
  - the year page gives Year;
  - an off-host or non-post `href` is skipped;
  - a duplicate is skipped;
  - a page without the wanted widget is `BadResponse`;
  - entities in titles are decoded.
- `PageFetcher` with wiremock (`with_rest_origin` and `with_check` as the B8 tests do):
  - `top_list(Month, 1)` makes one GET of the list page and one REST GET whose query has `slug` (10 slugs, in rank order), `orderby=include_slugs`, `per_page=10` and `_fields`;
  - hits come back in rank order with ranks 1 to 10;
  - a slug missing from the reply is skipped and the others keep their rank;
  - page 2 after page 1 makes no second list-page request;
  - Today after Month makes no list-page request;
  - a page past the end is empty with no REST request;
  - a 302 from the list page to an untrusted host stops with `Untrusted`.
- Search: a non-empty query sends `orderby=relevance`; the empty query does not.
- `fetch` of a post URL (fixture `post-page.html`: one real post page saved once and trimmed to `h1.entry-title`, `time.entry-date`, and a `div.entry-content` with the facts paragraph, the cover and a short FuckingFast list):
  - returns the links as today, plus a card with the title, the repack and original sizes and the cover;
  - registers the cover, so `image` fetches it;
  - after a search, makes no request and returns the card from the cached body;
  - a post whose body lists no links follows its paste as before and keeps the post's card;
  - a page without `div.entry-content` returns its links and no card;
  - a paste URL returns no card.
  The existing B2 tests in `tests/import/main.rs` stay as they are and pass.
- `commands.rs`: `browse_list` refuses page 0 and page 21; `fetch_page` keeps refusing an untrusted URL without a request.

**Frontend (vitest, pure modules)**
- `menus.ts`:
  - a downloading game gets Pause, not Resume;
  - a paused game gets Resume;
  - an installed game gets Play, and a playing one does not;
  - a locked schedule leaves out the schedule item;
  - a game page leaves out Open;
  - select mode gives the bulk items with the count;
  - a file's items follow `fileActions`;
  - a text field without a selection disables Cut and Copy, and a read-only field leaves out Cut and Paste;
  - inside a dialog only text items appear.
- `size.ts`: `from 37.3 GB`, `850 MB`, `1.2 TB`, `37,3 GB`, junk and empty text; the total with all known sizes, with one `from`, and with one unknown.
- `escapeStep`: each rule of §5.2, and that Esc on My games or Browse with nothing open does nothing.
- `dirtyTabs`: one field changed marks only its tab; a reverted field clears it.
- Browse tab state: switching tabs keeps each tab's hits; a search adds the results tab and its × returns to the tab before; `statusLine` for each list.
- `cardMeta` no longer includes the size (its tests change with it).

No component tests: the repo has no component test setup, as B9 noted.

**By hand** (AGENTS.md "UI"; the `impeccable` skill is not installed, so this checklist stands in for it):
- colours only from tokens;
- no glass, gradient, emoji or eyebrow label;
- focus rings visible on the tabs, the SELECT button, cards in select mode, the switches, menu items and the dialog blocks;
- targets at least 32 px;
- reduced motion removes the shimmer, the menu and tooltip fades and the card lift;
- the tooltip is read by a screen reader via `aria-describedby`;
- an outside click on each of the four dialogs does what Esc does, and a text selection dragged out of the add dialog does not close it.

**Live check** (`pnpm tauri dev`, owner data backed up first and restored after):
1. The app opens on My games.
2. Each Browse tab loads.
3. A search for "witcher" puts Witcher games first.
4. Download from a post opens a clean dialog with the game's block, cover and size.
5. Two post URLs pasted together show two blocks and a total.
6. Right-click works on a game, a file, a card, a text field and empty space.
7. Bulk Pause and Resume work on two games. Bulk Remove is tested on two throwaway games added from a small batch, with the files kept on disk.

Nothing is downloaded beyond what the owner already allows (AGENTS.md rule 7). The site gets one request per tab opened and per search.

## 7. Requirements updates

- §11.1: new **B11 — UX feedback round (owner, 2026-11-27)**, listing §1's nine items, "Specified" with this spec's path.
- **FR-53**: the app starts on the Dashboard, named **My games** in the UI and entered from a top-bar tab (no sidebar entry). Replaces "the library view stays the default at start".
- **FR-55**: the rail keeps the cover tiles and status marks; the navigation entries are in the top bar.
- **FR-56**: the entry is the top-bar tab **Browse FitGirl**. Browse has tabs Latest, Top today, Top this week, Top 50 this month, Top 150 this year, and a results tab for a search. Search results are in the site's relevance order. Each card shows its repack size as a chip. Loading shows animated skeletons.
- **FR-57**: Download opens a cleared add dialog. The post shows its repack size beside Download.
- **FR-58**: adds the two list pages (`/popular-repacks/`, `/popular-repacks-of-the-year/`), cached 10 minutes, and one REST request per ten list cards.
- **FR-2a**: browsing also reads the two list pages (same host).
- New:
  - **FR-59** Right-click menu;
  - **FR-60** Select mode and bulk Remove of games;
  - **FR-61** Add dialog game blocks and size estimate;
  - **FR-62** Tabbed settings with Wine & Proton on Linux only;
  - **FR-63** Popups close on an outside click, back arrows, tooltips;
  - **FR-64** Game panel action zones and switches.
- `docs/specs/2026-11-26-bulk-actions-design.md` gets one line under its non-goals: bulk Remove of games is now in B11.

## 8. Decisions on the owner's behalf

- The list cards come from one list-page fetch plus one REST request per ten cards (§4).
- The right-click menu is drawn by the app, not the OS (§4).
- B2 keeps its HTML page fetch and reads the card from the page (§4).
- Clicking outside does what Esc does in each dialog (§5.4).
- The tooltip is app-drawn, with a 400 ms hover delay, and shows at once on keyboard focus (§5.4).
- A dialog has its own menu instance; only text menus open inside dialogs (§5.3).
- Short, empty and missing lists: what shows, and the list status line names the list instead of a count (§5.5).
- The rank chip on top-list cards (§5.5).
- `browse_list` pages are capped at 20, to cover the 150-entry year list with room to spare (§5.5).
- Settings Close returns to the previous view (§5.1).
- My games' empty state has two buttons (§5.1).
- The speed readout moves to the right of the top bar (§5.1).
- The tab grouping in Settings, with Notifications under Downloads (§5.10).
- The schedule-lock line stays visible because it explains a disabled control (§5.9).
- The estimate wording, "About" or "At least", with a note when files are left out (§5.8).

## 9. Left to the builder

- File and type names inside `browse/`, the exact CSS within the tokens, the icon drawings, and the shimmer's look.
- Whether the header tabs and the Browse and Settings tabs share one component or one CSS pattern. They must look the same.
- How `browseStore` holds per-tab state.
- Whether `top_list` shares code with `search_inner` or calls a common helper, as long as the reply handling is the same.
