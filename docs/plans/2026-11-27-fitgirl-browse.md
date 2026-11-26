# B8 FitGirl search and browse Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Browse view that searches `fitgirl-repacks.site`, shows results as game cards, shows a post natively, and hands **Download** to the existing add flow.

**Architecture:** The backend reads the WordPress REST API (one request returns ten posts with full HTML), parses each post with `scraper` into a typed, HTML-free model, caches results in memory, and serves images itself as data URLs. The UI is a new `browse` view with a store, a card grid, a detail page and a sidebar entry. Download opens the add dialog with the post URL.

**Tech Stack:** Rust (`fitgal-core`, `reqwest`, new `scraper`), Tauri 2 commands, Svelte 5 + TypeScript, vitest, wiremock.

**Spec:** `docs/specs/2026-11-27-fitgirl-browse.md` (section numbers below refer to it).

## Global Constraints

- All cargo commands run with `CARGO_INCREMENTAL=0 CARGO_TARGET_DIR=/home/senuka/Documents/Code/FitGal-DL/target`. Work only in `/home/senuka/Documents/Code/FitGal-DL-browse`; never edit `/home/senuka/Documents/Code/FitGal-DL`.
- Only `https://fitgirl-repacks.site` is fetched as a page. No new host in `PAGE_HOSTS`. Images follow `check_image_trusted` plus the registry (spec §5.1).
- No `unwrap`/`expect` outside tests. `thiserror` errors; `tracing` logs carry host and error kind only, never a query, post path or image address. Every module starts with a `//!` doc; public items get `///` docs.
- The UI never receives or renders HTML; no `{@html}`. Colours only from tokens (`src/styles/tokens.css`); no glass, gradients (except the Cover fade), eyebrow labels or emoji.
- Test names describe behaviour. No test touches the network.
- Never commit `.superpowers/`, `guide.html`, agent files, `OVERNIGHT-2026-11-26.md`, `docs/HANDOFF-*`, `.obsidian/`. Commit by explicit path.
- Names: Rust types are exactly those in spec §5.3; TS types mirror them with snake_case fields (as `api.ts` does).

## Review Focus

- A search reply that is not the expected JSON (a DDoS-Guard HTML 403/503 page, an object with `code`/`message`, an empty body): a clear error, never a panic or an empty "success". Pinned in Task 2.
- A query with `&`, `#`, `%`, spaces, quotes and non-ASCII text: reaches the site as one correctly encoded `search` value. Pinned in Task 2.
- Hostile post HTML (script, iframe, event handlers, `javascript:` and `data:` image sources, a 30,000-character text node, 100-deep nesting): nothing unsafe in the model, bounded size. Pinned in Task 1.
- A post whose content has no facts and no links (digest, empty content), and one with FuckingFast links only inside a paste: the card is dropped from search; Download availability matches what the import will find. Pinned in Tasks 1 and 2.
- A page past the last one, or a total of 0 results: an empty, valid page, not an error. Pinned in Task 2.

---

### Task 1: Post model and parser

**Review:** per-task — untrusted input (parses remote HTML)

**Files:**
- Create: `crates/fitgal-core/src/browse/mod.rs`, `crates/fitgal-core/src/browse/model.rs`, `crates/fitgal-core/src/browse/parse.rs`
- Modify: `crates/fitgal-core/src/lib.rs` (add `pub mod browse;` and a doc line), `crates/fitgal-core/Cargo.toml` (add `scraper = { version = "0.29", default-features = false, features = ["errors"] }`; if the `errors` feature name differs, use none)
- Test: unit tests in `parse.rs`; fixture `crates/fitgal-core/tests/fixtures/browse-search.json` already exists (REST array of 3 posts: digest, REKA, Witcher 3)

**Interfaces:**
- Produces (`browse::model`, all `#[derive(Debug, Clone, PartialEq, Eq, Serialize)]`, fields snake_case as in spec §5.3): `PostCard`, `PostDetail`, `Section`, `Block` (`#[serde(tag = "kind", rename_all = "snake_case")]`: `paragraph { runs }`, `list { ordered, items }`, `spoiler { title, blocks }`), `Run { text, bold }`, and `SearchPage { hits: Vec<PostCard>, page: u32, total_pages: u32, total: u32 }`.
- Produces: `pub fn parse_post(link: &str, title_html: &str, date: &str, content_html: &str) -> PostDetail` and `impl PostDetail { pub fn is_game(&self) -> bool }` (true when any of genres, company, languages, original/repack size is present).
- Produces: `pub fn upgrade_image_url(raw: &str, base: &Url) -> Option<Url>`: resolves against `base`, accepts only `http`/`https`, upgrades `http` to `https`, drops a URL with userinfo, returns `None` otherwise (`javascript:`, `data:`, `file:`, `ftp:`).
- Consumes: `crate::links::{post_links, parse_link}` is NOT used in the parser itself; `files` and `has_paste` come from `crate::import::post::{post_links, post_paste_link}` and `crate::links::parse_link(..).filename()`.

- [ ] **Step 1: Write failing tests in `parse.rs`** using `include_str!` of the fixture parsed with `serde_json`: `the_digest_post_is_not_a_game`; `reka_card_has_every_fact` (company list of three, sizes `3.6 GB` / `1.2 GB`, `selective == false`, date `2026-…` first 10 chars, cover `https`); `witcher_card_is_selective_with_seven_genres` (repack size `from 37.3 GB`); `witcher_files_and_paste_match_the_import_reader` (4 file names, `has_paste`); `torrent_and_updates_sections_are_dropped`; `screenshots_are_https_thumbnails`; `the_description_spoiler_keeps_its_paragraphs_and_list`; `title_entities_are_decoded`; `tracker_badge_is_not_the_cover` (a hand-written fragment whose first image is on `torrent-stats.info`); `hostile_markup_leaves_no_trace` (script, style, iframe, `onerror`, `javascript:`/`data:` image sources, `<a href="javascript:…">`: serialised model contains none of those strings); `spoiler_nesting_stops_at_depth_three`; `a_huge_text_node_is_cut`; `blocks_are_capped_at_400`; `upgrade_image_url_rules` (relative, `http` upgrade, userinfo, non-http schemes).
- [ ] **Step 2: Run** `cd crates/fitgal-core && cargo test browse` — Expected: compile failure / FAIL.
- [ ] **Step 3: Implement** `model.rs`, `parse.rs` per spec §5.3 using `scraper::Html::parse_fragment`. Walk top-level nodes, start a section at each `<h3>`, handle sections by heading prefix (`Download Mirrors`, `Game Updates` dropped; `Screenshots` to the screenshots list, cap 24, dedupe). Facts from the first `<p>` whose text holds `Repack Size:`, `Original Size:` or `Genres/Tags:`, lines split at `<br>`. Limits: text node 20,000 chars, 400 blocks, spoiler depth 3. Tracker-badge hosts: a one-entry const list (`torrent-stats.info`).
- [ ] **Step 4: Run** `cargo test browse` — Expected: PASS. Then `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` in `crates/fitgal-core`.
- [ ] **Step 5: Commit** `feat(browse): parse FitGirl posts into a typed model` (paths: the new module, lib.rs, Cargo.toml, Cargo.lock).

---

### Task 2: Fetching, caches, politeness

**Review:** per-task — network trust boundary and concurrency

**Files:**
- Create: `crates/fitgal-core/src/browse/cache.rs`, `crates/fitgal-core/src/import/fetcher/browse.rs`
- Modify: `crates/fitgal-core/src/import/fetcher.rs` (declare `mod browse;`, add a shared state field to `PageFetcher`, let `fetch_post` read the post cache), `crates/fitgal-core/src/import/mod.rs` (new `ImportError::NotFound`, `ImportError::BadResponse`, `error_kind` names), `crates/fitgal-core/src/browse/mod.rs` (`pub mod cache;`)
- Test: unit tests in `cache.rs`; wiremock tests in `crates/fitgal-core/tests/import/` (new file `browse.rs`, registered in `tests/import/main.rs`)

**Interfaces:**
- Consumes: Task 1's `parse_post`, `upgrade_image_url`, `SearchPage`, `PostDetail`, `PostCard`.
- Produces (all on `PageFetcher`, spec §5.2):
  - `pub async fn search(&self, query: &str, page: u32) -> Result<SearchPage, ImportError>`
  - `pub async fn post(&self, url: &Url) -> Result<PostDetail, ImportError>`
  - `pub async fn image(&self, url: &Url) -> Result<BrowseImage, ImportError>` where `pub struct BrowseImage { pub mime: &'static str, pub data_url: String }`
  - `#[doc(hidden)] pub fn with_rest_origin(self, origin: Url) -> PageFetcher` (tests point REST requests at the mock server, like `with_paste_origin`)
- Produces (`browse::cache`): `pub struct TtlCache<K, V>` with `new(capacity, ttl)`, `get(&mut self, key: &K, now: Instant) -> Option<V>` (V: Clone), `insert(&mut self, key: K, value: V, now: Instant)`; oldest entry out at capacity; expired entries are misses. A byte-budget variant `ImageCache` (LRU, 48 MiB) with the same style. A `UrlRegistry` (insertion-ordered, 2,000 URLs) with `add(&mut self, url: Url)` and `contains(&self, &Url)`.

- [ ] **Step 1: Write failing tests.** `cache.rs`: expiry after ttl, capacity eviction order, image LRU byte budget, registry cap. Wiremock (`tests/import/browse.rs`, using `PageFetcher::with_checks(...)`, `with_rest_origin`): `search_sends_the_expected_query` (`search`, `per_page=10`, `page`, `_fields=id,link,date,title,content`); `an_empty_query_sends_no_search_parameter`; `special_characters_in_the_query_arrive_as_one_encoded_value` (query `a&b #1 %2F "q" héros`); `paging_comes_from_the_headers` (`X-WP-TotalPages`, `X-WP-Total`); `a_digest_post_is_left_out_of_the_hits`; `a_post_with_an_off_host_link_is_skipped`; `a_page_past_the_end_is_an_empty_last_page` (HTTP 400 `rest_post_invalid_page_number`); `a_non_json_reply_is_a_clear_error` (HTML body with 200 → `BadResponse`; HTTP 403 → `Http(403)`); `a_json_object_instead_of_an_array_is_bad_response`; `a_redirect_to_an_untrusted_host_stops_without_a_request`; `a_repeated_search_is_served_from_the_cache` (mock `.expect(1)`); `post_is_served_from_the_cache_after_a_search`; `a_cache_miss_asks_for_the_slug`; `a_missing_post_is_not_found`; `fetch_post_after_a_search_makes_no_request`; `image_is_refused_unless_a_post_named_it`; `http_image_addresses_are_fetched_over_https` (registry holds the upgraded address); `two_searches_run_one_after_the_other` (delayed mock, request-overlap counter); `an_over_cap_body_is_too_large` (search cap 8 MiB: use a small override constant in tests via a `#[cfg(test)]` knob or a body just over the cap if cheap).
- [ ] **Step 2: Run** `cargo test -p fitgal-core --test import browse` and `cargo test -p fitgal-core cache` — Expected: FAIL (not defined).
- [ ] **Step 3: Implement** per spec §5.2 and §5.5. Shared state `Arc<BrowseState>` in `PageFetcher` holding one `std::sync::Mutex` over the caches and registry (never held across `.await`), `tokio::sync::Semaphore(1)` for search/post requests and `Semaphore(3)` for images. Build the REST URL with `Url::query_pairs_mut`; page cap 500, query cap 100 chars (cut by chars). Search body cap 8 MiB via the existing `read_limited`, which must also hand back the response headers (add a sibling `read_limited_with_headers` returning `(headers, body)`; keep `read_limited` as a thin wrapper). `fetch_post` consults the post cache (content HTML, links via `post_links`/`post_paste_link`) before the HTML fetch. Errors: `BadResponse` for JSON of the wrong shape, `NotFound` for an empty slug reply. Log with host and `error_kind` only.
- [ ] **Step 4: Run** the two commands above, then `cargo test -p fitgal-core`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(browse): search, post and image fetching with caches` (explicit paths).

---

### Task 3: Tauri commands and API wrappers

**Files:**
- Modify: `src-tauri/src/commands.rs` (three commands + tests), `src-tauri/src/main.rs` (register), `src-tauri/capabilities/default.json` (`allow-browse-search`, `allow-browse-post`, `allow-browse-image`), `src/lib/api.ts` (types and wrappers)
- Create: `src-tauri/permissions/autogenerated/browse_search.toml`, `browse_post.toml`, `browse_image.toml` (generated by the build; commit them like the existing ones)
- Test: `commands.rs` unit tests

**Interfaces:**
- Consumes: Task 2's `PageFetcher::{search, post, image}`.
- Produces: commands `browse_search(query: String, page: u32) -> Result<SearchPage, AppError>`, `browse_post(url: String) -> Result<PostDetail, AppError>`, `browse_image(url: String) -> Result<String, AppError>` (the data URL). TS: interfaces `PostCard`, `PostDetail`, `Section`, `Block` (discriminated on `kind`), `Run`, `SearchPage` and `browseSearch(query, page)`, `browsePost(url)`, `browseImage(url)` in `api.ts`, matching the serde shapes of Task 1.

- [ ] **Step 1: Failing tests** in `commands.rs`: `browse_post_refuses_an_untrusted_host_http_and_a_paste` (use a pure helper `checked_post_url(&str) -> Result<Url, AppError>` shared with the command); `browse_search_refuses_page_zero_and_501` (pure helper `checked_page_number`); `browse_image_refuses_a_non_url` (helper). Error messages never repeat the input.
- [ ] **Step 2: Run** `cd src-tauri && cargo test browse` — Expected: FAIL.
- [ ] **Step 3: Implement** the helpers and commands (use `state.pages`), register them, add permissions, write the `api.ts` types and wrappers.
- [ ] **Step 4: Run** `cd src-tauri && cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check`, then `pnpm check` — Expected: PASS. Delete untracked autogenerated permission files that are not `browse_*`.
- [ ] **Step 5: Commit** `feat(browse): browse commands and typed API` (explicit paths).

---

### Task 4: Pure frontend helpers and key rules

(Independent of Tasks 1 to 3: it only needs the TS types, which it declares by importing from `api.ts` after Task 3; to run in parallel it defines minimal local structural types in `browse.ts` using `Pick` over the final names, and Task 5 reconciles. If `api.ts` has no `PostCard` yet, the implementer adds the Task 3 type block verbatim from spec §5.3 and Task 3 keeps it unchanged.)

**Files:**
- Create: `src/lib/browse.ts`, `src/lib/browse.test.ts`
- Modify: `src/lib/keys.ts` and `src/lib/keys.test.ts` (`view` gains `"browse"`; same rules as `"settings"` for game shortcuts: letters, space, arrows and Delete are off; Esc stays)

**Interfaces:**
- Produces: `cardMeta(card: PostCard): string` (`"37.3 GB · RPG, Open world"`: repack size, up to two genres, `· Selective` appended when selective; missing parts are skipped; `""` when nothing), `factRows(card: PostCard): { label: string; value: string }[]` (Genres, Company, Languages, Original size, Repack size; absent ones left out), `canDownload(detail: PostDetail): boolean` (`files.length > 0 || has_paste`), `statusLine(s: { query: string; total: number; loading: boolean }): string` (`"Latest repacks"` for an empty query, `N results for "query"` with singular `1 result`), and `class ImageQueue` (`constructor(load: (url: string) => Promise<string>, limit = 3)`, `request(url: string): Promise<string | null>` deduplicating by URL, at most `limit` in flight, resolving `null` for a failure and not retrying it until `reset()`).

- [ ] **Step 1: Write failing tests**: `cardMeta` (full, no genres, selective, empty), `factRows` (omits absent), `canDownload` (links, paste only, none), `statusLine` (empty query, one result, many), `ImageQueue` (limit of 3 never exceeded, same URL requested twice loads once, a failure frees its slot and resolves `null`, `reset` allows a retry), `shortcutFor` in `browse` view (letter `r` null, `Escape` "escape", ctrl+v still "paste").
- [ ] **Step 2: Run** `pnpm test` — Expected: FAIL.
- [ ] **Step 3: Implement** as specified.
- [ ] **Step 4: Run** `pnpm test && pnpm check` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(browse): frontend helpers and key rules`.

---

### Task 5: Browse UI, sidebar entry, Download hook

**Files:**
- Create: `src/lib/browse.svelte.ts`, `src/lib/components/BrowseView.svelte`, `src/lib/components/BrowseCard.svelte`, `src/lib/components/BrowseDetail.svelte`
- Modify: `src/lib/components/Sidebar.svelte` (Browse row under Dashboard, rail icon), `src/App.svelte` (view `"browse"`, wiring, Esc order, `onDownload`), `src/lib/components/PasteDialog.svelte` (`export function openWith(url: string)`), `src/lib/sidebar.ts` only if a pure helper is needed

**Interfaces:**
- Consumes: Task 3's `api.browseSearch/browsePost/browseImage` and types; Task 4's helpers.
- Produces: `browseStore` (spec §5.6/§5.7): `query`, `draft`, `hits`, `page`, `totalPages`, `total`, `loading`, `error`, `opened: PostDetail | null`, `images: Record<string, string>`; methods `open()` (first load of "latest" once), `search(query)`, `loadMore()`, `openPost(url)`, `closePost()`, `image(url)`; no request on construction.
- `BrowseView` props: `onDownload: (url: string) => void`. `PasteDialog.openWith(url)` appends the URL to existing text on a new line, marks the source as a page like a paste does (`nextSource`), and parses at once. `App.svelte` Esc order: close an open post, else leave the view.

- [ ] **Step 1: Failing test** where logic is pure: if `browse.svelte.ts` has logic worth testing without a DOM (paging append, error state, duplicate-search guard), put it in `browse.ts` as pure reducers with tests in `browse.test.ts` first; the Svelte store stays thin.
- [ ] **Step 2: Implement** the components per spec §5.6: sidebar row (text expanded, CSS magnifier icon in the rail, `aria-pressed`, `aria-label="Browse"`, shared `dash-row` styles), `BrowseView` (search form, status line, grid `repeat(auto-fill, minmax(168px, 1fr))`, skeleton cards, empty/error states with **Try again**, **Load more**), `BrowseCard` (Dashboard card look: 2:3 `Cover`, title button covering the card, `cardMeta` line, company line, rising **VIEW** bar, hover lift, reduced-motion safe, `gameAccent({name: title})`), `BrowseDetail` (Back, cover, title, date, `factRows`, **Download** or the no-links line with `role="status"`, sections as headings/paragraphs/lists, spoilers as `<details>`, Screenshots thumbnails through `ImageQueue`, **Files (N)** `<details>`). Text only via Svelte text nodes. Images load through `browseStore.image(url)` for cards in view (IntersectionObserver) and for screenshots when the detail opens.
- [ ] **Step 3: UI checklist by hand** (AGENTS.md "UI"; no `impeccable` skill): tokens only, focus rings on card, Search, Load more, Back, Download; rail icon labelled; reduced motion; 32 px targets; no emoji/gradients/eyebrows. Fix what fails.
- [ ] **Step 4: Run** `pnpm check && pnpm test` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(browse): Browse view, detail and Download hook`.

---

### Task 6: Requirements and docs (controller)

**Files:** `docs/requirements/2026-11-21-fitgal-dl-requirements.md` (B8 "Specified and built", FR-56 to FR-58, FR-2a and NFR-7 sentences, stack line for `scraper`). Done by the controller after Task 5; committed with the live-check fixes.
