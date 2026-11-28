# B11 UX Feedback Round Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship the owner's B11 feedback round:
- top-bar navigation that opens on My games;
- an app-drawn right-click menu;
- Browse top-list tabs, sizes and skeletons;
- relevance-ordered search;
- select modes with bulk Remove;
- a clean, per-game add dialog with size estimates;
- outside-click popups, tooltips and back arrows;
- a zoned game panel;
- tabbed settings with Wine & Proton on Linux only.

**Architecture:**
- **Backend.** Three small additions: `orderby=relevance` on search; a top-list parser and `top_list` fetcher behind a new `browse_list` command; and a post card returned next to B2's imported links. Each follows the B8 fetcher rules (trusted client, `Semaphore(1)`, 10-minute caches, image registry).
- **Frontend.** Pure helpers come first, each with its vitest file: `nav.ts`, `menus.ts`, `size.ts`, `settingsTabs.ts`, `select.svelte.ts`. The Svelte components only wire them up. No component tests exist in this repo.

**Tech Stack:** Rust stable, `scraper`, `wiremock`, Tauri 2, Svelte 5 runes, TypeScript strict, vitest.

**Spec:** `docs/specs/2026-11-27-ux-feedback.md`. Executors read it with this plan; section numbers below (§5.x) point into it.

## Global Constraints

- Branch `feature/ux-feedback` (from `develop`). Never commit `AGENTS.md`, `CLAUDE.md`, `.claude/`, `.trail/`, `.mcp.json`, `graphify-out/`, `.superpowers/`, `guide.html`. Check `git status` before each commit and stage paths explicitly.
- Never name the private reference in code, comments, docs or commit messages (the `.githooks/` hook enforces it).
- After every commit, append one line to `.superpowers/guide-backlog.md` (gitignored): `2026-11-27 · <short sha> · <files/symbols> · <what to teach> (§ guide section)`. Do not edit `guide.html`.
- Rust:
  - `cargo fmt`, `cargo clippy --all-targets -- -D warnings` clean;
  - no `unwrap`/`expect` outside tests and startup; `thiserror` errors; `tracing` logs that never carry a query, post path or image address;
  - every new module starts with a `//!` doc, and every public item gets `///`.
- Svelte/TS: strict TS, `pnpm check` clean, no UI kit or icon library, plain CSS with tokens from `src/styles/tokens.css`. Icons are inline SVG with `currentColor`, `aria-hidden="true"` and `focusable="false"`. No emoji, glass, gradients or eyebrow labels.
- Colours: amber only for "waiting for you"; muted red only for errors and the existing danger style; status colours only on status marks; navigation uses `--text` / `--text-muted`.
- Motion: every animation (shimmer, fades, lifts) is off under `prefers-reduced-motion` (`prefersReducedMotion()` in `src/lib/motion.ts`, or the CSS media query).
- Targets are at least 32 px tall. A focus ring is visible on every new control.
- Network: only `fitgirl-repacks.site` and the image hosts its posts name. The only live requests allowed while building are the three fixture saves (Tasks 2 and 4). Nothing is downloaded (AGENTS.md rule 7).
- Size units are decimal (1 GB = 10⁹ B), as in `formatBytes`.
- User-facing names: **My games**, **Browse FitGirl**. Code identifiers (`Dashboard.svelte`, view `"dashboard"`) keep their names.
- Commands:
  - Rust (whole workspace) from the repo root: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`;
  - frontend: `pnpm check && pnpm test`;
  - one Rust integration test: `cargo test -p fitgal-core --test import <name>`;
  - one Rust unit test: `cargo test -p fitgal-core <path>`;
  - app command tests: `cargo test -p fitgal-dl <name>`;
  - one vitest file: `pnpm vitest run src/lib/<file>.test.ts`.

## Review Focus

1. **A right-click inside an open dialog** (the add dialog's links box). The menu appears, its items can be clicked, and Esc closes only the menu, not the dialog. Owned by Task 13. Its manual check step covers the inert-dialog case, and `menus.test.ts` pins "inside a dialog only text items".
2. **A text selection dragged from inside the add dialog to the backdrop.** The dialog stays open. Owned by Task 5: `outsideClick.test.ts` pins "press inside, release outside does not close".
3. **Unusual FitGirl size text** (`~4 GB`, `1,06 GB`, `37.3 GB (31 GB with selective)`, `from 2 GB up to 3 GB`, empty). The estimate reads the first number and unit, or reports the size as unknown. It never shows `NaN` and never shows 0 GB. Owned by Task 12: `size.test.ts` cases.
4. **Browse Download while the add dialog still holds an earlier batch, with "Choose files" state.** The dialog opens with only the new post: no old rows, unchecked set, name, folder or schedule switch. Owned by Task 12: a manual check step, plus the `reset()` call order pinned in its code step.
5. **Games disappearing while in select mode** (removed elsewhere, or by the bulk Remove itself). The selection prunes, the bar count follows, and bulk Remove sends only the ids still present. Owned by Task 6: `select.test.ts` "prune drops gone games and the count follows".

## Order of work

Tasks in one wave share no file and run in parallel. Each "after" note is a true dependency (a shared interface or a shared file):

- **Wave 1:** Task 1, Task 2, Task 5.
- **Wave 2:** Task 3 (after 1 and 2: `fetcher/browse.rs`), Task 6.
- **Wave 3:** Task 4 (after 3: `commands.rs`, `api.ts`), Task 7 (after 6), Task 8 (after 6: `Sidebar.svelte`, `App.svelte`, `select.svelte.ts`).
- **Wave 4:** Task 9 (after 8: tab CSS), Task 10 (after 5: tooltip), Task 11 (after 3 and 8), Task 12 (after 4).
- **Wave 5:** Task 13 (after 5 through 12: it touches their components).
- **Wave 6:** Task 14.

---

### Task 1: Search in relevance order

**Files:**
- Modify: `crates/fitgal-core/src/import/fetcher/browse.rs` (`search_inner`, around lines 240-250)
- Test: `crates/fitgal-core/tests/import/browse.rs`

**Interfaces:**
- Consumes: nothing new.
- Produces: no signature change.

- [ ] **Step 1: Write the failing tests.** Both mirror the existing search tests' mock setup: `SEARCH_JSON` body, plus `x-wp-total` and `x-wp-totalpages` headers.
  - `a_search_asks_for_relevance_order`: the mock matches `query_param("search", "witcher")` and `query_param("orderby", "relevance")`, and `.expect(1)`. `fetcher_for(&server).search("witcher", 1)` is `Ok`.
  - `the_latest_posts_keep_date_order`: the mock matches `query_param_is_missing("orderby")`, `.expect(1)`. `search("", 1)` is `Ok`.
- [ ] **Step 2: Run `cargo test -p fitgal-core --test import relevance` and `... latest_posts_keep`.** Expected: the first FAILS (no mock matched / request count 0), the second passes.
- [ ] **Step 3: In `search_inner`, inside the `if !query.is_empty()` block, append `("orderby", "relevance")` after `search`.** Add a doc line on `search` saying a query is ordered by relevance and the latest posts by date.
- [ ] **Step 4: Run both tests.** Expected: PASS.
- [ ] **Step 5: Commit** `crates/fitgal-core/src/import/fetcher/browse.rs crates/fitgal-core/tests/import/browse.rs` with `fix(browse): ask the site for relevance order on search`.

### Task 2: Top-list parser

**Review:** per-task — security (links read from a fetched page become request targets)

**Files:**
- Create: `crates/fitgal-core/src/browse/lists.rs`
- Modify: `crates/fitgal-core/src/browse/mod.rs` (declare `mod lists;`, re-export)
- Create: `crates/fitgal-core/tests/fixtures/browse-popular.html`, `crates/fitgal-core/tests/fixtures/browse-popular-year.html`

**Interfaces:**
- Produces (re-exported from `fitgal_core::browse`):
  - `pub enum TopList { Today, Week, Month, Year }`: `Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize`, `#[serde(rename_all = "snake_case")]`.
  - `pub enum ListSource { Popular, PopularYear }`: `Debug, Clone, Copy, PartialEq, Eq, Hash`.
    - `impl TopList { pub fn source(self) -> ListSource }`: Today, Week and Month map to `Popular`, Year to `PopularYear`.
    - `impl ListSource { pub fn path(self) -> &'static str }`: `"/popular-repacks/"` or `"/popular-repacks-of-the-year/"`.
  - `pub struct ListEntry { pub url: url::Url, pub title: String }`: `Debug, Clone, PartialEq, Eq`.
  - `pub fn parse_lists(html: &str) -> Vec<(TopList, Vec<ListEntry>)>`, in document order of the widgets.
  - `pub const MAX_LIST_ENTRIES: usize = 200`.

- [ ] **Step 1: Save the fixtures (2 live requests, allowed by the spec).**
  - Fetch each page once with User-Agent `FitGal-DL/0.1`: `curl -sS -A 'FitGal-DL/0.1' https://fitgirl-repacks.site/popular-repacks/` and `.../popular-repacks-of-the-year/`.
  - Trim each to a minimal HTML document that keeps every `div.jetpack_top_posts_widget` with its `h2.widgettitle` and its first 4 `div.widget-grid-view-image` entries (`a[href][title] > img`), unchanged.
  - By hand, add to the month widget of `browse-popular.html` one entry linking `https://example.com/evil/`, and one entry repeating the month widget's first link.
  - Keep `Today&#8217;s Most Popular Repacks` as the site wrote it.
- [ ] **Step 2: Write the failing unit tests** in `lists.rs` `#[cfg(test)] mod tests`, reading the fixtures with `include_str!("../../tests/fixtures/…")`:
  - `the_popular_page_gives_today_week_and_month`: the lists come back as `[Today, Week, Month]` in the order the widgets appear in the trimmed file, and each has 4 entries. The month list has the 4 kept entries, without the evil one and without the duplicate.
  - `the_year_page_gives_the_year_list`: some entry is `(TopList::Year, entries)` with 4 entries.
  - `an_entry_off_the_site_is_skipped` and `a_repeated_entry_is_skipped` (both on the month list).
  - `entities_in_titles_are_decoded`: a hand-written widget whose title attribute is `Marvel&#8217;s Spider-Man` gives `Marvel’s Spider-Man`.
  - `a_page_without_widgets_gives_no_lists`: `parse_lists("<html></html>")` is empty.
  - `entries_stop_at_the_cap`: a generated widget with 250 entries gives 200.
  - `ranks_follow_document_order`: the first entry's URL equals the first `href` in the month widget.
- [ ] **Step 3: Run `cargo test -p fitgal-core browse::lists`.** Expected: FAIL (module missing).
- [ ] **Step 4: Implement `parse_lists`.** Use `scraper` selectors for `div.jetpack_top_posts_widget`, `.widgettitle` and `div.widget-grid-view-image a[href]`.
  - Name a widget by its lowercased title text: `today`, else `week`, else `month`, else `year`. A widget matching none is ignored.
  - An `href` must pass `trust::check_page_trusted` and `import::fetcher::page_kind(..) == Some(PageKind::Post)`.
  - Drop duplicate URLs within a list.
  - Take `title` from the `title` attribute (decoded by the parser), falling back to the anchor's text.
  - `//!` doc: the list pages' widget markup, and that the entries are later request targets, hence the trust check.
- [ ] **Step 5: Run the tests.** Expected: PASS. Then run `cargo clippy -p fitgal-core --all-targets -- -D warnings`.
- [ ] **Step 6: Commit** the module, `mod.rs` and both fixtures with `feat(browse): parse the site's top-list widgets`.

### Task 3: Top lists over the network, `browse_list` command

**Review:** per-task — security (new command input; fetched links become requests)

**Files:**
- Modify: `crates/fitgal-core/src/browse/model.rs` (add `ListHit`, `ListPage`)
- Modify: `crates/fitgal-core/src/browse/cache.rs` only if a capacity constant is added
- Modify: `crates/fitgal-core/src/import/fetcher/browse.rs` (caches, `top_list`)
- Modify: `src-tauri/src/commands.rs` (`browse_list`, `checked_list_page`), `src-tauri/src/main.rs` (`generate_handler!`), `src-tauri/build.rs` (`COMMANDS`), `src-tauri/capabilities/default.json` (`allow-browse-list`)
- Modify: `src/lib/api.ts` (types and `browseList`)
- Test: `crates/fitgal-core/tests/import/browse.rs`, `src-tauri/src/commands.rs` tests

**Interfaces:**
- Consumes: Task 2's `TopList`, `ListSource`, `ListEntry`, `parse_lists`.
- Produces:
  - Rust: `pub struct ListHit { pub rank: u32, pub card: PostCard }` and `pub struct ListPage { pub hits: Vec<ListHit>, pub page: u32, pub total_pages: u32, pub total: u32 }`, both `Debug, Clone, PartialEq, Serialize`.
  - Rust: `PageFetcher::top_list(&self, list: TopList, page: u32) -> Result<ListPage, ImportError>`.
  - Command `browse_list(list: TopList, page: u32) -> Result<ListPage, AppError>`.
  - TS: `export type TopList = "today" | "week" | "month" | "year"`, `export interface ListHit { rank: number; card: PostCard }`, `export interface ListPage { hits: ListHit[]; page: number; total_pages: number; total: number }`, and `export const browseList = (list: TopList, page: number): Promise<ListPage> => invoke("browse_list", { list, page })`.

- [ ] **Step 1: Write the failing wiremock tests** in `tests/import/browse.rs`.
  - Setup: serve `browse-popular.html` at `/popular-repacks/` and `browse-popular-year.html` at `/popular-repacks-of-the-year/`. Build each REST reply with a helper that returns one post object (`link`, `date`, `title.rendered`, and a `content.rendered` holding a facts paragraph `Repack Size: 1 GB`) for each slug asked.
  - `a_top_list_page_is_one_list_fetch_and_one_post_request`:
    - `top_list(TopList::Month, 1)`;
    - the list page mock `.expect(1)`;
    - the REST mock matches `query_param("orderby", "include_slugs")`, `query_param("per_page", "10")`, `query_param("_fields", "id,link,date,title,content")` and `query_param("slug", "<the 4 month slugs joined by ','>")`, `.expect(1)`;
    - hits have ranks `[1, 2, 3, 4]` in fixture order; `total == 4`, `total_pages == 1`.
  - `a_post_missing_from_the_reply_keeps_the_others_ranks`: the REST reply omits slug 2; ranks are `[1, 3, 4]`.
  - `today_after_month_fetches_no_list_page_again`: list page `.expect(1)` across both calls.
  - `the_second_page_reuses_the_list`: build a fixture variant in the test with 12 month entries; page 2 has ranks 11 and 12; the list page is requested once.
  - `a_page_past_the_end_is_empty_without_a_post_request`: page 2 of the 4-entry list gives empty `hits`; the REST mock `.expect(0)`.
  - `a_missing_list_is_a_bad_response`: serve `<html></html>`; the result is `Err(ImportError::BadResponse)`.
  - `a_list_page_redirect_to_an_untrusted_host_is_refused`: a 302 to `https://example.com/` gives `Err(ImportError::Untrusted { .. })`, and the target gets no request.
  - `page_zero_and_twenty_one_are_not_found`: both `Err(ImportError::NotFound)` with no request.
  - In `commands.rs` tests: `browse_list_refuses_page_zero_and_21` mirrors `browse_search_refuses_page_zero_and_501` against a `checked_list_page(page: u32) -> Result<u32, AppError>` helper.
- [ ] **Step 2: Run `cargo test -p fitgal-core --test import top_list` (and the other names).** Expected: FAIL (no method).
- [ ] **Step 3: Implement.**
  - **Caches** in `Caches`: `lists: TtlCache<ListSource, Arc<Vec<(TopList, Vec<ListEntry>)>>>` with capacity 2, and `list_pages: TtlCache<(TopList, u32), ListPage>` with capacity `SEARCH_CACHE_CAPACITY`, both `CACHE_TTL`.
  - **Constants**: `MAX_LIST_PAGE: u32 = 20`; the list page body cap is the parent module's 4 MiB `MAX_BODY_BYTES` (make it `pub(super)` if needed).
  - **`top_list` flow**, mirroring `search`/`search_inner` (outer fn logs via `log_failure("browse list failed", …)`):
    1. check the page range;
    2. check the `list_pages` cache;
    3. take `browse.rest`;
    4. re-check the cache;
    5. get the source's lists from `lists`, or GET the list URL (origin as `rest_posts_url`, path `source.path()`) through `rest_get(&url, MAX_BODY_BYTES, &[200])` and run `parse_lists` in `spawn_blocking`;
    6. pick the wanted list (`BadResponse` when absent);
    7. slice entries `10(p-1)..min(10p, len)`; an empty slice returns an empty page;
    8. GET `rest_posts_url()` with `slug` (comma-joined `last_segment`s), `orderby=include_slugs`, `per_page=10`, `_fields=FIELDS`, cap `MAX_SEARCH_BYTES`;
    9. `parse_off_thread`, then `remember`;
    10. match fetched posts to entries by `post_key`, keep games only, rank = entry index + 1;
    11. `total = entries.len()`, `total_pages = ceil(total / 10)`;
    12. cache, and return.
  - The two GETs in one call share one `Semaphore(1)` turn.
  - On a cache hit, `refresh_pictures` the hit covers (as `refresh_covers` does).
  - **Command**: `browse_list` checks the page with `checked_list_page` (1..=20, `AppError::new("invalid_page", "That page does not exist.")`) and calls `state.pages.top_list`. Register it in `generate_handler!`, `COMMANDS`, and `allow-browse-list` in `capabilities/default.json`, placed next to `allow-browse-search`.
  - Add the TS types and wrapper next to `browseSearch` in `api.ts`.
- [ ] **Step 4: Run** `cargo test -p fitgal-core --test import` and `cargo test -p fitgal-dl browse_list`, then `pnpm check`. Expected: PASS, no type errors.
- [ ] **Step 5: Commit** the touched files with `feat(browse): top lists by slug, browse_list command`.

### Task 4: Post card on B2 import, `fetch_page` returns it

**Review:** per-task — security (picture registry grows from a fetched page)

**Files:**
- Modify: `crates/fitgal-core/src/import/fetcher.rs` (`fetch`, `fetch_post`), `crates/fitgal-core/src/import/fetcher/browse.rs` (a `pub(super)` helper to read a cached post's title, date and body, and one to register a detail's pictures)
- Modify: `crates/fitgal-core/src/browse/parse.rs` (add `page_detail`)
- Modify: `src-tauri/src/commands.rs` (`fetch_page`, `PageReply`)
- Modify: `src/lib/api.ts` (`PageReply`, `fetchPage`), `src/lib/components/PasteDialog.svelte` (`fetchOne` reads `.page`, stores `.card`)
- Create: `crates/fitgal-core/tests/fixtures/post-page.html`
- Test: `crates/fitgal-core/tests/import/main.rs`, `crates/fitgal-core/tests/import/browse.rs`, `parse.rs` unit tests

**Interfaces:**
- Produces:
  - Rust: `pub struct PageImport { pub links: Vec<String>, pub card: Option<PostCard> }`.
  - Rust: `PageFetcher::fetch(&self, url: &Url) -> Result<PageImport, ImportError>`. This replaces the `Vec<String>` return; update every caller.
  - Rust: `pub fn page_detail(url: &str, page_html: &str) -> Option<PostDetail>` in `browse/parse.rs`, re-exported from `browse`.
  - Command: `fetch_page(url) -> Result<PageReply, AppError>`, with `#[derive(Serialize)] pub struct PageReply { page: FetchedPage, card: Option<PostCard> }`.
  - TS: `export interface PageReply { page: FetchedPage; card: PostCard | null }` and `fetchPage(url): Promise<PageReply>`. `PasteDialog` gains `const cards = new Map<string, PostCard>()`, cleared in `reset()`. Task 12 reads it.

- [ ] **Step 1: Save `post-page.html` (1 live request).** Fetch one real post page (for example `https://fitgirl-repacks.site/cyberpunk-2077/`) and trim it to: `h1.entry-title`; one `time.entry-date` with its `datetime`; and a `div.entry-content` holding the cover `<p>` with `<img>`, the facts lines (`Genres/Tags`, `Company`, `Original Size`, `Repack Size`) and a FuckingFast `<li>` with 2 `fuckingfast.co` links.
- [ ] **Step 2: Write the failing tests.**
  - `parse.rs`:
    - `page_detail_reads_title_date_and_facts_from_a_post_page`: title equals the `h1` text, date is `YYYY-MM-DD`, `repack_size` and `original_size` are set, `cover` is the first image upgraded to `https`;
    - `a_page_without_entry_content_has_no_detail`.
  - `tests/import/main.rs`:
    - every existing `.fetch(..)` assertion reads `.links`, with unchanged values;
    - new `a_post_page_gives_its_links_and_a_card`: serve `post-page.html`; `links.len() == 2`; `card.unwrap().title` matches;
    - new `a_post_without_links_keeps_its_card_after_the_paste`: extend `post_without_links_follows_its_paste_link` to assert `card.is_some()`;
    - new `a_paste_url_has_no_card`.
  - `tests/import/browse.rs`:
    - `fetch_post_after_a_search_makes_no_request` also asserts `card` is `Some` with the searched post's title;
    - new `the_cover_of_an_imported_page_can_be_fetched`: after `fetch` of `post-page.html` served locally, the fixture cover URL passes the registry. Assert `image(&cover)` does not fail with `Untrusted`; with the loopback image check it fails with a network error instead, as the existing upgraded-address test does.
  - `commands.rs`: `fetch_page_refuses_an_untrusted_url_without_a_request` asserts on `reply.page`.
- [ ] **Step 3: Run `cargo test -p fitgal-core --test import` and `cargo test -p fitgal-core browse::parse`.** Expected: FAIL (types and fn missing).
- [ ] **Step 4: Implement.**
  - **`page_detail`.** Select the first `h1.entry-title` (text), the first `time.entry-date` (`datetime` attribute), and the first `div.entry-content` (`inner_html`). Return `None` without content, else `Some(parse_post(url, title, date, content))`. `parse_post` already decodes the title.
  - **`fetch_post`.**
    - On a cache hit, build the card from the cached title, date and body with `parse_post`.
    - On a miss, read the page as today, then `page_detail` on the page HTML.
    - In both cases, register the detail's cover and screenshots in the registry.
    - Links and the paste fallback are unchanged. The card stays the post's when the paste supplies the links.
  - **`fetch`** returns `PageImport`; a paste gives `card: None`.
  - **`fetch_page`** maps a success into `FetchedPage { url, result: Ok(links) }` plus the card; a failure gives `card: None`.
  - **`PasteDialog.fetchOne`** stores `reply.page` in `known` as before and, when `reply.card`, sets `cards.set(url, reply.card)`. `reset()` clears `cards`.
- [ ] **Step 5: Run** the Rust tests above, `cargo test -p fitgal-dl fetch_page`, `pnpm check`. Expected: PASS.
- [ ] **Step 6: Commit** with `feat(import): return the post card with imported links`.

### Task 5: Popups close on outside click, tooltip, back arrows

**Files:**
- Create: `src/lib/outsideClick.ts`, `src/lib/outsideClick.test.ts`
- Create: `src/lib/tooltip.ts` (Svelte action)
- Modify: `src/lib/components/Modal.svelte`, `src/lib/components/BrowseDetail.svelte` (Back icon), `src/lib/components/ChooseFiles.svelte` (Back icon)

**Interfaces:**
- Produces:
  - `export function isOutside(rect: { left: number; top: number; right: number; bottom: number }, x: number, y: number): boolean`
  - `export function closesOnRelease(pressedOutside: boolean, releasedOutside: boolean): boolean`
  - `export function tooltip(node: HTMLElement, text: string): { update(text: string): void; destroy(): void }`. It shows a `popover="manual"` element with `role="tooltip"` after 400 ms of hover, or at once on `:focus-visible`. It hides on leave, blur and Esc. It also adds a visually hidden element referenced by `aria-describedby` on `node`. Task 10 uses it.

- [ ] **Step 1: Write the failing tests** in `outsideClick.test.ts`:
  - `isOutside` is false inside, on the edges and at the corners, and true 1 px beyond each side;
  - `closesOnRelease(true, true) === true`;
  - "press inside, release outside does not close": `closesOnRelease(false, true) === false`;
  - `closesOnRelease(true, false) === false`.
- [ ] **Step 2: Run `pnpm vitest run src/lib/outsideClick.test.ts`.** Expected: FAIL.
- [ ] **Step 3: Implement the helpers.** In `Modal.svelte`, on the `<dialog>`, record `pressedOutside` on `pointerdown` from `dialog.getBoundingClientRect()`. On `click`, call `onClose()` when `closesOnRelease(pressedOutside, isOutside(rect, e.clientX, e.clientY))`.
- [ ] **Step 4: Implement `tooltip.ts`.** Style it with tokens: `--bg-selected`, `--text`, 1 px `--border`, `--radius`, 12-13 px Inter, max width 280 px. It sits above the node, flips below near the top edge, and fades over `--dur-fast` unless reduced motion is set. No call site in this task beyond a manual smoke test in Task 10.
- [ ] **Step 5: Back arrows.** A 14 px left-arrow SVG before "Back to results" and "Back", with a `--sp-2` gap and `inline-flex` centring (the `Header.svelte` B9 pattern).
- [ ] **Step 6: Run `pnpm check && pnpm vitest run src/lib/outsideClick.test.ts`.** Expected: PASS.
- [ ] **Step 7: Manual check** (`pnpm tauri dev`, owner data backed up):
  - a backdrop click closes each of the four dialogs exactly as Esc does;
  - a text selection dragged from the add dialog's textarea onto the backdrop leaves it open.
- [ ] **Step 8: Commit** with `feat(ui): outside click closes dialogs, tooltip action, back arrows`.

### Task 6: Select mode for games, bulk Remove

**Review:** per-task — destructive operation

**Files:**
- Create: `src/lib/select.svelte.ts`, `src/lib/select.test.ts`
- Modify: `src/lib/ui.ts` (`RemoveRequest.target` gains `{ games: GameId[] }`, new `gamesOf`, `bulkRemoveText`), `src/lib/ui.test.ts`
- Modify: `src/lib/components/Dashboard.svelte` (toolbar, select bar, `onRemove` prop), `src/lib/components/DashboardCard.svelte` (`selecting`, `ticked`, `onTick` props)
- Modify: `src/lib/components/RemoveDialog.svelte` (game-set branch)
- Modify: `src/lib/components/Sidebar.svelte` (remove row check boxes, the brand-row select-all, the `.bar`, `checked` state and their CSS)
- Modify: `src/App.svelte` (pass `onRemove` to `Dashboard`)

**Interfaces:**
- Consumes: `applyClick`, `allState`, `setAll`, `prune`, `gameBulk` from `src/lib/checks.ts`; `libraryHasState` from `ui.ts`.
- Produces:
  - `select.svelte.ts` exports `selectStore`, with:
    - fields `gamesOn: boolean`, `games: Set<GameId>`, `filesOn: boolean`, `files: Set<FileId>`;
    - methods `startGames(first?: GameId)`, `clickGame(id: GameId, order: GameId[], shift: boolean)`, `setAllGames(order: GameId[], on: boolean)`, `pruneGames(order: GameId[])`, `endGames()`, `startFiles()`, `clickFile(id: FileId, order: FileId[], shift: boolean)`, `setAllFiles(order: FileId[], on: boolean)`, `pruneFiles(order: FileId[])`, `endFiles()`, `end()`;
    - getter `active: boolean` (either mode on).
    Tasks 7, 8 and 13 use it.
  - `ui.ts`: `export function gamesOf(target: RemoveRequest["target"]): GameId[] | null` and `export function bulkRemoveText(count: number, inLibrary: number): { title: string; note: string | null }`.

- [ ] **Step 1: Write the failing tests.**
  - `select.test.ts`:
    - `startGames("a")` turns the mode on with `{a}`;
    - `clickGame` toggles, and Shift ranges;
    - "prune drops gone games and the count follows": `pruneGames(["a"])` after ticking `a`, `b` leaves `{a}`;
    - `endGames()` clears and turns off;
    - `active` follows either mode;
    - the same four cases for files.
  - `ui.test.ts`:
    - `bulkRemoveText(3, 0)` gives `{ title: "Remove 3 games?", note: null }`;
    - `bulkRemoveText(3, 2)` has note `"2 of them are in the library: removing forgets their play time and chosen executable. Install folders are never touched."`;
    - `bulkRemoveText(1, 1)` uses `"Remove 1 game?"` and `"1 of them is in the library: …"`;
    - `gamesOf({ games: ["a"] })` gives `["a"]`, and other targets give `null`.
- [ ] **Step 2: Run both files.** Expected: FAIL.
- [ ] **Step 3: Implement `select.svelte.ts`** as a class with `$state` fields over the `checks.ts` helpers, plus `ui.ts`'s two functions.
- [ ] **Step 4: Wire the UI** (spec §5.7).
  - **Dashboard toolbar**: `N games` on the left; on the right, SELECT/DONE, which calls `selectStore.startGames()` / `endGames()`.
  - **Card in the mode** (`selecting`): a 20 px box at the top-left, ticked per `selectStore.games`; Play and the lift are hidden; clicking the card calls `onTick(id, shiftKey)` and not `onOpen`.
  - **Bar**, pinned at the bottom of the main area:
    - the count line (`N selected` / `Nothing selected`);
    - SELECT ALL or SELECT NONE, per `allState`;
    - PAUSE and RESUME per `gameBulk`, via `run(() => api.bulkAction("pause" | "start", { games }))`;
    - REMOVE…, which calls `onRemove({ target: { games: [...] }, name: "" })`;
    - DONE.
    Actions are disabled at 0.
  - **Pruning**: `$effect` runs `pruneGames(cards order)` when the games change.
  - **Leaving**: `Dashboard`'s unmount calls `endGames()`.
  - **`RemoveDialog`** game-set branch: `bulkRemoveText(count, inLibrary)`, where `inLibrary` counts `libraryHasState(libraryStore.views[id])`. Show the `Also delete downloaded files` box. Confirm calls `api.bulkAction({ remove: { delete_files } }, { games })` once, then `selectStore.endGames()` on success.
  - **Sidebar**: remove the check-box markup, select-all, bar, `checked` state, `bulkRun` and the now-unused CSS and imports.
- [ ] **Step 5: Run** `pnpm check && pnpm test`. Expected: PASS. Update `sidebar.test.ts` or `checks.test.ts` only where a removed behaviour was pinned; delete those tests rather than re-pin.
- [ ] **Step 6: Manual check:**
  - select two throwaway games, then PAUSE and RESUME them;
  - REMOVE with the box off keeps their files on disk;
  - Esc is wired in Task 8, so DONE is used here.
- [ ] **Step 7: Commit** with `feat(games): select mode on My games with bulk remove`.

### Task 7: Select mode for files

**Files:**
- Modify: `src/lib/components/FileList.svelte` (SELECT/DONE in the FILES header; select-all and bulk bar shown only in the mode), `src/lib/components/FileRow.svelte` (box shown only in the mode; row click ticks in the mode)
- Test: `src/lib/select.test.ts` (already covers the file methods)

**Interfaces:**
- Consumes: `selectStore` file methods (Task 6).
- Produces: none.

- [ ] **Step 1: Move FileList's local check state onto `selectStore.files`.**
  - Outside the mode: hide the boxes and the select-all, keep row clicks as today, and hide the bulk bar.
  - In the mode: show the boxes, a row click calls `selectStore.clickFile(id, order, shiftKey)`, and the existing bulk bar (from `fileBulk`) shows.
  - `FileList`'s unmount (the panel is keyed per game in App) calls `selectStore.endFiles()`.
- [ ] **Step 2: Run** `pnpm check && pnpm test`. Expected: PASS.
- [ ] **Step 3: Manual check:** SELECT, tick 2 files, PAUSE; switch games, and the mode is off.
- [ ] **Step 4: Commit** with `feat(files): select mode for the file list`.

### Task 8: Navigation, start view, Esc

**Files:**
- Create: `src/lib/nav.ts`, `src/lib/nav.test.ts`
- Modify: `src/lib/components/Header.svelte` (tabs on the left, speed readout moved right)
- Modify: `src/lib/components/Sidebar.svelte` (remove the Dashboard and Browse rows, their rail icons, props and CSS)
- Modify: `src/lib/components/Dashboard.svelte` (empty state with two buttons)
- Modify: `src/App.svelte` (start view, nav handlers, settings return, Esc via `escapeStep`, last-game fallback, remove the old empty block)
- Modify: `src/styles/base.css` (shared `.tabs` / `.tab` classes used here and by Tasks 9 and 11)
- Modify: `src/lib/sidebar.ts` comments only, if they name the removed entries

**Interfaces:**
- Consumes: `selectStore.active`, `selectStore.end()` (Task 6).
- Produces:
  - `export type View = "library" | "dashboard" | "settings" | "browse"`
  - `export type MainTab = "games" | "browse"`
  - `export function activeTab(view: View): MainTab | null`
  - `export interface EscapeState { view: View; selecting: boolean; postOpen: boolean }`
  - `export type EscapeStep = "end-select" | "close-post" | "leave-settings" | "to-games" | null`
  - `export function escapeStep(state: EscapeState): EscapeStep`
  - Global CSS `.tabs` (flex row, gap `--sp-4`) and `.tab` (display face, uppercase, 16 px, `--text-muted`; `[aria-current="page"]` or `[aria-selected="true"]` gives `--text` and a 3 px `--text` bar under it; hover gives `--text`; visible focus ring).

- [ ] **Step 1: Write the failing tests** in `nav.test.ts`:
  - `activeTab`: `dashboard` and `library` give `"games"`, `browse` gives `"browse"`, `settings` gives `null`;
  - `escapeStep`, in order:
    - `selecting` true gives `"end-select"`, whatever the view;
    - browse with `postOpen` gives `"close-post"`;
    - settings gives `"leave-settings"`;
    - library gives `"to-games"`;
    - dashboard gives `null`;
    - browse without a post gives `null`.
- [ ] **Step 2: Run `pnpm vitest run src/lib/nav.test.ts`.** Expected: FAIL.
- [ ] **Step 3: Implement `nav.ts`.**
- [ ] **Step 4: Wire it** (spec §5.1).
  - **`Header`** takes `view: View`, `onGames()`, `onBrowse()`. Its left side is `<nav aria-label="Main" class="tabs">` with MY GAMES (grid icon) and BROWSE FITGIRL (magnifier icon).
  - **`App`**:
    - `view` starts `"dashboard"`;
    - `onGames` sets `"dashboard"`;
    - `onBrowse` closes an open post when already on browse, else sets `"browse"`;
    - `settingsReturn` remembers the view before Settings, and Close and Esc return to it;
    - Esc runs `escapeStep({ view, selecting: selectStore.active, postOpen: browseStore.detail !== null || browseStore.opening })` and acts: `selectStore.end()`, `browseStore.closePost()`, back to `settingsReturn`, or `view = "dashboard"`;
    - when `queue.games` becomes empty on `"library"`, set `"dashboard"`;
    - remove the `.empty` block and its CSS.
  - **`Dashboard`** empty state: `No games yet.` plus **Browse FitGirl** and **+ Paste links** with the `Ctrl V` key cap. Add `onBrowse` and `onPaste` props.
  - **`Sidebar`**: drop the `dashboardOpen`, `onDashboard`, `browseOpen` and `onBrowse` props and their markup and CSS. FR-55's collapse rule stays (`isCollapsed(sidebar, view === "dashboard")`).
- [ ] **Step 5: Run** `pnpm check && pnpm test`. Expected: PASS. Delete `keys.test.ts` cases only if they pinned the removed library-Esc no-op; `shortcutFor` itself is unchanged.
- [ ] **Step 6: Manual check:**
  - the app opens on My games with the rail;
  - the tabs switch;
  - Esc from a game page goes to the grid;
  - Settings returns to the view before it;
  - with no games, both empty-state buttons work.
- [ ] **Step 7: Commit** with `feat(nav): My games and Browse FitGirl tabs, start on My games`.

### Task 9: Settings tabs, Wine & Proton on Linux only

**Files:**
- Create: `src/lib/platform.ts`, `src/lib/settingsTabs.ts`, `src/lib/settingsTabs.test.ts`
- Modify: `src/lib/components/SettingsView.svelte`, `src/lib/components/LaunchSettings.svelte` (import `onLinux`)

**Interfaces:**
- Consumes: `.tabs` / `.tab` CSS (Task 8); `settingsDirty` pattern from `settingsForm.ts`.
- Produces:
  - `platform.ts`: `export const onLinux: boolean = navigator.userAgent.includes("Linux")`
  - `export type SettingsTab = "downloads" | "schedule" | "browser" | "extraction" | "wine"`
  - `export function tabsFor(linux: boolean): SettingsTab[]`
  - `export const TAB_LABELS: Record<SettingsTab, string>`, with labels `DOWNLOADS`, `SCHEDULE`, `BROWSER`, `EXTRACTION` and `WINE & PROTON`
  - `export function dirtyTabs(current: Settings, baseline: Settings): Set<SettingsTab>`

- [ ] **Step 1: Write the failing tests** in `settingsTabs.test.ts`:
  - `tabsFor(true)` has 5 tabs ending `"wine"`, and `tabsFor(false)` has 4;
  - `dirtyTabs` marks only the tab of the changed field, for each tab:
    - `max_concurrent` → downloads;
    - `notifications` → downloads;
    - `schedule.start_minute` → schedule;
    - `token_wait_secs` → browser;
    - `verify_after_extract` → extraction;
    - `proton_path` → wine;
  - a field changed and changed back gives an empty set.
- [ ] **Step 2: Run the file.** Expected: FAIL.
- [ ] **Step 3: Implement** the modules. In `dirtyTabs`, list each `Settings` field once under its tab, and compare the same way `settingsDirty` does.
- [ ] **Step 4: Restructure `SettingsView`** (spec §5.10).
  - A `role="tablist"` with `.tab` buttons (`role="tab"`, `aria-selected`, `aria-controls`); Left, Right, Home and End move between tabs and select them.
  - A dot after a dirty tab's label.
  - Panels are `role="tabpanel"`; inactive ones get the `hidden` attribute.
  - Move **Check files after extracting** into EXTRACTION, and Notifications into DOWNLOADS.
  - Delete the "Windows games" section; Wine and Proton go in the `wine` panel.
  - Pin the Save bar under the panels.
  - A module-level `let lastTab: SettingsTab = "downloads"` keeps the tab for the app run.
  - Replace both local `onLinux` constants with the import.
- [ ] **Step 5: Run** `pnpm check && pnpm test`. Expected: PASS.
- [ ] **Step 6: Manual check (Linux):**
  - five tabs; no tab scrolls at 1100×760;
  - an edit shows the dot;
  - Save clears it;
  - switching tabs keeps edits.
- [ ] **Step 7: Commit** with `feat(settings): tabbed settings, Wine & Proton on Linux only`.

### Task 10: Game panel zones and switches

**Files:**
- Modify: `src/lib/components/FocusPanel.svelte` (the `files.length > 0` button block, the hint lines and the delete-mode fieldset)

**Interfaces:**
- Consumes: `tooltip` (Task 5).
- Produces: none.

- [ ] **Step 1: Rebuild row 1** (spec §5.9) as three groups in one flex row with wrapping groups:
  - **Main**: SHOW BROWSER (amber, while waiting); the primary button, 40 px tall and filled in `--game`, with a pause, play or retry glyph; the extraction button with today's rule.
  - **Everyday**, after a 1 px `--border` divider: OPEN FOLDER, ADD LINKS and COPY ALL LINKS, each with a 14 px icon. COPY ALL LINKS shows COPIED for 1.5 s, as now.
  - **Remove**, with `margin-left: auto`: REMOVE with a bin icon, neutral at rest and the remove dialog's danger style on `:hover` and `:focus-visible`.
- [ ] **Step 2: Rebuild row 2** under a hairline.
  - Two `<button role="switch" aria-checked>` controls, filled in `--game` when on, each with a visible label:
    - *Only download in the schedule window* with `windowLabel(schedule)` in muted tabular numbers. It is disabled under `scheduleLocked`, and the `schedule-hint` line stays.
    - *Delete archives after extracting*, under `showDeleteSwitch`, with `use:tooltip={"Permanently deletes the archive files once extraction succeeds."}`.
  - When the delete switch is on, a `<select>` with **After all extraction** / **After each archive set** sits beside it and calls the command the old radios called.
  - Remove the `delete-archives-hint` paragraph and the `delete-mode` fieldset with their CSS.
- [ ] **Step 3: Run** `pnpm check`. Expected: no errors.
- [ ] **Step 4: Manual check:**
  - hover and keyboard focus on the delete switch show the tooltip, and a screen reader name includes it;
  - the zones wrap cleanly at a 900 px window width;
  - reduced motion removes the tooltip fade.
- [ ] **Step 5: Commit** with `feat(panel): action zones and setting switches on the game panel`.

### Task 11: Browse tabs, top lists, sizes, skeletons

**Files:**
- Modify: `src/lib/browse.ts` (`cardMeta` without the size; `statusLine` for lists; new `BrowseTab` helpers), `src/lib/browse.test.ts`
- Modify: `src/lib/browse.svelte.ts` (per-tab state)
- Modify: `src/lib/components/BrowseView.svelte` (tablist, results tab, skeleton shimmer, load-more skeletons, empty and short list states)
- Modify: `src/lib/components/BrowseCard.svelte` (size chip, rank chip)
- Modify: `src/lib/components/BrowseDetail.svelte` (size beside Download; header skeleton while opening)

**Interfaces:**
- Consumes: `browseList`, `TopList`, `ListPage` (Task 3); `.tabs` / `.tab` (Task 8).
- Produces:
  - `export type BrowseTab = "latest" | TopList | "results"`
  - `export const TAB_TITLES: Record<Exclude<BrowseTab, "results">, string>`, with `LATEST`, `TOP TODAY`, `TOP THIS WEEK`, `TOP 50 THIS MONTH` and `TOP 150 THIS YEAR`
  - `export function statusLine(state: { tab: BrowseTab; query: string; total: number; loading: boolean; error: string }): string`
  - `browseStore`, extended with:
    - `tab: BrowseTab`;
    - `selectTab(tab: BrowseTab)`, which loads page 1 once per tab per run;
    - `search(query)`, which opens `"results"` and remembers the previous tab;
    - `clearSearch()`;
    - per-tab `hits: { rank: number | null; card: PostCard }[]`, `page`, `totalPages`, `error`, `scrollTop`.
    `canLoadMore`, `loadMore` and `retry` act on the current tab.

- [ ] **Step 1: Write the failing tests** in `browse.test.ts`:
  - `cardMeta` gives `"RPG, Open world"` (no size), appends `Selective`, and is empty with no genres;
  - `statusLine`:
    - latest gives `"Latest repacks"`;
    - month gives `"Top 50 repacks this month"`;
    - year gives `"Top 150 repacks this year"`;
    - today gives `"Top repacks today"`;
    - week gives `"Top repacks this week"`;
    - results gives `12 results for "witcher"`, or `Searching…` while loading;
  - a `mergeHits` variant for ranked hits keeps rank order and drops duplicate URLs.

  Update or delete the old `cardMeta` and `statusLine` tests that pinned the size or the query-only signature.
- [ ] **Step 2: Run `pnpm vitest run src/lib/browse.test.ts`.** Expected: FAIL.
- [ ] **Step 3: Implement the helpers and the store.**
  - Latest and results load through `browseSearch`, the four lists through `browseList`.
  - Each tab keeps its own generation counter, so a late answer for another tab is dropped.
  - Browse opens on Latest the first time, and later on the last tab.
- [ ] **Step 4: Wire the components** (spec §5.5).
  - **Tabs**: `role="tablist"` with arrow keys; the search form sits on the same row and wraps; the results tab has a × that calls `clearSearch()`.
  - **Skeletons**: 8 on a first load, 4 under the grid while Load more runs; a CSS shimmer keyframe moves a soft highlight across the card over 1.2 s and is off under reduced motion.
  - **States**: `This list is empty right now.` for an empty first page; the error line with **Try again**.
  - **Card**: a size chip at the bottom-left of the cover (`card.repack_size`, solid `--bg` with `--text`, tabular numbers) and a rank chip `#N` at the top-left when `rank !== null`.
  - **Detail**: the repack size in the display face beside **Download** (`from` on a smaller line when present); a header skeleton while `opening`.
  - Save and restore each tab's `scrollTop` on switch.
- [ ] **Step 5: Run** `pnpm check && pnpm test`. Expected: PASS.
- [ ] **Step 6: Manual check (live, one request per tab):**
  - every tab loads with ranks;
  - search "witcher" lists Witcher games first;
  - × returns to the previous tab;
  - reduced motion stops the shimmer.
- [ ] **Step 7: Commit** with `feat(browse): top-list tabs, size and rank chips, animated skeletons`.

### Task 12: Add dialog: clean start, game blocks, size estimate

**Files:**
- Create: `src/lib/size.ts`, `src/lib/size.test.ts`
- Create: `src/lib/components/GameHeader.svelte` (cover, title, facts line; used by both dialogs)
- Modify: `src/lib/components/PasteDialog.svelte` (`openWith` resets first; blocks; total line), `src/lib/components/ChooseFiles.svelte` (game headers; total line with the left-out note)
- Modify: `src/lib/pages.ts` (delete `groupsSummary` and its test, now unused), `src/lib/pages.test.ts`

**Interfaces:**
- Consumes: `PasteDialog`'s `cards` map (Task 4); `browseStore.image`, `browseStore.images` (B8); `formatBytes`.
- Produces:
  - `export interface ParsedSize { bytes: number; atLeast: boolean }`
  - `export function parseSize(text: string | null): ParsedSize | null`
  - `export interface SizeTotal { bytes: number; atLeast: boolean; unknown: number }`
  - `export function sizeTotal(sizes: (string | null)[]): SizeTotal`
  - `export function totalLine(total: SizeTotal, leftOut: number): string | null`
  - `export function factsLine(card: PostCard | null, files: number): string`

- [ ] **Step 1: Write the failing tests** in `size.test.ts`:
  - `parseSize`:
    - `"from 37.3 GB"` gives `{ bytes: 37.3e9, atLeast: true }`;
    - `"850 MB"` gives `850e6`;
    - `"1.2 TB"` gives `1.2e12`;
    - `"37,3 GB"` gives `37.3e9`;
    - `"~4 GB"` gives `4e9`;
    - `"37.3 GB (31 GB with selective)"` gives `37.3e9`;
    - `"from 2 GB up to 3 GB"` gives `{ 2e9, atLeast: true }`;
    - `""`, `null` and `"big"` give `null`;
    - `"0 GB"` gives `null`.
  - `sizeTotal(["from 37.3 GB", "14.8 GB", null])` gives `{ bytes: 52.1e9, atLeast: true, unknown: 1 }`.
  - `totalLine`:
    - `{52.1e9, atLeast: false, unknown: 0}` gives `"About 52.1 GB to download"`;
    - with `atLeast` it gives `"At least 52.1 GB to download"`;
    - with `unknown: 1` it appends `" plus 1 game of unknown size"`, and with 2 `" plus 2 games of unknown size"`;
    - all unknown gives `null`;
    - `leftOut: 3` appends `" (3 files left out, so less than this)"`.
  - `factsLine`:
    - a full card gives `"Repack from 37.3 GB · Original 65.4 GB · 63 files"`;
    - no sizes gives `"Size unknown · 63 files"`;
    - 1 file gives `"1 file"`.
- [ ] **Step 2: Run `pnpm vitest run src/lib/size.test.ts`.** Expected: FAIL.
- [ ] **Step 3: Implement `size.ts`** with the regex `/(\d+(?:[.,]\d+)?)\s*(KB|MB|GB|TB)/i`. `atLeast` is true when `/\bfrom\b/i` matches the text. Format through `formatBytes`.
- [ ] **Step 4: `openWith(url)`** calls `reset()` first, then sets `text = url`, `source = nextSource(source, { kind: "paste" })` and parses. Update its doc comment: it now starts a clean batch.
- [ ] **Step 5: Blocks** (spec §5.8).
  - Group `accepted` rows by `BatchGroup` (a row belongs to the group whose `links` include its `raw`). Map each group to its card with `cards.get(group.origin_url)`.
  - Each block: `GameHeader` with the cover (`browseStore.image(card.cover)` once the block is visible, via `whenVisible`), the title (card title, else `suggested_name`, else `Loose links`) and `factsLine`. The page state line (`Reading the post…` / failure + Retry) shows for the group's `origin_url` row. A `<details>` titled with `fileCount(n)` holds the rows.
  - A placeholder block shows for each page row still fetching that has no group yet.
  - **Not added**: rejected and duplicate rows, always open.
  - Remove the flat `rows` list and the `groupsSummary` paragraph.
  - Show `totalLine(sizeTotal(cards per group), 0)` above the buttons.
- [ ] **Step 6: ChooseFiles.** Each game's `<h3>` becomes `GameHeader` (pass the card through `ReviewGame` lookups by `group.origin_url`). The footer shows `totalLine(…, unchecked count)`.
- [ ] **Step 7: Run** `pnpm check && pnpm test`. Expected: PASS.
- [ ] **Step 8: Manual check (live):**
  - paste two post URLs: two blocks, covers, sizes and a total;
  - open "Choose files", tick nothing, Esc;
  - in Browse, open a post and press Download: the dialog holds only that post, with the earlier rows, name and choices gone.
- [ ] **Step 9: Commit** with `feat(add): one block per game with cover and size, clean start from Browse`.

### Task 13: Right-click menu

**Files:**
- Create: `src/lib/menus.ts`, `src/lib/menus.test.ts`
- Create: `src/lib/components/ContextMenu.svelte`
- Modify: `src/App.svelte` (window `contextmenu` and `keydown` for the Menu key / Shift+F10; page instance)
- Modify: `src/lib/components/Modal.svelte` (own instance; `oncontextmenu` on the dialog with text and selection menus only; `stopPropagation`)
- Modify, to add `data-menu` and the ids: `Sidebar.svelte` (game rows: `data-menu="game"`), `DashboardCard.svelte` (`game`), `FocusPanel.svelte` (hero: `game-page`), `FileRow.svelte` (`file`), `BrowseCard.svelte` (`browse-card`), `BrowseDetail.svelte` (`browse-post`)

**Interfaces:**
- Consumes:
  - `primaryAction`, `gameExtraction` and `fileActions` from `status.ts`;
  - `gameBulk`, `fileBulk` and `linksText` from `checks.ts`;
  - `selectStore` (Task 6), the nav handlers (Task 8), `downloadPost` (App), `canDownload` (`browse.ts`).
- Produces:
  - `export type MenuItem = { kind: "action"; id: string; label: string; danger?: boolean; disabled?: boolean } | { kind: "check"; id: string; label: string; checked: boolean } | { kind: "separator" }`
  - `export type MenuTarget = { kind: "game"; game: GameView; view: LibraryView | undefined; onOwnPage: boolean; scheduleLocked: boolean; canDeleteSwitch: boolean; selectable: boolean } | { kind: "game-selection"; games: GameView[] } | { kind: "file"; file: FileView } | { kind: "file-selection"; files: FileView[] } | { kind: "browse-card"; url: string } | { kind: "browse-post"; detail: PostDetail } | { kind: "text"; hasSelection: boolean; editable: boolean } | { kind: "selection" } | { kind: "app" }`
  - `export function menuItems(target: MenuTarget, inDialog: boolean): MenuItem[]`

- [ ] **Step 1: Write the failing tests** in `menus.test.ts` (spec §5.3, exact labels):
  - a downloading game gives `Pause`, not `Resume`;
  - a paused game gives `Resume`;
  - an installed game gives `Play`;
  - a playing game has no `Play`;
  - `scheduleLocked` leaves out `Only download in the window`;
  - `onOwnPage` leaves out `Open`;
  - `selectable: false` leaves out `Select`;
  - `Remove…` is last, after a separator, with `danger: true`;
  - `game-selection` with 3 games, some paused, gives `Pause 3 games` / `Resume 3 games` per `gameBulk`, then a separator, then `Remove 3 games…`;
  - a file's action ids equal `fileActions(file)` in order;
  - `text` with `hasSelection: false` has Cut and Copy `disabled`;
  - `text` with `editable: false` has no Cut and no Paste;
  - `selection` gives `[Copy]`;
  - `app` gives `Paste links…, My games, Browse FitGirl, Settings, separator, Pause all, Resume all`;
  - with `inDialog: true`, `game`, `app` and `browse-card` give `[]`, while `text` and `selection` keep their items;
  - `browse-post` without links has no `Download…`.
- [ ] **Step 2: Run `pnpm vitest run src/lib/menus.test.ts`.** Expected: FAIL.
- [ ] **Step 3: Implement `menuItems`**, pure, with no `api` import.
- [ ] **Step 4: Implement `ContextMenu.svelte`.**
  - Props: `items`, `x`, `y`, `onRun(id)`, `onClose()`.
  - It is a `popover="manual"` element with `role="menu"`; items are `menuitem` / `menuitemcheckbox`.
  - Focus starts on the first item. Up and Down move and wrap; Home and End jump; Enter and Space run an item.
  - Esc runs `preventDefault()`, `stopPropagation()` and `onClose()`, and focus goes back to where it was.
  - It is clamped inside the viewport and closes on an outside `pointerdown`, scroll, resize and blur.
  - Styled with tokens; Remove uses the danger style.
- [ ] **Step 5: Wire `App`.**
  - A `window` `contextmenu` listener:
    - in DEV with Shift, return without `preventDefault`;
    - otherwise always call `preventDefault`;
    - ignore events inside an open `<dialog>`;
    - resolve the target from `closest("[data-menu]")`, an editable field, or a non-empty selection.
  - Build the `MenuTarget` from the queue and stores, and open the page instance.
  - `onRun` maps ids to the same calls the visible controls make, including:
    - `api.pause` / `api.start` / `api.retry`, extraction, `api.openFolder`, `openPaste(target)`, `api.copyText(linksText(files))`, `api.setGameScheduled`, `api.setGameDeleteArchives`;
    - `removeRequest` for Remove;
    - `selectStore.startGames(id)` with `view = "dashboard"` for Select;
    - `browseStore.openPost` for View, `downloadPost` for Download…, `api.copyText(url)` for the page address;
    - the nav handlers;
    - the header's pause-all and resume-all calls;
    - the text actions on the focused field. Cut and Copy use `api.copyText` and `setRangeText("")`. Paste uses `api.readClipboard` and `setRangeText(text, start, end, "end")`, then dispatches `input`; in the add dialog's links box it then calls the dialog's parse-at-once path (the same flag a `paste` event sets). Select all uses `select()`.
  - The Menu key and Shift+F10 open the menu for `document.activeElement` at its bottom-left corner.
- [ ] **Step 6: Wire `Modal`.** It mounts its own `ContextMenu`. `oncontextmenu` on the `<dialog>` builds `text` or `selection` targets only, calls `stopPropagation()`, and opens the menu.
- [ ] **Step 7: Run** `pnpm check && pnpm test`. Expected: PASS.
- [ ] **Step 8: Manual check (release-like: `pnpm tauri dev` without Shift):**
  - right-click on a sidebar game, a card, the game page hero, a file, a Browse card, an open post, the search field, selected description text, and empty space;
  - in the add dialog's textarea, the menu is clickable and Paste parses;
  - Esc closes only the menu;
  - Shift+F10 on a focused card opens its menu;
  - the webview menu never appears.
- [ ] **Step 9: Commit** with `feat(ui): app right-click menu for every surface`.

### Task 14: Requirements and spec cross-references

**Files:**
- Modify: `docs/requirements/2026-11-21-fitgal-dl-requirements.md` (§5.1 FR-2a; §5.8 FR-53, FR-55 to FR-58; new FR-59 to FR-64; §11.1 B11)
- Modify: `docs/specs/2026-11-26-bulk-actions-design.md` (one line under its non-goals)
- Modify: `docs/specs/2026-11-27-ux-feedback.md` (Status: `approved and built`)

- [ ] **Step 1: Apply spec §7 exactly.**
  - FR-53: start on My games, entered by the top-bar tab.
  - FR-55: the rail holds no navigation entries.
  - FR-56: entry tab, five tabs plus results, relevance order, size chip, skeletons.
  - FR-57: cleared dialog, size beside Download.
  - FR-58: list pages and request counts.
  - FR-2a: the two list pages.
  - FR-59 to FR-64: one paragraph each, built from spec §5.3 to §5.10.
  - B11 entry with "Specified and built" and the spec path.
  - In the bulk-actions spec: `Bulk REMOVE of games: now in B11 (docs/specs/2026-11-27-ux-feedback.md §5.7).`
- [ ] **Step 2: Run the full checks once:** `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test && pnpm check && pnpm test`. Expected: all PASS.
- [ ] **Step 3: Commit** with `docs: B11 requirements and spec status`.
