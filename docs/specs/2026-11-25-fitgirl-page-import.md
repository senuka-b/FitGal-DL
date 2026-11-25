# B2: Import from a FitGirl page

Status: draft for approval · Date: 2026-11-25 · Requirements: §11.1 B2, FR-2a, NFR-7 · Builds on: B1 (`docs/specs/2026-11-25-link-origin.md`), trusted domains (`docs/specs/2026-11-25-trusted-domains.md`)

## 1. Intent

Today the user has to open a FitGirl post, expand the FuckingFast list, and copy up to 1,500 links by hand. With B2 the add box also takes the page itself, and the app collects the links:

- a FitGirl **post URL**, for example `https://fitgirl-repacks.site/the-last-of-us-part-1/`;
- a FitGirl **paste URL**, for example `https://paste.fitgirl-repacks.site/?4e9d5110a8fd8f09#JA22…`;
- `fuckingfast.co` **links**, as today.

These can be given together, in any mix. They become one game when they belong to the same release. When they hold two or more releases, the user is told and chooses: one game per release, or cancel (owner).

The game remembers the page it came from (B1 `Origin`), so the user can always tell which download belongs to which post.

## 2. Goals, non-goals, anti-goals

**Goals**
- G1. A post URL or paste URL in the add box turns into its `fuckingfast.co` rows. They go through the same checks as pasted links (FR-1 to FR-4: host, id, filename, duplicate, already in queue).
- G2. Inputs that share one release make one game. Two or more releases open a dialog: **Make N games** or **Cancel**.
- G3. A game from a page stores `Origin::Page { url }`. The URL passes the page trust check before it is stored.
- G4. Only `fitgirl-repacks.site` and `paste.fitgirl-repacks.site` are contacted, over `https`, and only because the user put such a URL in the add box (NFR-7, FR-2a).
- G5. Every failure is a visible row: an untrusted page, a fetch that failed or timed out, a page with no FuckingFast links, a paste in a format we do not support.
- G6. (B1 open item, owner: include it.) A game's release label stays current after one of its files is removed.

**Non-goals**
- Other FitGirl mirrors and look-alike domains. They are refused (owner).
- Other file hosts on the post (DataNodes and others). Their links are skipped quietly, without a row each.
- Reading the headings in a paste ("Only updated files…", "Download links"). Every `fuckingfast.co` link in it is taken (§3).
- Choosing files before adding (B3), scheduling (B4).
- Re-fetching an origin later, or making the origin clickable.
- Using the CDP browser for import.

**Anti-goals**
- Any request to a host outside the page allowlist, including through an HTTP redirect.
- Adding a page host to the **download** allowlist. A download that redirects to `fitgirl-repacks.site` stays untrusted.
- A paste key, paste id or post path in a log line. Logs carry the host only (requirements §3).
- Guessing when a paste's format is unknown. It fails with a clear message.
- Silently putting two releases in one game.
- An import that waits behind downloads or needs Chrome.

## 3. Evidence (2026-11-25, pages and pastes only, nothing downloaded)

- **Post pages are plain HTML.** They return 200 with no Cloudflare check, even with curl's default User-Agent.
- **The post holds the full list.** Under "Download Mirrors (Direct Links)", the `<li>` with "Filehoster: FuckingFast" links to the paste and also contains a hidden "Click to show direct links" box with every `fuckingfast.co` link as `<a href>`. The Last of Us has 112 links there, the same set as its paste. Only the order of the `fg-optional-*` files differs.
  - Across 27 posts from listing pages 1 to 500, the post's hidden list and the decrypted paste hold the same set of links every time (2 to 112 links each).
- **Small repacks** link their single `fuckingfast.co` file straight from the post, with no paste.
- **Posts with no FuckingFast mirror exist**: digests, "upcoming repacks", and most posts on listing pages 500 to 600 (older releases).
- **The paste site is PrivateBin 1.6.22.** `GET /?<id>` with header `X-Requested-With: JSONHttpRequest` returns JSON. All 27 pastes used the same format:
  - `v: 2`
  - `adata: [[iv_b64, salt_b64, 100000, 256, 128, "aes", "gcm", "zlib"], "markdown", 0, 0]`
  - `ct`: base64 ciphertext with the GCM tag at the end.
- **Decryption** (done in a throwaway script, then thrown away):
  1. the key is the base58 text after `#`, giving 32 bytes;
  2. derive a 32-byte key with PBKDF2-HMAC-SHA256, using the salt and the iteration count from `adata`;
  3. AES-256-GCM with the IV from `adata`, the GCM tag of 128 bits, and as additional data the compact JSON of `adata` (as JS `JSON.stringify` writes it);
  4. raw-deflate decompress (zlib was named, but it is a raw stream with no header);
  5. JSON `{"paste": "<markdown>"}`.
- The paste text is a markdown list (`- https://fuckingfast.co/…`), sometimes with more than one section. One post (Onimusha) has "Only updated files…" first, then "Download links". The post's hidden list holds both sections too.
- One page fetch timed out once out of about 70.

## 4. Approaches

| | Post URL | Paste URL | Trade-off |
|---|---|---|---|
| **A (chosen by the owner)** | Read the hidden list from the post HTML | Decrypt in Rust | No browser, fast, testable offline. About 6 new crates (§5.6). Tied to PrivateBin format v2, which is versioned, so a change fails clearly |
| B | As A | Open in the CDP browser and read the decrypted page | No new crates. Shares the resolver's single tab (an import waits behind downloads) or needs a second Chrome. Slow and hard to test |
| C | Follow the post to its paste, then as A or B | As A or B | One path for both inputs, but one more fetch per post, and a paste reader is still needed |

The owner chose A after the 27-post consistency test in §3.

## 5. Design

### 5.1 Trust (`trust.rs`)

- `pub const PAGE_HOSTS: [&str; 2] = ["fitgirl-repacks.site", "paste.fitgirl-repacks.site"]`.
- `pub fn check_page_trusted(url: &Url) -> Result<(), Untrusted>`. Same rule as `check_trusted` (`https` only, exact host after `url` parsing, no IP, no suffix or substring), with `PAGE_HOSTS` as the list.
- `TRUSTED_HOSTS` and `check_trusted` do **not** change. Downloads never trust a page host.
- The module doc says it holds two lists: download hosts and page hosts.
- Tests: both hosts pass; `www.fitgirl-repacks.site` fails (it is not in the list); the look-alikes from requirements §11.1 fail (`fitgirlrepacks.co`, `fitgirl-repacks.cc`, `fitgirl-repacks.website`, `fitgirl-repacks.site.evil.com`); `http` fails; a page host fails `check_trusted`, and a download host fails `check_page_trusted`.

### 5.2 Telling inputs apart (`links.rs`)

Each candidate from `candidates(text)`, the same lines or `href`s as today, is sorted into one of these:

- a **link**: host in `LINK_HOSTS`. Handled exactly as today.
- a **page**: host in `PAGE_HOSTS`, `https`, and `check_page_trusted` passes:
  - **post** when the host is `fitgirl-repacks.site` and the path is not `/`;
  - **paste** when the host is `paste.fitgirl-repacks.site`, the query is a 16-character hex id, and the fragment is a base58 key. A paste URL with no `#key` is rejected with `paste link has no key`.
- anything else: rejected as today (`WrongHost` and the others). A look-alike FitGirl domain is a `WrongHost` row whose message names the host and says only `fitgirl-repacks.site` pages and `fuckingfast.co` links are accepted.

The paste id and key never appear in a row message or a log. A page row shows the URL as the user typed it, because that is their own input.

### 5.3 Fetching a page (`import/` module in `fitgal-core`, new)

`//!` module doc: reads the `fuckingfast.co` links from a FitGirl post or paste. Pure parts and the network part are kept apart, so the pure parts are tested without a network.

**Client.** A `PageFetcher` holds its own `reqwest::Client`. It is not the download client, and it sends no browser cookies.
- Timeout of 20 s for each request.
- The body is capped at 4 MiB. A larger page is an error.
- The User-Agent is `FitGal-DL/<version>`. The probe in §3 showed no browser User-Agent is needed.
- Redirect policy: every hop must pass `check_page_trusted`, with at most 5 hops. An untrusted hop stops with `ImportError::Untrusted { host }`, and the target gets no request. The same test seam as the trusted-domains spec applies: `PageFetcher::with_check(fn(&Url) -> Result<(), Untrusted>)` lets wiremock tests trust `127.0.0.1`.

**Post** (`fetch_post(url) -> Result<Vec<String>, ImportError>`):
1. GET the page. Anything but a 200 is `ImportError::Http(status)`.
2. `post_links(html)` (pure): every `href` value (the existing `href` scanner) whose parsed host is in `LINK_HOSTS`, in page order. HTML entities like `&#038;` are decoded. Exact duplicates are dropped; `parse_batch` reports any others later.
3. If that is empty, `post_paste_link(html)` (pure): the `href` of the `<a>` whose text is `Filehoster: FuckingFast`, if its host is `paste.fitgirl-repacks.site`. If there is one, it is fetched as a paste (step **Paste**) and its links are returned. This covers a post that has no inline list, which was not seen in §3 but costs little.
4. Still empty: `ImportError::NoLinks`.

Other hosts on the post (DataNodes and others) are dropped in step 2 and never become rows.

**Paste** (`fetch_paste(url) -> Result<Vec<String>, ImportError>`):
1. GET `https://paste.fitgirl-repacks.site/?<id>` with `X-Requested-With: JSONHttpRequest`. The fragment is never sent; `reqwest` drops it, and the code does not add it. A JSON `status` other than `0` is `ImportError::PasteGone`.
2. `decrypt_paste(json, key) -> Result<String, ImportError>` (pure) follows §3 exactly. It refuses anything else as `ImportError::UnsupportedPaste`, naming the field: `v != 2`; a cipher other than `aes`/`gcm`; a key size other than 256; a tag size other than 128; compression other than `zlib` or `none`; an iteration count outside 1 to 1,000,000 (a guard against a hostile page making the app spin).
   - A bad key or bad data is `ImportError::DecryptFailed`.
   - The decompressed text is capped at 4 MiB.
   - The additional data is `serde_json::to_string(&adata)` of the parsed array. This gives the same compact bytes as JS `JSON.stringify` for the strings and integers PrivateBin uses. A test pins this against the real paste in §6.
3. `paste_links(markdown)` (pure): every `https://` URL in the text whose host is in `LINK_HOSTS`, in order, with the markdown bullet stripped as `strip_bullet` does today.

**`ImportError`** (`thiserror`). The messages are short, for the user, and carry no path, id or key:

| Variant | Message |
|---|---|
| `Untrusted { host }` | `untrusted domain: {host}` |
| `Network` | `could not reach the page` (timeouts too) |
| `Http(u16)` | `the page answered HTTP {status}` |
| `TooLarge` | `the page is too large` |
| `NoLinks` | `no FuckingFast links on this page` |
| `PasteGone` | `the paste no longer exists` |
| `UnsupportedPaste(&'static str)` | `paste format not supported ({field})` |
| `DecryptFailed` | `the paste could not be decrypted (wrong key?)` |

Each failure logs one `warn!` with the host and the variant name only.

### 5.4 The add flow (commands and `parse_batch`)

Fetching is slow, and the dialog re-parses while the user types. So each page is **fetched once per dialog session**, and the parse itself stays pure.

- **`parse_links(text, pages)`**. `pages: Vec<FetchedPage>` is what the dialog has fetched so far:
  - `FetchedPage { url: String, result: Ok(links) | Err(message) }`.
  - The core gets a pure `parse_input(text, pages, known_ids) -> ParsedInput`. Each page candidate becomes a `BatchRow::Page { raw, kind: post | paste, state }`, where `state` is one of:
    - `fetching`: not in `pages` yet;
    - `failed { message }`;
    - `done { count }`.
  - The links of a `done` page are then parsed as if pasted, in place, after the page row. Each `BatchRow::Accepted` gains `from_page: Option<String>`, the page URL it came from (`None` for a loose link). This changes the `Accepted` wire shape; `api.ts` follows. Counts of "N links" count `Accepted` rows only, as today. *(Builder's call, confirmed.)*
  - Duplicate and already-in-queue checks run over the whole input in order, so a link listed by a post and pasted by hand shows once, then `Duplicate`.
- **`fetch_page(url) -> FetchedPage`** (new command). It checks `check_page_trusted` again (the boundary rule) and runs `fetch_post` or `fetch_paste`. It never returns `Err` for an import failure; that goes into `result`. Only a stopped app is an `AppError`.
- **The dialog** (`PasteDialog.svelte`):
  - After each parse, it calls `fetch_page` for every `fetching` page row it has not asked for yet.
  - It keeps a `Map<url, FetchedPage>` and re-parses when an answer arrives.
  - `reset()` clears the map.
  - The parse-count guard already drops late answers; fetch answers for a URL that is no longer in the text are kept in the map but do nothing.
  - A `failed` page row has a **Retry** control. It removes that URL from the map, so the next parse fetches it again. Editing the text does not re-fetch a failed page. *(My call: §3 saw one timeout in about 70 fetches.)*
  - **Add** is disabled while any page row is `fetching`.
  - The orchestration (which pages still need a fetch) is a pure function in `src/lib/` with unit tests, like `origin.ts`.

### 5.5 Grouping into games (`links.rs`, pure)

`group_batch(rows) -> Vec<BatchGroup>` over the accepted rows, in paste order. **The group key is the release when there is one, else the page.** Files from different pages never merge unless they share a release name. *(My call, from the owner's "one game if it fits": two separate posts are two games.)*

- `BatchGroup { release: Option<String>, origin_url: Option<String>, links: Vec<raw>, suggested_name }`.
- A tagged file joins the group of its `release_name`, wherever it came from.
- An untagged file from a page (`setup-FIXED.exe`, `fg-optional-*`, or the whole page for a small untagged repack) joins the group of the first tagged file **from the same page**. If that page has no tagged file, the page gets its own group with `release: None`.
- An untagged loose link joins the first group of the batch, even when it is listed before that group's first file, so one game stays one game. If no file in the batch has a release or a page, the loose links form one group with `release: None`.
- `origin_url` is the first page URL that supplied a link to the group. A group made only of loose links has `None`.
- `suggested_name` is the group's release, else `suggest_name` of its first file, which is today's rule.
- Worked cases, each a `group_batch` test:
  - A post plus its own paste: same links, so the paste's rows are `Duplicate` and add nothing. One group, origin is the post.
  - A post with tagged parts and untagged extras: one group.
  - Two posts of small untagged repacks: two groups.
  - An untagged page next to a tagged page: two groups.
  - Loose tagged links of release X plus a post of release X: one group, origin is the post.

`ParsedInput` carries `groups` next to `rows`, plus `suggested_name` and `suggested_folder` for the first group, so one-group batches work exactly as today.

### 5.6 Two or more games

- With one group, the dialog works as today: one name field, one folder field, **Add**.
- With two or more groups, the name and folder fields are replaced by one line: `These links are N games` and the group names. **Add** reads **Add N games**. Pressing it opens a confirmation (the existing `Modal`):
  - The title says `Add N games?`.
  - The body lists each game: release name (or the suggested name), file count, and folder (download root plus name).
  - The buttons are **Make N games** (primary) and **Cancel**.
- **Make N games** sends one `add_game` call per group, in order. Each uses its suggested name and folder and its own origin (§5.7).
  - If one call fails (a folder in use, for example), the games already added stay. The dialog stays open, shows the error and parses the text again. The groups are always worked out fresh from the text, never edited in place, so the links already added now show as `AlreadyInQueue` and only the remaining groups are offered. *(My call.)*
- **Cancel** closes only the confirmation. The text stays, so the user can edit it.
- Renaming each group before adding is not in B2. The user can split the paste by hand to name them. *(My call.)*

### 5.7 Origin `Page` (`queue/mod.rs`, `state_file.rs`, `commands.rs`, `api.ts`, `origin.ts`)

- `Origin::Page { url: Url }`, serialized as `{"kind":"page","url":"https://…"}`. `StoredOrigin` mirrors it. `SCHEMA_VERSION` stays `1`. An older build already loads an unknown `kind` as `None` (B1 §5.3).
- The stored URL is `Url::to_string()` of the parsed URL (host lowercased; `url` normalises, for example a trailing `/` on a bare host). It keeps a paste's `#key`, so the paste can be opened again. The state file is local, and the key is what the user pasted. It is never logged. *(My call.)*
- `clean_origin` (command boundary): for `Page`, parse again, `check_page_trusted`, and reject a URL over 2,048 characters. A failure is `AppError` `invalid_origin`.
- Loading `state.json`: a `page` origin whose URL fails `check_page_trusted` loads as `None` with a `warn!` (host only), the same lenient rule as an unknown kind.
- Per group, the dialog sends `{kind:"page", url: origin_url}` when it has one, else the dialog's current `source` (`pasted` or `text_file`), as in B1.
- `originLine`: `From fitgirl-repacks.site/the-last-of-us-part-1 · FitGirl release: …` for a post, and `From a FitGirl paste · FitGirl release: …` for a paste (the key is not shown). The full URL goes in the `title` tooltip **except the fragment**.

### 5.8 Release label after a file is removed (B1 open item)

- New `QueueEvent::GameChanged(GameView)`. `remove_idle` emits it after `FileRemoved` when the game still has files, so the release is worked out again.
- `bridge.rs` forwards it like the others (no notification).
- `api.ts` adds it to the union. `queue.svelte.ts` replaces the game by id (the same upsert `GameAdded` does).
- Test: a manager test that removes the only tagged file sees `GameChanged` with `release` updated.

### 5.9 Crates (each to be justified in the guide)

`aes-gcm` (AES-256-GCM), `pbkdf2` with `hmac` and `sha2` (key derivation), `bs58` (key text), `base64` (IV, salt, ciphertext), `miniz_oxide` (raw deflate, pure Rust). All are RustCrypto or widely used crates with no C code. Versions are the current stable ones at build time. No HTML parser crate: the existing `href` scanner and host check are enough (§3).

## 6. Tests (no network in any test)

- `trust.rs`: §5.1.
- Input sorting: post, paste, paste without key, look-alike, `www.fitgirl-repacks.site`, a post root `/`.
- `post_links`: a trimmed real post fixture (`tests/fixtures/post-tlou.html`, the FuckingFast `<li>` plus one DataNodes `<li>`, a few links each) gives only the `fuckingfast.co` links in order; `&#038;` is decoded; a post with no list gives the paste fallback link.
- `decrypt_paste`: a real paste fixture (the Last of Us paste JSON, 2.3 KB, and its key) decrypts to text whose links match the fixture post's set. A wrong key gives `DecryptFailed`. Each unsupported field gives `UnsupportedPaste` naming it. An iteration count of 10,000,000 is refused before any work.
- `paste_links`: two sections, bullets, a non-FuckingFast URL ignored.
- Wiremock `PageFetcher`: a post 200; a 404 gives `Http(404)`; a body over the cap gives `TooLarge`; a 302 to an untrusted host gives `Untrusted`, and that host gets zero requests; a paste JSON with `status: 1` gives `PasteGone`; the paste request carries the header and no fragment.
- `parse_input`: page rows in each state; links from a done page are checked for duplicates against loose links.
- `group_batch`: one release; two releases; untagged files from a page follow that page; loose untagged links; `origin_url` choice.
- `state_file.rs`: `Page` round-trips; an untrusted stored page URL loads as `None`.
- `commands.rs`: `clean_origin` refuses an untrusted, `http` or over-long page URL.
- Manager: `GameChanged` (§5.8).
- `src/lib`: `originLine` for both page kinds (no fragment in the tooltip); the fetch orchestration function; the group summary text.
- The impeccable critique runs before the UI commit (AGENTS.md).
- Live check (pages only, owner's test-data rule): import one post URL and one paste URL in `pnpm tauri dev` and confirm the row counts. Nothing is started.

## 7. Requirements updates

- §4 `Game.origin`: replace "Reserved for B2" with the `page` variant.
- §11.1 B2: state the chosen reading (post HTML, paste decrypted in Rust) and the grouping rule, and point to this spec.
- NFR-7: list the two page hosts, contacted only on import.

## 8. Left to the builder

- Exact type and field names (`ParsedInput`, `BatchGroup`, `FetchedPage`), module layout inside `import/`, and the TS orchestration function's name.
- The CSS of page rows and the group summary, within the existing tokens.
- The exact `Untrusted.host` text and log wording.
