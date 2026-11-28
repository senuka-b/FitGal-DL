# E1 Resolver Spike Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build `fitgal-core` (link parsing, the `LinkResolver` trait and a `ChromeResolver` spike) plus a probe CLI, run it against live links, and record the answers to Q1–Q8.

**Architecture:** The repo becomes a Cargo workspace with one Tauri-free library crate, `crates/fitgal-core`. `links.rs` is pure, unit-tested logic. `resolve/chrome.rs` drives a system Chromium over CDP with `chromiumoxide`. `examples/resolve_probe.rs` resolves links and measures the direct URL with `reqwest`. Results are copied by hand into `guide.html`.

**Tech Stack:** Rust 1.96 (edition 2024), tokio 1, chromiumoxide 0.9, url 2, percent-encoding 2, thiserror 2, serde/serde_json 1, futures 0.3, directories 6, tracing 0.1. Dev only: reqwest 0.13 (`cookies`; rustls is its default TLS in 0.13) and tracing-subscriber 0.3.

**Spec:** `docs/specs/2026-11-21-e1-resolver-spike.md` (requirements §3, §5.2, §10 E1, §15 C3/C4/C7)

## Global Constraints

- Only `https://fuckingfast.co/…` and `https://www.fuckingfast.co/…` are valid links; `.com`, other hosts and `http://` are rejected.
- No `unwrap`/`expect` outside tests and the probe's startup code. Errors use `thiserror`; logs use `tracing`.
- Every module starts with a `//!` doc comment; every public item has `///` docs. Readability over cleverness: explicit types where they help, small functions, no macros of our own.
- JavaScript values (`file_id`, `link`, `token`) reach the page only as `Runtime.callFunctionOn` arguments, never inside a script string.
- Never name the private reference in code, comments, docs or commit messages. The live test links are typed on the command line only; they never appear in a tracked file.
- After every task: update `guide.html` (code reference, glossary, crates, diagrams, changelog), then commit with a conventional message. `guide.html` itself is never committed.
- Checks: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test -p fitgal-core`, run from the repo root.

## Decisions this plan makes (not spelled out in the spec)

1. **Browser flags.** chromiumoxide's default flags include `--enable-automation`, which sets `navigator.webdriver = true`, a well-known bot signal. The resolver calls `disable_default_args()` and passes its own short, documented list.
2. **Cookies** are read with `Browser::get_cookies()`, which sends CDP `Storage.getCookies`. It returns every cookie in the browser, the same as `Network.getAllCookies`, which CDP marks deprecated.
3. **TLS errors are respected** (`respect_https_errors()`). chromiumoxide ignores certificate errors by default.
4. **Stricter link parsing.** The file id must be the only path segment and ASCII alphanumeric. Filenames lose trailing dots and spaces (Windows strips them anyway), and an empty result is rejected. This also blocks `#..`, which would otherwise escape the game folder.
5. **No Turnstile widget on the page.** After the 15 s wait, if the page has no widget at all, the resolver posts `/go` with an empty token instead of asking for a click. This is how Q7 gets a `/go` status for a dead id.
6. **`LinkResolver::resolve` returns `impl Future<…> + Send`.** A plain `async fn` in a public trait triggers rustc's `async_fn_in_trait` warning, which `-D warnings` turns into an error. The `Send` bound is what a later `tokio::spawn` needs.
7. **reqwest and tracing-subscriber are dev-dependencies** while only the probe uses them. reqwest moves to `[dependencies]` with the downloader.
8. **App-data folder** is `directories::BaseDirs::data_local_dir()/FitGal-DL`: `~/.local/share/FitGal-DL` on Linux and `%LOCALAPPDATA%\FitGal-DL` on Windows. Local, not roaming, because a browser profile is large.
9. **Probe `--x11` flag** adds `--ozone-platform=x11` so Q8 can compare native Wayland with XWayland in the same session.
10. **Q2 method.** The probe accepts several links and resolves them in one browser session. Run 1 on a fresh profile resolves both live links (two resolutions); run 2, after a restart, resolves them again on the reused profile.

## Review Focus

1. **A dotted or empty filename (`#..`, `#.`, `#%20`).** It must be rejected rather than produce a path that leaves the game folder. Test: `rejects_filename_that_is_only_dots_or_spaces` (Task 1).
2. **A pasted link with surrounding whitespace, a `- ` bullet, or a CRLF line end.** It parses the same as the bare link. Test: `strips_bullet_prefix_and_whitespace` (Task 1).
3. **A link with extra path segments** (`/f/<id>/go`, `/<id>/extra`). It is rejected instead of yielding a wrong id. Test: `rejects_extra_path_segments` (Task 1).
4. **An uppercase host or a filename with `%2F`.** The url crate lowercases the host, and the decoded `/` becomes `_`. Tests: `accepts_uppercase_host`, `replaces_windows_illegal_characters` (Task 1).
5. **A dead or invalid id.** The resolver must stop with a `GoRejected` error that carries the status and body, not wait forever for a click. This is checked by the probe run in Task 4 (Q7), since the resolver has no unit tests in this spike.

---

### Task 1: Workspace, `fitgal-core` crate and link parsing

**Files:**
- Create: `Cargo.toml` (workspace root), `crates/fitgal-core/Cargo.toml`, `crates/fitgal-core/src/lib.rs`, `crates/fitgal-core/src/error.rs`, `crates/fitgal-core/src/links.rs` (tests in its `#[cfg(test)] mod tests`)
- Commit: `Cargo.lock`

**Interfaces:**
- Produces:
  - `pub struct ParsedLink` with private fields `url: Url`, `file_id: String`, `filename: String`, and getters `url(&self) -> &Url`, `file_id(&self) -> &str`, `filename(&self) -> &str`. Derives `Debug, Clone, PartialEq, Eq`.
  - `pub fn parse_link(raw: &str) -> Result<ParsedLink, LinkError>`
  - `pub enum LinkError` (in `error.rs`, re-exported from `lib.rs`): `Empty`, `InvalidUrl(#[from] url::ParseError)`, `NotHttps(String)`, `WrongHost(String)`, `BadFileId(String)`, `MissingFilename`.

- [ ] **Step 1: Create the workspace skeleton**

Root `Cargo.toml`: `[workspace] resolver = "3"`, `members = ["crates/fitgal-core"]`. Crate `Cargo.toml`: `edition = "2024"`, dependencies `url = "2"`, `percent-encoding = "2"`, `thiserror = "2"`. `lib.rs` has a `//!` crate doc, `pub mod error; pub mod links;` and `pub use error::LinkError;`.

- [ ] **Step 2: Write the failing tests in `links.rs`**

Each test calls `parse_link` and asserts the exact values below. The ids are made up (`abc123def456`); the live links never go into tests.

| Test | Input | Expect |
|---|---|---|
| `accepts_plain_co_link` | `https://fuckingfast.co/abc123def456#Game.part01.rar` | id `abc123def456`, filename `Game.part01.rar` |
| `accepts_www_link` | `https://www.fuckingfast.co/abc123def456#a.rar` | Ok, id `abc123def456` |
| `accepts_uppercase_host` | `https://FuckingFast.CO/abc123def456#a.rar` | Ok |
| `rejects_dot_com_host` | `https://fuckingfast.com/abc123def456#a.rar` | `Err(WrongHost("fuckingfast.com"))` |
| `rejects_other_host` | `https://example.org/abc123def456#a.rar` | `Err(WrongHost(_))` |
| `rejects_lookalike_subdomain` | `https://fuckingfast.co.evil.net/abc123def456#a.rar` | `Err(WrongHost(_))` |
| `rejects_http_scheme` | `http://fuckingfast.co/abc123def456#a.rar` | `Err(NotHttps("http"))` |
| `ignores_trailing_slash` | `https://fuckingfast.co/abc123def456/#a.rar` | id `abc123def456` |
| `ignores_query_string` | `https://fuckingfast.co/abc123def456?ref=x#a.rar` | id `abc123def456` |
| `rejects_extra_path_segments` | `https://fuckingfast.co/f/abc123def456/go#a.rar` | `Err(BadFileId(_))` |
| `rejects_missing_path` | `https://fuckingfast.co/#a.rar` | `Err(BadFileId(_))` |
| `rejects_missing_fragment` | `https://fuckingfast.co/abc123def456` | `Err(MissingFilename)` |
| `rejects_empty_fragment` | `https://fuckingfast.co/abc123def456#` | `Err(MissingFilename)` |
| `percent_decodes_filename` | `…#My%20Game%20%5BFitGirl%5D.part01.rar` | filename `My Game [FitGirl].part01.rar` |
| `replaces_windows_illegal_characters` | `…#a%3Cb%3Ec%3Ad%22e%2Ff%5Cg%7Ch%3Fi%2Aj%01k.rar` | filename `a_b_c_d_e_f_g_h_i_j_k.rar` |
| `rejects_filename_that_is_only_dots_or_spaces` | fragments `..`, `.`, `%20%20` | each `Err(MissingFilename)` |
| `trims_trailing_dots_and_spaces_from_filename` | `…#name.rar.%20` | filename `name.rar` |
| `strips_bullet_prefix_and_whitespace` | `"  - https://fuckingfast.co/abc123def456#a.rar\r\n"` | Ok, id `abc123def456` |
| `rejects_empty_input` | `"   "` | `Err(Empty)` |
| `rejects_text_that_is_not_a_url` | `"hello"` | `Err(InvalidUrl(_))` |

- [ ] **Step 3: Run the tests and watch them fail**

Run: `cargo test -p fitgal-core`
Expected: compile error or FAIL, because `parse_link` is still `todo!()`. A `todo!()` body is allowed only for this red step.

- [ ] **Step 4: Implement `parse_link` in `links.rs`**

Order of checks: trim the input and strip one leading `"- "`, then `Empty`, `Url::parse`, scheme `https`, host (`url.host_str()` is `fuckingfast.co` or `www.fuckingfast.co`), file id (`url.path_segments()`, drop empty segments, exactly one segment left, all `is_ascii_alphanumeric`), then filename. The filename steps: take `url.fragment()`, decode it with `percent_decode_str(..).decode_utf8_lossy()`, map `<>:"/\|?*` and `char::is_control` to `_`, trim trailing `.` and ` `, and return `MissingFilename` if it is empty. Split this into small private helpers: `strip_bullet`, `check_host`, `file_id_from`, `filename_from`, `sanitize_filename`. `LinkError` messages are short user-facing sentences such as `"only fuckingfast.co links are supported (got {0})"`.

- [ ] **Step 5: Run the tests and the lints**

Run: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test -p fitgal-core`
Expected: all 20 tests pass; fmt and clippy print nothing.

- [ ] **Step 6: Update `guide.html`**

- §0 note: the stage becomes "E1 in progress".
- §2 Project map: rows for `Cargo.toml`, `Cargo.lock`, `crates/fitgal-core/` and each of its files. Mark `src-tauri/` as still planned.
- §3 Code reference: replace the example entry with the real `links.rs` and `error.rs` entries. Cover `ParsedLink` and each getter, `parse_link`, each private helper, every `LinkError` variant, and the test module. Add a Mermaid `classDiagram` of the fitgal-core types (`ParsedLink`, `LinkError`, `Url`), which Task 2 extends.
- §4 Glossary: workspace/crate/module (`mod`, `pub`, `use`), `struct` with private fields and getters, `enum` with data, `derive`, `Option`, `&str` vs `String`, `Cow` (from `decode_utf8_lossy`), iterators and closures, `#[cfg(test)]` and `#[test]`, the `thiserror` derive with `#[from]`. Link each from the code entries.
- §5 Crates: mark `url`, `percent-encoding` and `thiserror` as in use, with their exact versions from `Cargo.lock`.
- §6 Prior art: update the "Link shape" row with the stricter rules (decision 4).
- §7 Decision log: workspace + core crate (spec), plus decision 4.
- §8 Changelog line, linking the touched sections.

- [ ] **Step 7: Commit**

```bash
git add Cargo.toml Cargo.lock crates/ docs/plans/2026-11-21-e1-resolver-spike.md
git commit -m "feat(core): add fitgal-core workspace crate with link parsing"
```

---

### Task 2: `LinkResolver` trait and `ChromeResolver`

**Files:**
- Create: `crates/fitgal-core/src/resolve/mod.rs`, `crates/fitgal-core/src/resolve/chrome.rs`
- Modify: `crates/fitgal-core/src/error.rs` (add `ResolveError`), `crates/fitgal-core/src/lib.rs` (`pub mod resolve;`, re-export `ResolveError`), `crates/fitgal-core/Cargo.toml`

**Interfaces:**
- Consumes: `ParsedLink::{url, file_id}` (Task 1).
- Produces (all in `fitgal_core::resolve`):
  - `pub trait LinkResolver { fn resolve(&mut self, link: &ParsedLink) -> impl Future<Output = Result<Resolved, ResolveError>> + Send; }`
  - `pub struct Resolved { pub direct_url: Url, pub cookies: Vec<BrowserCookie>, pub user_agent: String, pub click_needed: bool }`
  - `pub struct BrowserCookie { pub name: String, pub value: String, pub domain: String, pub path: String }`
  - `pub struct ChromeOptions { pub browser_path: Option<PathBuf>, pub app_data_dir: PathBuf, pub show_window: bool, pub token_wait: Duration, pub extra_args: Vec<String> }` with `ChromeOptions::new() -> Result<ChromeOptions, ResolveError>` (app-data from decision 8, `token_wait` = 15 s, `show_window` = false).
  - `pub struct ChromeResolver` with `pub async fn launch(options: ChromeOptions) -> Result<ChromeResolver, ResolveError>`, `pub fn browser_path(&self) -> &Path`, `pub fn pid(&self) -> Option<u32>`, `pub async fn close(self) -> Result<(), ResolveError>`, and `impl LinkResolver for ChromeResolver`.
  - `pub fn find_browser() -> Option<PathBuf>`
  - `pub enum ResolveError`: `BrowserNotFound`, `NoAppDataDir`, `Io(#[from] std::io::Error)`, `Cdp(#[from] chromiumoxide::error::CdpError)`, `GoRejected { status: u16, body: String }`, `BadRedirect(String)`.

- [ ] **Step 1: Add the dependencies**

`chromiumoxide = { version = "0.9", default-features = false }`, `tokio = { version = "1", features = ["time", "rt", "macros"] }`, `futures = "0.3"`, `serde = { version = "1", features = ["derive"] }`, `serde_json = "1"`, `directories = "6"`, `tracing = "0.1"`.

- [ ] **Step 2: Write `resolve/mod.rs` and `ResolveError`**

Add the trait, `Resolved` and `BrowserCookie` exactly as in Interfaces, with `///` docs that explain why each field exists (C3). `pub mod chrome;` and `pub use chrome::{ChromeOptions, ChromeResolver, find_browser};`. The `BrowserNotFound` message names what to install and mentions `FITGAL_BROWSER`.

- [ ] **Step 3: Implement discovery and launch in `chrome.rs`**

- `find_browser()`: if `FITGAL_BROWSER` is set and points to a file, use it. Otherwise search `std::env::split_paths(PATH)` for `chromium`, `google-chrome`, `google-chrome-stable`, `brave`, `microsoft-edge`, in that order, using plain std and no `which` crate. On Windows (`#[cfg(windows)]`), also try `%ProgramFiles%`, `%ProgramFiles(x86)%` and `%LOCALAPPDATA%` + `Google\Chrome\Application\chrome.exe`, then `Microsoft\Edge\Application\msedge.exe`, then `BraveSoftware\Brave-Browser\Application\brave.exe`.
- `launch`: create `<app_data>/browser-profile`. Build the `BrowserConfig` with `chrome_executable`, `with_head()`, `disable_default_args()`, `respect_https_errors()`, `viewport(None)`, `user_data_dir(profile)`, `window_size(520, 640)` and these args: `no-first-run`, `no-default-browser-check`, `disable-background-timer-throttling`, `disable-backgrounding-occluded-windows`, `disable-renderer-backgrounding`, `window-position=-2400,-2400` (left out when `show_window`), plus `extra_args`. `BrowserConfig::build()` returns `Err(String)`; map it to `ResolveError::Io(io::Error::other(..))`. Spawn the `Handler` stream with `tokio::spawn` (a loop over `handler.next().await`), open one page with `browser.new_page("about:blank")`, and write the PID (`browser.get_mut_child()` → `as_mut_inner().id()`) to `<app_data>/browser.pid`, logging it with `tracing::info!` (C7).
- `close`: `browser.close().await`, then `browser.wait().await`, then abort the handler task.

- [ ] **Step 4: Implement `resolve` (FR-10) as small private async fns**

1. `page.goto(link.url().as_str())`, then log the page status (the constant JS `performance.getEntriesByType('navigation')[0]?.responseStatus`) and `document.title` at `info`. Q7 reads this.
2. `wait_for_token(&page, token_wait) -> Result<TokenProbe, _>`: every 500 ms, evaluate one constant expression that returns `{ token, hasWidget }`. The token comes from `window.turnstileToken` or `[name="cf-turnstile-response"]`. `hasWidget` checks `.cf-turnstile`, `[name="cf-turnstile-response"]` and `iframe[src*="turnstile"]`. Deserialize it into `#[derive(Deserialize)] struct TokenProbe { token: String, has_widget: bool }` (`#[serde(rename_all = "camelCase")]`). Return as soon as the token is non-empty, or the last probe once the wait is over.
3. If the token is empty and the page has a widget: `tracing::warn!("click needed …")`, call `raise_window`, poll every 500 ms with no time limit until a token appears, set `click_needed = true`, then call `send_window_offscreen` (skipped when `show_window` is set). If the token is empty and there is no widget, carry on with the empty token (decision 5).
4. `post_go(&page, link, &token) -> Result<Url, ResolveError>`: `page.evaluate_function(CallFunctionOnParams)` with the constant function below and three `CallArgument`s whose values are `serde_json::json!(file_id)`, `json!(link.url().as_str())` and `json!(token)`. Deserialize the result into `GoResponse { status: u16, redirect: Option<String>, body: String }`. Anything other than status 200 with a non-empty redirect is `GoRejected { status, body }`, and a redirect that doesn't parse as a URL is `BadRedirect`.
   ```js
   async function (fileId, link, token) {
     const response = await fetch('/f/' + encodeURIComponent(fileId) + '/go', {
       method: 'POST',
       headers: { 'HX-Request': 'true', 'HX-Current-URL': link },
       body: new URLSearchParams({ 'cf-turnstile-response': token }),
     });
     const text = await response.text();
     return { status: response.status, redirect: response.headers.get('Hx-Redirect'), body: text.slice(0, 300) };
   }
   ```
5. Read cookies with `browser.get_cookies()` (decision 2) and map them to `BrowserCookie`. Read the User-Agent by evaluating `navigator.userAgent`.
6. Navigate back to `about:blank`.
- `raise_window` / `send_window_offscreen`: send `browser::GetWindowForTargetParams` and then `SetWindowBoundsParams`, with `Bounds { left: 80, top: 80, window_state: Normal }` to raise and `left/top: -2400` to hide. `raise_window` also calls `page.bring_to_front()`. A failure here is logged at `warn` and not returned: on Wayland it may be ignored, which is what Q8 measures.

- [ ] **Step 5: Build and lint**

Run: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test -p fitgal-core`
Expected: clean, and the 20 link tests still pass. The resolver has no unit tests; its evidence is the probe report in Task 4.

- [ ] **Step 6: Update `guide.html`**

- §1: replace the planned resolver half of the "Link → file" sequence with a dedicated `sequenceDiagram` for `ChromeResolver::resolve` (probe → resolver → Chromium → fuckingfast: goto, token poll, optional click, `/go` via `callFunctionOn`, cookies, UA).
- §2: rows for the `resolve/` files.
- §3: entries for the trait, `Resolved`, `BrowserCookie`, `ChromeOptions`, `ChromeResolver` and every method, `find_browser`, each private helper and constant (the JS strings, `TokenProbe`, `GoResponse`), and every `ResolveError` variant. Extend the `classDiagram` with these types and the `LinkResolver` ↔ `ChromeResolver` relationship.
- §4 glossary: traits, `impl Trait` in return position, `async`/`await` and futures, `Send`, `tokio::spawn` and `JoinHandle`, `#[cfg(windows)]`, serde derive, `Path` vs `PathBuf`, `Duration`, the builder pattern.
- §5: chromiumoxide, tokio, futures, serde/serde_json, directories and tracing marked in use, with versions and reasons.
- §6 Cloudflare table: browser flags (decision 1), cookies (decision 2), the no-widget rule (decision 5).
- §7: decisions 1, 2, 3, 5, 6 and 8. §8 changelog line.

- [ ] **Step 7: Commit**

```bash
git add crates/fitgal-core Cargo.lock
git commit -m "feat(core): add LinkResolver trait and ChromeResolver spike"
```

---

### Task 3: `resolve_probe` example

**Files:**
- Create: `crates/fitgal-core/examples/resolve_probe.rs`
- Modify: `crates/fitgal-core/Cargo.toml` (dev-dependencies: `reqwest = { version = "0.13", features = ["cookies"] }`, `tokio = { version = "1", features = ["rt-multi-thread", "macros", "time"] }`, `tracing-subscriber = { version = "0.3", features = ["env-filter"] }`)

**Interfaces:**
- Consumes: `parse_link`, `ChromeOptions::new`, `ChromeResolver::{launch, resolve, browser_path, pid, close}`, `Resolved`, `BrowserCookie` (Tasks 1–2).
- Produces: the CLI `cargo run -p fitgal-core --example resolve_probe -- <link>... [--show] [--expiry] [--x11]`.

- [ ] **Step 1: Write the probe**

Arguments are parsed by hand from `std::env::args` (no clap): links are the non-flag arguments, and at least one is required. `main` is `#[tokio::main]`, initializes `tracing_subscriber` at `info`, and launches one resolver. For each link it:
- resolves the link, timing it, and prints: browser path, PID, `click_needed`, `/go` = 200 (or the `GoRejected` status and body on error, after which it moves on to the next link), the direct URL as `scheme://host/path?<redacted>` (query and fragment hidden), cookie names grouped by domain (never values), and the User-Agent.
- runs **Q3**: three `GET`s with `Range: bytes=0-0`, one per client: *bare* (no cookies, reqwest's default headers), *cookies* (a `reqwest::cookie::Jar` filled from `Resolved.cookies`) and *cookies + UA*. Fill the jar with one `add_cookie_str` per cookie, against the origin `https://<domain without leading dot>/`; include a `Domain=` attribute only when the CDP domain starts with `.`. For each variant it prints the status, `Content-Range` and `Content-Type`.
- prints **Q4**: whether *bare* got a different status class than *cookies + UA*, and whether any response was 403/503 or `text/html` (a challenge page).
- downloads the first MiB with the best working variant (`Range: bytes=0-1048575`) and prints bytes received, elapsed ms, MiB/s and the first 4 bytes in hex.
- runs **Q6**: a second ranged GET on the same URL at `n = min(1 MiB, total / 2)` for 1 KiB, printing the status and whether the `Content-Range` start equals `n`; then repeats `bytes=0-0` to show whether the URL still works.

After every link is done it closes the resolver. With `--expiry`, it then sleeps until +1, +5, +15 and +60 min after the first link's resolution, re-requests `bytes=0-0` with *cookies + UA* each time, and prints the elapsed minutes and the status (**Q5**). `--show` sets `show_window`, and `--x11` pushes `--ozone-platform=x11` into `extra_args`. Keep each measurement in its own small `async fn` (`range_get`, `first_mib`, `range_resume_check`, `expiry_checks`) and the printing in `print_report_*` fns.

- [ ] **Step 2: Build and lint**

Run: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test -p fitgal-core`
Expected: clean, with the 20 tests passing. `--all-targets` compiles the example.

- [ ] **Step 3: Update `guide.html`**

§2 row for the example. §3 entry for each probe fn. §4: `#[tokio::main]`, `Arc` (the cookie jar), `std::env::args`. §5: reqwest and tracing-subscriber (dev-only), with reasons. §8 changelog line.

- [ ] **Step 4: Commit**

```bash
git add crates/fitgal-core Cargo.lock
git commit -m "feat(core): add resolve_probe example for the E1 measurements"
```

---

### Task 4: Run the experiments and record Q1–Q8

**Files:**
- Modify: `guide.html` only (§6 Experiments, §6 tables, §7 decision log, §8 changelog). Also `docs/specs/…` or `docs/requirements/…` if a result changes them (step 6).

The live links are typed on the command line only. They stay out of every tracked file; the guide records the results without them.

- [ ] **Step 1: Run 1, fresh profile (Q1–Q4, Q6, Q8)**

Confirm `~/.local/share/FitGal-DL/browser-profile` doesn't exist yet, so this run starts from a fresh profile. Run the probe with both live links and `--expiry`, as a background job with no timeout. If the report says "click needed", stop and ask the owner to click, then wait. While it runs, ask the owner whether the window appeared on screen (Q8: off-screen placement on Wayland) and whether it was raised when a click was needed.

- [ ] **Step 2: Q8 comparison under XWayland**

Once the `--expiry` job is past its +15 min point, or in a separate short run, resolve one link with `--x11` and ask the owner whether the window stayed off-screen.

- [ ] **Step 3: Run 2, after a restart (Q2)**

After run 1's browser has closed, run the probe again with both live links and no `--expiry`. Record whether a click was needed for each resolution.

- [ ] **Step 4: Q7, synthetic id**

Run the probe on `https://fuckingfast.co/zzzzzzzzzzzz#x.bin`. Record the page status and title from the log, and the `/go` status and body. Mark Q7 "not tested on a real dead link; synthetic id only".

- [ ] **Step 5: Wait for Q5**

Collect the +1, +5, +15 and +60 min lines from the `--expiry` job.

- [ ] **Step 6: Record and reconcile**

- §6 Experiments: an E1 results table with one row per Q1–Q8, giving the measured value and the method. Mark E1 done, and mark E2 triggered or not (Q4).
- §6 Cloudflare and Downloading tables: replace "plan" with what was observed.
- §7 Decision log: dated entries for every result that confirms or changes a decision (cookie or UA requirement, URL lifetime, click behaviour, window placement, the removed-file marker).
- If a result contradicts the requirements or the spec, edit that doc in full prose and commit it: `docs: record E1 results in requirements`. Examples: cookies not needed, URL single-use, `--window-position` ignored on Wayland, the removed-file markers for FR-13.
- §8 changelog.

- [ ] **Step 7: Final verification**

Run: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test -p fitgal-core`
Expected: clean, with all tests passing. Show this output in the final report. Go through the spec's "Done when" checklist item by item.
