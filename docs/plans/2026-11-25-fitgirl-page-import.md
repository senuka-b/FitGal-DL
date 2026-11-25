# FitGirl page import (B2) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The add box accepts FitGirl post URLs and paste URLs next to `fuckingfast.co` links. The app reads their links, groups them into one game per release (asking before making more than one), and stores the page as the game's origin.

**Architecture:**
- `trust.rs` gets a second, separate allowlist for page hosts.
- A new `import/` module in `fitgal-core` holds:
  - the pure readers: post HTML, PrivateBin decryption, paste markdown;
  - a `PageFetcher` network client.
- `links.rs` gains page rows, an origin page on each accepted row, and `group_batch`.
- Tauri gets a `fetch_page` command. `PasteDialog` fetches each page once and re-parses. `Origin::Page` is stored. `QueueEvent::GameChanged` keeps the release label current.

**Tech Stack:** Rust (`reqwest`, `url`, `serde_json`, `thiserror`, `tracing`, new: `aes-gcm`, `pbkdf2`, `hmac`, `sha2`, `bs58`, `base64`, `miniz_oxide`), `wiremock`, Tauri 2, Svelte 5 + TS, vitest.

**Spec:** `docs/specs/2026-11-25-fitgirl-page-import.md`. Executors read it first; section numbers below point into it.

## Global Constraints

- Branch `feature/fitgirl-page-import` only. Never merge into `develop`; ask the owner first.
- Page hosts are exactly `fitgirl-repacks.site` and `paste.fitgirl-repacks.site`, `https` only. `TRUSTED_HOSTS`/`check_trusted` (downloads) are **unchanged**.
- No path, paste id or paste key in any log line or error message. Logs carry the host and the error variant only.
- Fetch limits: 20 s per request, 4 MiB body, 4 MiB decompressed paste, 5 redirect hops (each checked), PBKDF2 iterations 1 to 1,000,000.
- Paste format accepted: `v == 2`, `aes`, `gcm`, key size 256, tag 128, compression `zlib` (raw deflate) or `none`.
- User-Agent for page fetches: `FitGal-DL/<CARGO_PKG_VERSION>`.
- Wire shape of the new origin: `{"kind":"page","url":"…"}`. `SCHEMA_VERSION` stays `1`.
- UI copy, exact: `no FuckingFast links on this page`, `These links are N games`, `Add N games`, `Add N games?`, `Make N games`, `Cancel`, `Retry`, `From <host><path>`, `From a FitGirl paste`, `FitGirl release: <release>`.
- No test touches the network. The live check in Task 10 fetches pages only and starts no download (AGENTS.md rule 7).
- Rust checks from the repo root: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace`. Frontend: `pnpm check && pnpm test`.
- AGENTS.md rules: `//!` module headers, `///` on public items, no `unwrap`/`expect` outside tests, behaviour-named tests. Never name the private reference. Commit by explicit path; never commit `.superpowers/`, `guide.html` or agent files.
- After every commit, append one line to `.superpowers/guide-backlog.md`: `date · commit · files/symbols · what to teach (§ section)`. New crates get a "justify in §4 Crates" note.

## Review Focus

1. **A hostile or changed paste.** An iteration count of 10,000,000 or a huge `ct` must be refused before the work, not hang the app. Test in Task 2 (`absurd_iteration_count_is_refused_before_deriving`, `oversized_plaintext_is_refused`).
2. **A redirect from a page host to anywhere else** (or to `fuckingfast.co`). It is stopped, and the target gets zero requests. Test in Task 4.
3. **The same link from a post and pasted by hand.** It shows once, then `Duplicate`, and the group's origin is still the post. Test in Task 5.
4. **A page URL typed while a fetch for an older edit is in flight.** The late answer must not overwrite newer rows, and Add stays disabled until every page row in the *current* text is done. Test in Task 9 (`pagesToFetch`/`isBusy`).
5. **A stored page origin edited by hand to `https://evil.example/`.** It loads as `None` with the game and all its files intact. Test in Task 6.

---

### Task 1: Page allowlist

**Review:** per-task — security

**Files:** Modify `crates/fitgal-core/src/trust.rs`.

**Interfaces:** Produces `pub const PAGE_HOSTS: [&str; 2]`, `pub fn check_page_trusted(url: &Url) -> Result<(), Untrusted>`.

- [ ] **Step 1: Write failing tests** in `trust.rs`:
  - `the_two_page_hosts_pass`
  - `www_fitgirl_is_not_a_page_host`
  - `fitgirl_look_alikes_are_rejected` (`fitgirlrepacks.co`, `fitgirl-repacks.cc`, `fitgirl-repacks.website`, `fitgirl-repacks.site.evil.com`)
  - `http_page_is_rejected`
  - `page_and_download_lists_do_not_overlap`: `check_trusted` fails for both page hosts, and `check_page_trusted` fails for all three download hosts.
- [ ] **Step 2:** `cargo test -p fitgal-core trust` fails (not defined).
- [ ] **Step 3:** Implement. Both checks share one private `check_against(url, hosts: &[&str])` so the rule has one body. Update the `//!` to say there are two lists.
- [ ] **Step 4:** Tests pass. Commit `feat(core): a separate allowlist for FitGirl page hosts`.

### Task 2: Paste decryption (pure)

**Review:** per-task — security

**Files:** Create `crates/fitgal-core/src/import/mod.rs`, `import/paste.rs`, `crates/fitgal-core/tests/fixtures/paste-tlou.json`, `tests/fixtures/paste-tlou.key`. Modify `crates/fitgal-core/Cargo.toml` and `src/lib.rs` (`pub mod import;`).

**Interfaces:** Produces:
- `pub enum ImportError` (in `import/mod.rs`, all variants and messages from spec §5.3, plus `Unsupported` mapping to `UnsupportedPaste(&'static str)`);
- `pub fn decrypt_paste(json: &serde_json::Value, key_b58: &str) -> Result<String, ImportError>`, which returns the paste markdown;
- `pub fn paste_links(markdown: &str) -> Vec<String>`.

- [ ] **Step 1: Capture the fixture** (pages only). Run `GET https://paste.fitgirl-repacks.site/?4e9d5110a8fd8f09` with header `X-Requested-With: JSONHttpRequest` and save the body as `paste-tlou.json`. Save `JA22yHwqLHQUPTN9HboM95Jet4jsqDM8DhZnNcW45o8h` as `paste-tlou.key`.
- [ ] **Step 2: Write failing tests** in `paste.rs`:
  - `decrypts_the_real_paste`: text starts with `##Download links`; `paste_links` gives 112 links; the first is `https://fuckingfast.co/rqcl3yvdcq3j#setup-FIXED.exe`.
  - `wrong_key_fails_to_decrypt` → `DecryptFailed`.
  - `unsupported_fields_are_named`: mutate each of `v`, the cipher, the mode, the key size, the tag size and the compression, and assert `UnsupportedPaste(field)` with distinct names.
  - `absurd_iteration_count_is_refused_before_deriving`: iterations `10_000_000` → `UnsupportedPaste("iterations")`, and the test runs in under 100 ms.
  - `oversized_plaintext_is_refused`: build a paste with the crates themselves, with the compressed text inflating to more than 4 MiB → `TooLarge`.
  - `paste_links_reads_bullets_and_sections`: two sections, `- ` bullets, and a `https://datanodes.to/…` line that is ignored.
- [ ] **Step 3:** `cargo test -p fitgal-core import::paste` fails.
- [ ] **Step 4: Implement.**
  - Add crates: `aes-gcm`, `pbkdf2` (feature `hmac`), `sha2`, `bs58`, `base64`, `miniz_oxide`.
  - The algorithm is spec §3 steps 1 to 5.
  - The AAD is `serde_json::to_string(&json["adata"])`.
  - Inflate with `miniz_oxide::inflate::decompress_to_vec_with_limit(…, 4 MiB)`.
  - Validate every field before PBKDF2 runs.
  - `paste_links` reuses the `LINK_HOSTS` host check. Make `strip_bullet` `pub(crate)` in `links.rs`.
- [ ] **Step 5:** Tests pass. Commit `feat(core): decrypt FitGirl pastes`. Add a backlog line naming the 7 crates for §4.

### Task 3: Post reading (pure)

**Files:** Create `crates/fitgal-core/src/import/post.rs`, `tests/fixtures/post-tlou.html`. Modify `links.rs` (`href_values` becomes `pub(crate)`).

**Interfaces:** Produces `pub fn post_links(html: &str) -> Vec<String>` and `pub fn post_paste_link(html: &str) -> Option<Url>`.

- [ ] **Step 1: Fixture.** Fetch `https://fitgirl-repacks.site/the-last-of-us-part-1/` and keep only the "Download Mirrors (Direct Links)" `<ul>`. Trim the DataNodes `<li>` to 2 links and the FuckingFast `<li>` to its first 4 links. Write a second, hand-made fixture string in the test with the FuckingFast `<li>` link but no inline list.
- [ ] **Step 2: Failing tests:**
  - `post_links_keeps_only_fuckingfast_in_order`: 4 links, starting with `setup-FIXED.exe`, no `datanodes.to`.
  - `html_entities_in_hrefs_are_decoded`: `&#038;` and `&amp;` become `&`.
  - `exact_duplicates_are_dropped`.
  - `paste_link_is_found_by_its_label`: from the hand fixture, `post_paste_link` returns the paste URL. With the label on a non-paste host it returns `None`.
- [ ] **Step 3:** Fails. **Step 4:** Implement over `href_values`. Do not add an HTML parser crate. **Step 5:** Passes. Commit `feat(core): read FuckingFast links from a FitGirl post`.

### Task 4: `PageFetcher`

**Review:** per-task — security

**Files:** Create `crates/fitgal-core/src/import/fetcher.rs`, `crates/fitgal-core/tests/import/main.rs` (wiremock).

**Interfaces:**
- Consumes Tasks 1–3.
- Produces `#[derive(Clone)] pub struct PageFetcher` with:
  - `pub fn new() -> Result<PageFetcher, ImportError>`;
  - `pub fn with_check(check: fn(&Url) -> Result<(), Untrusted>) -> Result<PageFetcher, ImportError>`;
  - `pub async fn fetch(&self, url: &Url) -> Result<Vec<String>, ImportError>`, which checks with `check`, then dispatches: host `paste.…` → paste, else → post (with the paste fallback);
  - `pub enum PageKind { Post, Paste }` and `pub fn page_kind(url: &Url) -> Option<PageKind>` (spec §5.2 rules: post path not `/`; paste query is 16 hex characters and the fragment is non-empty).

- [ ] **Step 1: Failing wiremock tests** (the test check allows `127.0.0.1` over `http`, as `ReqwestFetcher::with_redirect_check` does):
  - `post_200_gives_its_links`;
  - `http_404_is_reported` → `Http(404)`;
  - `body_over_4_mib_is_too_large`;
  - `redirect_to_untrusted_host_is_never_requested`, using the production `check_page_trusted` hop check and a second `MockServer` with `.expect(0)`;
  - `paste_request_sends_the_header_and_no_fragment`;
  - `paste_status_1_is_gone`;
  - `post_without_links_follows_its_paste_link`;
  - `page_with_nothing_is_no_links`.
- [ ] **Step 2: Unit tests** for `page_kind`: post; root `/` → `None`; paste without fragment → `None`; paste with a non-hex id → `None`.
- [ ] **Step 3:** Fails. **Step 4:** Implement with the Global Constraints limits. Read the body with a size check while streaming. Use a redirect `Policy::custom` that checks every hop and errors past 5. Log one `warn!(host, error = variant)` per failure. **Step 5:** Passes. Commit `feat(core): fetch FitGirl posts and pastes over the page allowlist`.

### Task 5: Page rows and grouping (`links.rs`)

**Files:** Modify `crates/fitgal-core/src/links.rs`.

**Interfaces:**
- Consumes `page_kind`, `PageKind` and `check_page_trusted`.
- Produces:
  - `BatchRow::Accepted { raw, file_id, filename, from_page: Option<String> }`;
  - `BatchRow::Page { raw: String, kind: PageKind, state: PageState }`, with `PageState` = `Fetching | Failed { message: String } | Done { count: usize }`, serialized snake_case with `tag = "kind"` for `BatchRow` and `tag = "state"` for `PageState`;
  - `pub struct FetchedPage { pub url: String, pub result: Result<Vec<String>, String> }` (Deserialize; JSON `{"url", "links"?: [], "error"?: ""}`; the builder picks the serde mapping and documents it);
  - `pub struct BatchGroup { pub release: Option<String>, pub origin_url: Option<String>, pub links: Vec<String>, pub suggested_name: Option<String> }`;
  - `ParsedBatch` gains `pub groups: Vec<BatchGroup>`;
  - `pub fn parse_input(text: &str, pages: &[FetchedPage], known_ids: &HashSet<String>) -> ParsedBatch`. `parse_batch(text, ids)` stays as `parse_input(text, &[], ids)`.

- [ ] **Step 1: Failing tests:**
  - `page_url_without_fetch_is_a_fetching_row`;
  - `failed_page_shows_its_message`;
  - `done_page_rows_follow_the_page_row_tagged_with_it`;
  - `fitgirl_look_alike_is_wrong_host_naming_both_sites`;
  - `paste_without_key_is_rejected_with_paste_link_has_no_key`;
  - `link_from_post_and_pasted_again_is_duplicate` (Review Focus 3).
  - The five worked cases of spec §5.5 as `group_*` tests, plus `suggested_name_is_first_groups_release`.
- [ ] **Step 2:** Fails. **Step 3: Implement.**
  - Grouping uses an ordered key: `release` if any, else `page url`, else `loose`.
  - Untagged rows from a page take the release of that page's first tagged row, if any.
  - **Algorithm** (two passes, so a page's tagged file that comes after its untagged files still claims them):
    1. Map each page to its first release.
    2. Walk the rows in order and push each into `groups[key]`, creating the group in first-seen order.
  - **Loose untagged rows** go to the first group. If there is none, they go to a `loose` group.
- [ ] **Step 4:** Passes, along with every existing `links.rs` test. Commit `feat(core): page rows and one group per release`.

### Task 6: `Origin::Page`

**Review:** per-task — persisted format

**Files:** Modify `crates/fitgal-core/src/queue/mod.rs`, `store/state_file.rs`, `src-tauri/src/commands.rs` (`clean_origin` only).

**Interfaces:** Produces `Origin::Page { url: Url }`, wire `{"kind":"page","url":"…"}`.

- [ ] **Step 1: Failing tests:**
  - `page_origin_wire_shape_is_pinned`;
  - `page_origin_round_trips_through_state_file`;
  - `untrusted_stored_page_url_loads_as_none_and_keeps_files` (Review Focus 5);
  - in `commands.rs`: `clean_origin_refuses_untrusted_http_and_long_page_urls` (2,049 characters).
- [ ] **Step 2:** Fails. **Step 3:** Implement. Replace the B2 note on `Origin` with the variant's doc. The lenient loader re-checks `check_page_trusted` and `warn!`s the host only. **Step 4:** Passes. Commit `feat(core): games can come from a FitGirl page`.

### Task 7: `GameChanged` after a file is removed

**Files:** Modify `crates/fitgal-core/src/queue/api.rs`, `queue/manager.rs`, `crates/fitgal-core/tests/queue/manager.rs`, `src-tauri/src/bridge.rs`, `src/lib/api.ts`, `src/lib/queue.svelte.ts`, `src/lib/queue.test.ts`.

**Interfaces:** Produces `QueueEvent::GameChanged(GameView)`, TS `{ GameChanged: GameView }`.

- [ ] **Step 1: Failing tests:**
  - manager `removing_the_only_tagged_file_updates_the_release`: the event is `GameChanged`, with `release` now `None` or the next tagged name;
  - `removing_the_last_file_of_a_removed_game_sends_no_game_changed`;
  - `queue.test.ts` `game_changed_replaces_the_game`.
- [ ] **Step 2:** Fails. **Step 3:** Emit it in `remove_idle` after `FileRemoved`, only when the game still exists and is not pending removal. The bridge forwards it with no notification. The store upserts it. **Step 4:** Passes. Commit `fix(core): the release label follows file removals`.

### Task 8: Commands

**Files:** Modify `src-tauri/src/commands.rs`, `src-tauri/src/state.rs`, `src-tauri/src/setup.rs`, `src-tauri/src/main.rs`, `src-tauri/build.rs`, `src-tauri/capabilities/default.json`, `src/lib/api.ts`.

**Interfaces:**
- Consumes `PageFetcher`, `parse_input`, `FetchedPage`.
- Produces:
  - `AppState.pages: PageFetcher`;
  - command `parse_links(text: String, pages: Vec<FetchedPage>) -> ParseResult` (`suggested_folder` from the first group);
  - command `fetch_page(url: String) -> FetchedPage`. An import error goes into the result, never `Err`. A URL that fails `Url::parse`, `check_page_trusted` or `page_kind` gives `FetchedPage` with that error message;
  - TS: `parseLinks(text, pages)`, `fetchPage(url)`, and the types `PageRow`, `PageState`, `FetchedPage`, `BatchGroup`, `Accepted.from_page`, `Origin` `page`.

- [ ] **Step 1: Failing tests** in `commands.rs`:
  - `fetch_page_refuses_an_untrusted_url_without_a_request`, via a pure helper `checked_page_url(&str) -> Result<Url, String>`;
  - `parse_result_suggests_the_first_groups_folder`.
- [ ] **Step 2:** Fails. **Step 3:** Implement and register the command in all four places (`build.rs`, capabilities, `generate_handler!`, `api.ts`). `PageFetcher::new()` failure at startup is a startup error, like the queue. **Step 4:** `cargo test --workspace` and `pnpm check` pass. Commit `feat(app): fetch_page and page-aware parse_links`.

### Task 9: Add dialog and origin line

**Files:** Create `src/lib/pages.ts`, `src/lib/pages.test.ts`. Modify `src/lib/components/PasteDialog.svelte`, `src/lib/origin.ts`, `src/lib/origin.test.ts`, and the row markup component the dialog uses for rows.

**Interfaces:** Produces:
- `pagesToFetch(rows: BatchRow[], known: Map<string, FetchedPage>, asked: Set<string>): string[]`;
- `isBusy(rows: BatchRow[]): boolean`;
- `forget(known, asked, url)` for Retry;
- `groupsSummary(groups: BatchGroup[]): string` (`These links are N games: A, B`);
- `originForGroup(group: BatchGroup, source: Origin): Origin`.

- [ ] **Step 1: Failing vitest tests:**
  - `pages.test.ts`: `fetches_each_page_once`; `retry_forgets_one_url`; `busy_while_any_current_page_row_is_fetching`; `a_stale_answer_for_a_removed_url_does_not_make_it_busy`; `summary_lists_the_group_names`; `group_with_page_gets_page_origin_else_source`.
  - `origin.test.ts`: the post line `From fitgirl-repacks.site/the-last-of-us-part-1 · FitGirl release: …`; the paste line `From a FitGirl paste`; the tooltip has no `#`.
- [ ] **Step 2:** `pnpm test` fails. **Step 3: Implement the dialog** per spec §5.4 and §5.6:
  - page rows show `fetching…`, the error with **Retry**, or `N links`;
  - **Add** is disabled while `isBusy`;
  - with more than one group: the summary line, **Add N games**, then a `Modal` with **Make N games** / **Cancel**;
  - `add_game` is sent per group in order; on an error, keep the text and re-parse;
  - `reset()` clears the map.
- [ ] **Step 4:** `pnpm check && pnpm test` pass. Run the **impeccable** critique on the dialog and fix its findings. Commit `feat(ui): import FitGirl posts and pastes in the add dialog`.

### Task 10: Requirements and live page check

**Files:** Modify `docs/requirements/2026-11-21-fitgal-dl-requirements.md` (§4 `Game.origin`, §11.1 B2, NFR-7, per spec §7).

- [ ] **Step 1:** Edit the requirements. Commit `docs(requirements): B2 import as built`.
- [ ] **Step 2: Live check, pages only.** In `pnpm tauri dev`, paste `https://fitgirl-repacks.site/the-last-of-us-part-1/` and confirm 112 accepted rows and the suggested name `The Last of Us - Part I`. Then add the paste URL from spec §3 and confirm 112 `Duplicate` rows and one group. **Do not press Add.** Record what was observed in the final report.
- [ ] **Step 3:** Run the full Rust and frontend checks once.
