# B8: FitGirl search and browse

Status: approved for build (owner pre-approval, overnight run) · Date: 2026-11-27 · Requirements: §11.1 B8, FR-2a, NFR-7 · Builds on: B2 (`docs/specs/2026-11-25-fitgirl-page-import.md`), B3 (`docs/specs/2026-11-26-selective-download.md`), B5 and B10 (`docs/specs/2026-11-26-launcher.md`)

## 1. Intent

Finding a game today means leaving the app, searching the FitGirl site in a browser, opening the post, and pasting its URL into the add box. B8 brings the search into the app:

- A **Browse** view, entered from the left sidebar next to the Dashboard entry. It opens on the site's latest repacks, and the user can search.
- Results are **game cards** in the Dashboard's look: cover, title, repack size, genres, company. All of it is read from the FitGirl post itself.
- Opening a card shows the **whole post**, formatted natively: facts, description, repack features, screenshots and the file list. No web page, no remote scripts.
- **Download** hands the post to the existing add flow (B2 page import, B3 review screen). A post with no `fuckingfast.co` links shows a plain error instead of the button.

## 2. Goals, non-goals, anti-goals

**Goals**
- G1. Search and browse `fitgirl-repacks.site` inside the app, with covers, in a Dashboard-style grid, with paging.
- G2. A native detail view of one post. Everything shown is plain text or an image the app fetched itself.
- G3. Download reuses B2 and B3 unchanged: the user still reviews the files and chooses the folder.
- G4. The site is treated gently: few requests, serial, cached, nothing automatic in the background.
- G5. Works in the collapsed sidebar rail, with the keyboard, and with reduced motion.

**Non-goals**
- Reading a post's comments, or posts from other sites. Opening a post in a browser. Links inside the post are shown as plain text and are not clickable (they point at hosts the app does not trust).
- Torrent and magnet links, other file hosts (DataNodes and the like), and the "Game Updates" section of a post. They are dropped (§5.3).
- Bookmarks, history, filters by genre, sorting options. The site's own relevance order is kept.
- Starting a download in one click without the review screen.
- Remembering search results across app restarts.

**Anti-goals**
- Any request to a page host outside `fitgirl-repacks.site` (FR-2a). The paste host is not contacted by browsing.
- Rendering site HTML. The UI never receives HTML and never uses `{@html}`; the backend turns the post into a small typed model (§5.3).
- A request on every keystroke, a request burst, or a background crawl.
- The webview fetching an image itself. The CSP stays closed.

## 3. Evidence (2026-11-26, one search, a handful of requests, nothing downloaded)

- The HTML search page `/?s=<query>` returns 200 (the User-Agent `FitGal-DL/<version>` is enough) with 10 posts per page and a pager (`/page/N/?s=…`). **Each result is only an excerpt of text: it holds no cover picture.** A card with a cover would need one extra request per result, 10 per page.
- The site is WordPress, so its REST API is on: `GET /wp-json/wp/v2/posts?search=<q>&per_page=10&page=<n>&_fields=id,link,date,title,content` returns the **same search, 10 posts, full post content, in one request** (about 0.5 MB, 5 s). The headers `X-WP-Total` and `X-WP-TotalPages` give the paging. Without `search` it lists the newest posts. A page past the end answers HTTP 400.
- **The content is the post body.** In all 7 repack posts seen it has this shape:
  - `<h3>` title line, then a `<p>` with the cover `<img>` (first image of the content) followed by lines `Genres/Tags: <a>…</a>, …`, `Company:` or `Companies:`, `Languages:`, `Original Size:`, `Repack Size:` (for example `from 37.3 GB [Selective Download]`);
  - `<h3>Download Mirrors (Direct Links)</h3>` with a `<ul>`; the FuckingFast `<li>` holds the paste link and a hidden spoiler with every `fuckingfast.co` link (the same list B2 reads);
  - `<h3>Download Mirrors (Torrent)</h3>`, sometimes `<h3>Game Updates – Direct Links only</h3>`;
  - `<h3>Screenshots (Click to enlarge)</h3>` with `<a><img></a>` thumbnails;
  - `<h3>Repack Features</h3>` with a `<ul>`;
  - a `div.su-spoiler` whose `.su-spoiler-title` is `Game Description`, holding `<p>`, `<ul>` and `<b>` text; sometimes a `<p><b>Backwards Compatibility</b></p>` block.
  - Tags used across the posts: `a br li div span p img h3 ul strong b ol style video source hr`.
- **Not every post is a game.** Search results include "Updates Digest", "Upcoming repacks" and the like. They have no facts block.
- **Images sit on several hosts**: `i*.imageban.ru` (covers), `s01.riotpixels.net` (screenshot thumbnails, written as `http://`), `torrent-stats.info` (a tracker badge, not a cover), and the site itself. `https` works on `s01.riotpixels.net`. `i2.imageban.ru` timed out once from this network, so a missing image is a normal case.
- The site sits behind DDoS-Guard and answered HTTP 403 to repeated curl probes the night before (owner note). Hence caching, serial requests and no automatic bursts (§5.5).

## 4. Approaches

| | Source of results | Trade-off |
|---|---|---|
| **A (chosen)** | WordPress REST API: one request per page of 10, with the full post content | One request gives card, detail and the links for Download, so opening a card and pressing Download cost no more requests. JSON, so no page scraping for the list. Ties us to the REST route staying on (the site has had it on for years; an HTTP error shows as a normal error). |
| B | HTML search page `/?s=`, then one HTML fetch per result for its cover | The "obvious" reading of the owner's note, but 11 requests per page of results against a site that already answered 403 to bursts. |
| C | HTML search page for the list, no covers | One request per page, but the cards have no cover, which the owner asked for. |

A is the same search engine as `/?s=`, in a form that carries the data. The post body is still HTML, so it is parsed (§5.3).

## 5. Design

### 5.1 Trust (FR-2a, NFR-7)

- **No new host.** The REST route lives on `fitgirl-repacks.site`, so it passes `check_page_trusted` like any post. The same `PageFetcher` client (20 s timeout, redirect hops checked, no cookies, `FitGal-DL/<version>` User-Agent) makes the call. The query string is built with `Url::query_pairs_mut`, never by string concatenation.
- **Images** reuse the existing cover rule (FR-2a, FR-54): `https` on a domain name (no IP, no `localhost`, no `.local`) on the first request and on every redirect hop, at most 5 MiB, and a PNG, JPEG, WebP or GIF by its first bytes. Two additions for B8:
  1. **Only URLs the backend itself read from a post.** The backend keeps a registry of the image URLs it extracted from posts (cover and screenshots). `browse_image` fetches only a URL in that registry, so the webview cannot use the command as a general fetcher. Registry: at most 2,000 URLs, oldest dropped first.
  2. **`http` addresses are upgraded to `https`** when extracted (the site's own `Content-Security-Policy: upgrade-insecure-requests` does the same in a browser). The registry holds the upgraded address.
- NFR-7 is widened by one sentence: browsing contacts `fitgirl-repacks.site` (search and posts) and the image hosts named by those posts, only after the user opens the Browse view, searches, opens a post or scrolls to a picture. The paste host is not contacted.
- Logs carry the host and the error kind only; never the query, a post path or an image address.

### 5.2 Fetching (`crates/fitgal-core/src/browse/`, new module; `PageFetcher` gains the calls)

`//!` docs say: reads the FitGirl post list and post bodies through the trusted page fetcher. The parsing is pure (HTML text in, typed values out) and apart from the network code.

- `PageFetcher::search(query: &str, page: u32) -> Result<SearchPage, ImportError>`:
  - the query is trimmed, at most 100 characters, and an empty query means "latest" (no `search` parameter);
  - `page` starts at 1; at most `MAX_PAGE` (500);
  - GET `https://fitgirl-repacks.site/wp-json/wp/v2/posts` with `per_page=10`, `page`, `_fields=id,link,date,title,content` (and `search` when there is a query); a 200 with `X-WP-TotalPages` and `X-WP-Total` headers;
  - body cap 8 MiB for this call (ten posts have measured up to about 2 MB), checked while streaming like every body;
  - HTTP 400 with `rest_post_invalid_page_number` is "no more pages", not an error: an empty `SearchPage`;
  - each post's `link` must itself pass `check_page_trusted` and `page_kind == Post`, else the post is skipped (the boundary rule: a response is not trusted just because the request was);
  - the posts' HTML bodies are put into the **post cache** (§5.5), then parsed (§5.3) into cards; posts with no facts (digests) are dropped, so a page can hold fewer than 10 cards.
- `PageFetcher::post(url: &Url) -> Result<PostDetail, ImportError>`: from the post cache when the post is there; else one REST request `…/posts?slug=<last path segment>&_fields=…`. A reply with no post is `ImportError::NotFound`. Used when a result card is opened after a restart of the view or after the cache expired.
- `PageFetcher::fetch_post` (B2 import) first reads the **post cache**, so **Download** after browsing makes no second request for the post. A miss falls through to the HTML page fetch as today.
- `PageFetcher::image(url: &Url) -> Result<BrowseImage, ImportError>`: registry check, then the image client; the result is `{ mime, data_url }` (a `data:` URL, as library covers are). Parallel image fetches: at most 3. Results go to an in-memory image cache (§5.5).
- Search and post requests go **one at a time**: a `Semaphore(1)` inside the fetcher, so even a UI bug cannot make a burst.

New `ImportError` variants: `NotFound` (`that post was not found`), `BadResponse` (`the site answered in an unexpected form`, for JSON that is not the expected shape). Both get `error_kind` names.

### 5.3 Parsing a post into a typed model (pure, `browse/parse.rs`)

New crate: **`scraper`** (default features off), the HTML5 parser used by browsers' engines (`html5ever`, already compiled into the app through Tauri) with CSS selectors. The post HTML is malformed (unclosed `<li>`, stray `</p>`, unquoted `href`), so a hand-written scanner would be a source of bugs, and the "no HTML parser crate" argument of B2 held only for reading `href`s.

`parse_post(link, title_html, date, content_html) -> Option<PostDetail>` (all inputs are text; no network):

```
PostCard   { url, title, date, cover: Option<String>, genres: Vec<String>, company: Option<String>,
             languages: Option<String>, original_size: Option<String>, repack_size: Option<String>,
             selective: bool }
PostDetail { card: PostCard, sections: Vec<Section>, screenshots: Vec<String>,
             files: Vec<String>, has_paste: bool }
Section    { heading: Option<String>, blocks: Vec<Block> }
Block      = Paragraph { runs: Vec<Run> }
           | List { ordered: bool, items: Vec<Vec<Run>> }
           | Spoiler { title: String, blocks: Vec<Block> }
Run        { text: String, bold: bool }
```

- **Title**: `title.rendered` with entities decoded (parse as a fragment and take the text).
- **Date**: the first 10 characters of `date` (`YYYY-MM-DD`).
- **Facts**: the first `<p>` whose text has `Repack Size:` or `Original Size:` or `Genres/Tags:`. Its lines (split at `<br>`) are matched by the text before the first `:`, case-insensitive: `genres/tags` (the anchor texts, in order), `company` or `companies` (the text, split at `, `), `languages`, `original size`, `repack size`. A `[…]` mark in a value is removed and `[Selective Download]` sets `selective`. A post without a facts paragraph is **not a game post**: `parse_post` returns `None` for the search list, but `post(url)` for a direct URL still returns a detail with empty facts.
- **Cover**: the first `<img>` with an `http(s)` `src` in the content, upgraded to `https`, not on `torrent-stats.info` (a tracker badge, seen twice in the sample; the rule is "skip images whose host is a known tracker-badge host", a one-entry list). A relative address is resolved against the post URL. `None` when there is none.
- **Sections**: the content's top-level nodes are walked in order; every `<h3>` starts a new section. A section's heading decides what happens to it (case-insensitive prefix):
  - `Download Mirrors` and `Game Updates`: **dropped** (non-goals). The paste link and the `fuckingfast.co` links in them are still read for `files` and `has_paste`, using `post_links` and `post_paste_link` from B2 on the same HTML, so Download and the file list agree with the import.
  - `Screenshots`: not rendered as blocks; every `<img>` `src` in it becomes a `screenshots` entry (https-upgraded, deduplicated, at most 24).
  - every other section: its blocks are kept. A section with no blocks is dropped (the title `<h3>` and the facts paragraph leave nothing behind).
  - Content before the first `<h3>`: a section with `heading: None`.
- **Blocks**, by element, with no attributes kept:
  - `<p>`, and loose text and inline runs at the top level: a `Paragraph`; `<br>` becomes `\n` in a run; `<b>` and `<strong>` set `bold`; every other inline element (`a`, `span`, `em`…) contributes its text only. Empty paragraphs are dropped.
  - `<ul>`/`<ol>`: a `List`; each `<li>`'s text is one item (a nested list is flattened into its item's text).
  - `div.su-spoiler`: a `Spoiler` whose title is its `.su-spoiler-title` text (with `Click to show direct links` spoilers never reached, as they sit in dropped sections) and whose blocks are the rest of its content, to a nesting depth of 3.
  - Any other element (`div`, `hr`, `style`, `video`, `script`, `iframe`, `form`…): `style`, `script`, `video`, `iframe`, `form` and `img` are skipped; `div` and the like are walked for their children; nothing else is emitted.
  - Whitespace is collapsed inside a run except for `\n` from `<br>`. A text node over 20,000 characters is cut there (a guard against a hostile body). At most 400 blocks per post.
- **Files**: `post_links(content)` (B2) mapped through `parse_link` to `filename()`, in page order. `has_paste` is `post_paste_link(content).is_some()`.
- **Sanitising is by construction**: the model has no HTML, no URL except `https` image addresses and the post's own URL, and the UI draws text with Svelte's text nodes. There is no sanitiser to bypass.

### 5.4 Commands (`src-tauri/src/commands.rs`, `api.ts`)

| Command | Arguments | Result |
|---|---|---|
| `browse_search` | `query: string, page: number` | `SearchPage { hits: PostCard[], page, total_pages, total }` |
| `browse_post` | `url: string` | `PostDetail` |
| `browse_image` | `url: string` | `string` (a `data:` URL) |

- Each command checks its input at the boundary: `browse_post` needs `check_page_trusted` and `page_kind == Post` (same message wording as `fetch_page`), `browse_search` needs `page` of 1 to 500, `browse_image` goes to the registry check. Failures are `AppError`s with a message that never repeats the query or an address.
- Permissions: `allow-browse-search`, `allow-browse-post`, `allow-browse-image` are added to `capabilities/default.json` and generated like the others.

### 5.5 Caching and politeness

- **Search cache**: `(lowercased trimmed query, page) → SearchPage`, 10 minutes, at most 30 entries (oldest out). Repeating a search, going back to a page, or reopening Browse costs nothing within 10 minutes.
- **Post cache**: `post URL → content HTML`, filled by every search and by `post(url)`; 10 minutes, at most 60 entries. It serves `browse_post` and `fetch_post` (Download).
- **Image cache** (backend): `URL → data URL`, at most 48 MiB, least recently used out. The frontend keeps its own map for the session (like `coverCache`), so a card never asks twice.
- All caches are in memory behind one `std::sync::Mutex` in the fetcher; a lock is never held across an `await`.
- The user's search is sent only on **Enter** or the **Search** button, never per keystroke. Opening the view loads page 1 of "latest" once.
- The frontend asks for images only for cards on screen (§5.6) and queues them at most 3 at a time; a failed image is not retried until the view is reopened.
- An in-flight request for the same key is shared by the caller side: the UI does not start a second search while one runs (the button is disabled).

### 5.6 The UI

**Entry.** In `Sidebar.svelte`, a second row under the Dashboard entry: **Browse**. Expanded, it is a text row like Dashboard's. In the collapsed rail it is an icon-only button (a magnifier drawn with CSS, like the Dashboard's grid mark) with `aria-label="Browse"`, a `title`, and `aria-pressed`. Both rows share the `dash-row` styling. `App.svelte` gets `view: "library" | "dashboard" | "browse" | "settings"`.

- The sidebar state rule: Browse does not collapse the sidebar (it keeps the user's choice, like Settings). `isCollapsed` is not changed.
- `keys.ts` `view` gains `"browse"`. Shortcuts that act on the selected game (space, R, Delete, arrows) are off in Browse, as in Settings. Esc: closes an open post first; with none open it goes back to the library.

**Browse view** (`BrowseView.svelte`, state in `browse.svelte.ts` so it survives leaving and returning):
- Top: a search field (label `Search FitGirl`, placeholder `Search FitGirl repacks`), a **Search** button, and a status line (`Latest repacks` or `N results for "query"`).
- Below: a card grid, `repeat(auto-fill, minmax(168px, 1fr))` like the Dashboard, scrolling inside the main area. Under it: **Load more** while `page < total_pages`.
- States: loading (skeleton cards, `aria-busy`), no results (`Nothing found for "query".`), failure (`ErrorStrip`-style line with **Try again**; the message is the `AppError` text), and the normal grid.

**Card** (`BrowseCard.svelte`): the B5 card look. A 2:3 cover (`Cover.svelte` with the generated cover until, or instead of, the picture), a strip with the title in the display face (two lines, ellipsis, `title` tooltip), a muted line `37.3 GB · RPG, Open world` (repack size, then up to two genres; `Selective` appended when the repack is selective), and the company line. The accent colour comes from `gameAccent({name: title})`. On hover or focus the card lifts as the Dashboard card does and a bar rises from the bottom reading **VIEW**. The title button covers the whole card (one tab stop), exactly the Dashboard pattern. No emoji, no gradient except the existing cover fade.

**Detail** (`BrowseDetail.svelte`, replaces the grid in the same view, **Back to results** button first in tab order):
- Header: the cover (portrait, 200 px wide) beside the title (display face), the date, and a facts list: Genres, Company, Languages, Original size, Repack size.
- **Download** (primary, in the game's accent colour, next to the facts). It is shown when the post has FuckingFast links or a paste (`files.length > 0 || has_paste`). Pressing it opens the add dialog with the post URL already in the text box, parsed at once; the user then goes through the normal review (B3). With `files.length === 0 && !has_paste` the button is replaced by the line **This post has no FuckingFast links, so it cannot be downloaded here.** in the muted-red error colour with `role="status"`.
- Sections in order: description and every other section the post has, as headings, paragraphs and lists; spoilers as `<details>`; **Screenshots** as a wrap of thumbnails (each loaded lazily, 3 at a time; a failed one is a blank tile with the generated stripe); **Files** as a `<details>` titled `Files (N)` with the file names, one per line, in a scrollable box capped at 320 px.
- Typography follows the app: body in Inter, section headings in the display face, line length capped at 72ch.

**Add dialog hook.** `PasteDialog` gains `export function openWith(url: string)`: sets the text to `url`, marks the source as a page (`nextSource`, as a paste does), and parses at once. `App.svelte` calls it with `pasteOpen = true`. Nothing else in the add flow changes, and an already-open dialog keeps its text (the URL is appended on a new line, like the clipboard shortcut does).

### 5.7 Frontend modules

- `src/lib/browse.ts` (pure, tested): `cardMeta(card) -> string` (the muted line), `factRows(detail)`, `statusLine(state)`, `canDownload(detail)`, a small `ImageQueue` (limit 3, dedupe by URL).
- `src/lib/browse.svelte.ts`: the store (query, hits, page, total pages, loading, error, open post, `images` map), built on `api.ts`.
- `src/lib/api.ts`: types `PostCard`, `PostDetail`, `Section`, `Block`, `Run`, `SearchPage`, and the three wrappers.

## 6. Tests

- **Fixtures** (real, trimmed to keep them small, saved 2026-11-26): `crates/fitgal-core/tests/fixtures/browse-search.json`, a REST reply array of three posts: an "Updates Digest" (no facts), REKA (small, complete) and The Witcher 3 (long; mirror lists cut to a few links, with a paste link, a hidden list, a torrent section, screenshots, features, a description spoiler and a "Backwards Compatibility" block). The header values `X-WP-Total` and `X-WP-TotalPages` are set by the wiremock test.
- `parse.rs` (no network): digest gives `None`; REKA gives every card fact, `Companies` split into three, no `selective`; Witcher gives `selective`, the cover from the first image, 7 genres, `files` with 4 names and `has_paste`; torrent and updates sections are absent; the screenshots list holds the thumbnails, upgraded to `https`; the description is a `Spoiler` or a section with paragraphs and list items; entities are decoded in title and text; `<script>`, `<style>`, `<iframe>`, an `onerror` attribute and a `javascript:` link in a hand-written hostile fragment leave no trace in the model; deep nesting stops at depth 3; a 30,000-character text node is cut.
- `PageFetcher` with wiremock (`with_check` trusting the local server, as the existing tests do): search builds the expected query (`search`, `per_page`, `page`, `_fields`) and returns cards with paging from the headers; an empty query sends no `search`; HTTP 400 `rest_post_invalid_page_number` is an empty last page; a post whose `link` is off-host is skipped; a 302 to an untrusted host stops with `Untrusted` and the target gets no request; the second identical search is served from the cache (the mock expects one hit); `post()` is served from the cache after a search, and a miss does one slug request; a post missing from the reply is `NotFound`; `fetch_post` after a search makes no request; the image registry refuses an address that no post named; `http` image addresses are upgraded; two search calls at once run one after the other (a mock with a delay and a request counter).
- `commands.rs`: `browse_post` refuses an untrusted host, `http`, and a paste address; `browse_search` refuses page 0 and page 501.
- `trust.rs`: unchanged (the existing tests cover the rules this feature reuses).
- Frontend (`vitest`): `cardMeta`, `factRows`, `statusLine`, `canDownload` (links, paste only, none), `ImageQueue` (limit, dedupe, a failure frees its slot), `shortcutFor` in `browse` view (letters off, Esc on).
- UI checklist by hand (AGENTS.md "UI"; the `impeccable` skill is not installed here): colours only from tokens, no glass or gradient, no eyebrow labels, focus ring visible on card, Search, Load more, Back and Download, rail icon legible and labelled, reduced motion removes the lift and rising bar, target sizes at least 32 px.
- **Live check** (`pnpm tauri dev`, owner data backed up and restored): Browse opens on latest, a search, a card opens, the detail shows the sections, Download opens the add dialog with the URL and the review screen lists the files. One search and one post fetch against the real site, nothing downloaded. A mock "no links" post is checked with a fixture-driven build only if the real site has none handy; otherwise it is covered by unit tests.

## 7. Requirements updates

- §11.1 B8: "Specified and built", spec path, as implemented.
- New **FR-56** (Browse view), **FR-57** (native post detail and Download), **FR-58** (politeness and caching), and the FR-2a/NFR-7 sentences of §5.1.
- §7 stack: `scraper` added to the Rust crates.

## 8. Decisions on the owner's behalf

Recorded in `OVERNIGHT-2026-11-26.md`. In short: the REST route over the HTML page (§4); load-more paging with the site's own page numbers; send on Enter only; latest posts as the empty search; no clickable links in a post; screenshots as thumbnails only; images fetched by the backend under the FR-54 rule plus a per-address registry; `scraper` as a new crate; Download opens the add dialog (not a silent import).

## 9. Left to the builder

- File and type names inside `browse/`, the exact CSS within the tokens, the skeleton card look, the magnifier icon drawing, and the wording of states not quoted above.
- Whether `ImageQueue` lives in `browse.ts` or its own file.
