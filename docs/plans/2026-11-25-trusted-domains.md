# Trusted domains (FR-2a) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every URL our own code requests (pasted link, direct URL from `/go`, each HTTP redirect of a download) must be on one fixed host list, and a URL that fails is never requested and fails visibly and without retry.

**Architecture:** A new `trust` module in `fitgal-core` owns the host list and `check_trusted`. Three call sites use it: `parse_link` (links), `direct_url_from` (the `/go` answer) and a `reqwest` custom redirect policy in `ReqwestFetcher`. A new non-retryable `UntrustedDomain { host }` error runs through `ResolveError`, `DownloadError`, `queue::FailReason`, and the TS `FailReason` union and `failReasonWord`.

**Tech Stack:** Rust (`url`, `reqwest`, `thiserror`, all already used; no new crate), `wiremock` and `tokio::test` for the fetcher, Svelte/TypeScript with vitest for the UI word.

**Spec:** `docs/specs/2026-11-25-trusted-domains.md`. Also requirements FR-2a and §3 (redaction) in `docs/requirements/2026-11-21-fitgal-dl-requirements.md`.

## Global Constraints

- Branch `feature/fitgirl-import` only. Never merge into `develop`; the owner decides.
- Trusted hosts, exactly: `fuckingfast.co`, `www.fuckingfast.co`, `dl.fuckingfast.co`. Scheme must be `https`. Exact match on the host as parsed by `url` (lowercased, punycode). No suffix or substring matching. An IP, a missing host or a trailing-dot host fails. The port is not checked.
- Pasted links must also be a page host: `fuckingfast.co` or `www.fuckingfast.co`. `dl.fuckingfast.co` is not pastable.
- Scope: only URLs our code requests. The resolver browser's own page loads are out of scope. No page-import hosts (`fitgirl-repacks.site`, `paste.fitgirl-repacks.site`) now. No user-editable list.
- An untrusted direct URL or redirect is a **non-retryable** file error `failed · untrusted domain`; it fails once and stops.
- No URL path in any error, message or log line. Log the host only: `tracing::warn!(host = %host, "untrusted domain rejected")` at the two download points (resolve and redirect). Link rejections are not logged.
- `FailReason::UntrustedDomain` serde name is `untrusted_domain`, stored in the state file. Only add variants; old state files must still load.
- `RejectReason::WrongHost` and its TS union value `wrong_host` do not change.
- No new crate. `cargo clippy -D warnings` and `pnpm check` (0 errors, 0 warnings) clean.
- `AGENTS.md` doc-comment rules: every item has a `///` doc, every module a `//!` header, explicit types where they help a learner, tests named for the behaviour.
- Never name the private reference anywhere tracked. Never commit `CLAUDE.md`, `AGENTS.md`, `.claude/`, `.trail/`, `.superpowers/`, `.mcp.json`, `graphify-out/`, `guide.html`, `guide-assets/`. Commit by explicit path (`git add <paths>`), never `git add -A`/`.`.
- Check commands, used by every Rust task: `cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` (when the task changes only `fitgal-core`, also run `cargo test --workspace` from the repo root, because the core tests live in the workspace).

## Review Focus

1. **Look-alike hosts** (`fuckingfast.co.evil.com`, `evilfuckingfast.co`, `fuckingfast.com`, `fuckingfast.co.` with a trailing dot, an IP, `http://`, a userinfo trick `https://fuckingfast.co@evil.example/`). Expect every one rejected, never matched by suffix. Tests in Task 1 (trust), Task 2 (links).
2. **The `/go` answer is relative or odd** (`/dl/x`, `//evil.example/x`, `http://dl.fuckingfast.co/x`). Expect a relative path to resolve on the link host and pass, a protocol-relative URL to an outside host to fail, `http` to fail. Tests in Task 4.
3. **A redirect chain that leaves the list on a later hop** (trusted → trusted → untrusted). Expect the first request goes out, the untrusted hop is never requested, the error is `UntrustedDomain`, not `Network`. Test in Task 5.
4. **A redirect loop** inside the trusted list. Expect it still stops after reqwest's limit of 10 hops, as a `Network` error, not an endless loop. Test in Task 5.
5. **An error that must not leak the path** (the rejected URL has a secret path and query). Expect neither `Display` nor `Debug` of `Untrusted`, `ResolveError`, `DownloadError` to contain it. Tests in Task 1, Task 4 and Task 5.

---

### Task 1: `trust` module

**Review:** per-task — security (the allowlist rule itself)

**Files:**
- Create: `crates/fitgal-core/src/trust.rs`
- Modify: `crates/fitgal-core/src/lib.rs` (add `pub mod trust;` in alphabetical position, after `store`)

**Interfaces:**
- Produces (`crates/fitgal-core/src/trust.rs`):
  - `pub const TRUSTED_HOSTS: [&str; 3]` = `["fuckingfast.co", "www.fuckingfast.co", "dl.fuckingfast.co"]`.
  - `pub const LINK_HOSTS: [&str; 2]` = `["fuckingfast.co", "www.fuckingfast.co"]`. The one home for the page hosts; `links.rs` reads it in Task 2 (builder choice from the spec: it lives here).
  - `#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)] #[error("untrusted domain: {host}")] pub struct Untrusted { pub host: String }`. No path field.
  - `pub fn check_trusted(url: &Url) -> Result<(), Untrusted>`.
- `Untrusted.host` text (the spec leaves it to the builder, fixed here): the host from `url.host_str()` as parsed; `"(none)"` when there is none (this includes `data:` and other host-less URLs); `"<host> (not https)"` when the scheme is the problem (scheme is checked first, so `http://evil.example` gives `evil.example (not https)`); an IPv6 or IPv4 address is shown as `host_str()` gives it. Never any path, query, fragment or userinfo.

- [ ] **Step 1: Write the failing tests** in `trust.rs` `#[cfg(test)] mod tests` (module header `//!` and the `pub mod trust;` line first, with a `check_trusted` stub that returns `Ok(())`, so the tests compile and fail on behaviour):
  - `the_three_trusted_hosts_pass`: `https://fuckingfast.co/a`, `https://www.fuckingfast.co/a`, `https://dl.fuckingfast.co/dl/x?y=1#z` each `is_ok()`.
  - `host_case_does_not_matter`: `https://FuckingFast.CO/a` and `https://DL.FUCKINGFAST.CO/a` pass.
  - `an_explicit_default_port_still_passes`: `https://dl.fuckingfast.co:443/a` passes.
  - `http_is_rejected_and_says_so`: `http://fuckingfast.co/a` fails with `host == "fuckingfast.co (not https)"`.
  - `look_alike_hosts_are_rejected`: each of `https://fuckingfast.co.evil.com/a`, `https://evilfuckingfast.co/a`, `https://fuckingfast.com/a`, `https://sub.dl.fuckingfast.co/a`, `https://fuckingfast.co./a`, `https://fuckingfast.co@evil.example/a` is `Err`, and the last one's `host == "evil.example"` (the real host, not the userinfo).
  - `an_ip_address_is_rejected`: `https://127.0.0.1/a` and `https://[::1]/a` are `Err`.
  - `a_url_without_a_host_is_rejected`: `Url::parse("data:text/plain,hi")` gives `Err` with `host == "(none)"`.
  - `non_https_schemes_are_rejected`: `file:///etc/passwd` and `ftp://fuckingfast.co/a` are `Err` (`file:` has no host, so `host == "(none)"`; `ftp://fuckingfast.co/a` gives `host == "fuckingfast.co (not https)"`).
  - `the_error_never_holds_the_path`: for `https://evil.example/dl/secret-path?token=abc#frag`, `format!("{error}")` and `format!("{error:?}")` contain neither `secret-path` nor `token`.
  - `link_hosts_are_a_subset_of_the_trusted_hosts`: every `LINK_HOSTS` entry is in `TRUSTED_HOSTS`.
- [ ] **Step 2: Run** `cargo test -p fitgal-core trust` (repo root) → FAIL on the reject cases.
- [ ] **Step 3: Implement** `check_trusted`: reject when `url.scheme() != "https"` (host text `"<host or (none)> (not https)"` per the Interfaces note, unless there is no host, which is just `"(none)"`); then reject when `url.host_str()` is `None` or not exactly in `TRUSTED_HOSTS`. Use `Url::host_str()` only (no string search, no `ends_with`). Doc-comment the module with the rule, and the constant with "the only hosts we request".
- [ ] **Step 4: Run** `cargo test -p fitgal-core trust` → PASS. Then the full check commands (nothing else uses the module yet, so `dead_code` does not fire for `pub` items).
- [ ] **Step 5: Commit** `git add crates/fitgal-core/src/trust.rs crates/fitgal-core/src/lib.rs` — `feat(core): trusted host list and check_trusted`.

---

### Task 2: Pasted and imported links use the list

**Files:**
- Modify: `crates/fitgal-core/src/links.rs` (remove `ALLOWED_HOSTS` at line 44, change `check_host` at line 82), `crates/fitgal-core/src/error.rs` (the `WrongHost` message at line 27)
- Test: `crates/fitgal-core/src/links.rs` (existing `mod tests`)

**Interfaces:**
- Consumes: `trust::LINK_HOSTS: [&str; 2]` (Task 1).
- Produces: `LinkError::WrongHost(String)` keeps its shape. Its message becomes `untrusted domain: {0} (only fuckingfast.co links are accepted)`. `parse_link` keeps its check order (empty, parse, `NotHttps`, host, id, filename). `RejectReason::WrongHost` and TS `"wrong_host"` do not change.

- [ ] **Step 1: Write the failing tests** in `links.rs` `mod tests`:
  - `the_download_host_cannot_be_pasted`: `parse_link("https://dl.fuckingfast.co/abc#f.rar")` is `Err(LinkError::WrongHost("dl.fuckingfast.co".to_string()))`.
  - `look_alike_link_hosts_are_wrong_host`: `https://fuckingfast.co.evil.com/a#x`, `https://evilfuckingfast.co/a#x`, `https://fuckingfast.co./a#x` each match `Err(LinkError::WrongHost(_))`.
  - `wrong_host_message_names_the_host_only`: for `https://fuckingfast.com/secret#x`, `LinkError::WrongHost("fuckingfast.com".to_string()).to_string() == "untrusted domain: fuckingfast.com (only fuckingfast.co links are accepted)"`. (Put this one in `error.rs` `mod tests`.)
  - `a_batch_row_for_the_download_host_is_wrong_host`: `parse_batch("https://dl.fuckingfast.co/a#x", &HashSet::new())` has one `BatchRow::Rejected` with `reason == RejectReason::WrongHost` and a `message` that contains `dl.fuckingfast.co` and not `/a`. (Read the existing `parse_batch` tests around line 642 for the exact `BatchRow::Rejected` field names.)
- [ ] **Step 2: Run** `cargo test -p fitgal-core links` and `cargo test -p fitgal-core error` → the dl-host and message tests FAIL.
- [ ] **Step 3: Implement**: delete `ALLOWED_HOSTS`; `check_host` uses `crate::trust::LINK_HOSTS.contains(&host)` and still returns `LinkError::WrongHost(host.to_string())`. The payload stays the bare host, so the existing `WrongHost("fuckingfast.com")` tests stay valid; only `Display` changes. Update `check_host`'s doc comment, and the `WrongHost` doc comment and `#[error(...)]` text in `error.rs`. Keep `NotHttps` as is.
- [ ] **Step 4: Run** the two commands from Step 2 → PASS (the existing `WrongHost("fuckingfast.com")` tests at lines 429–446 must still pass), then the full check commands.
- [ ] **Step 5: Commit** `git add crates/fitgal-core/src/links.rs crates/fitgal-core/src/error.rs` — `feat(core): pasted links read the trusted host list`.

---

### Task 3: `UntrustedDomain` error, non-retryable, and `FailReason`

**Files:**
- Modify: `crates/fitgal-core/src/error.rs` (`ResolveError` ~line 41, `DownloadError` ~line 125, `is_retryable` ~line 193, `From<ResolveError>` ~line 213), `crates/fitgal-core/src/queue/mod.rs` (`FailReason` line 159, `from_error` line 188)
- Test: both files' existing `mod tests`

**Interfaces:**
- Produces:
  - `ResolveError::UntrustedDomain { host: String }`, `#[error("untrusted domain: {host}")]`. Used by Task 4.
  - `DownloadError::UntrustedDomain { host: String }`, `#[error("untrusted domain: {host}")]`. Used by Task 5.
  - `From<ResolveError> for DownloadError` maps `ResolveError::UntrustedDomain { host }` to `DownloadError::UntrustedDomain { host }`. The arm sits **before** the catch-all `other => DownloadError::Resolve(other)` arm (which would make it retryable).
  - `DownloadError::is_retryable` returns `false` for it (put it in the non-retryable arm).
  - `queue::FailReason::UntrustedDomain` (serde `untrusted_domain`); `FailReason::from_error` maps `DownloadError::UntrustedDomain { .. }` to it.

- [ ] **Step 1: Write the failing tests**:
  - `error.rs`: `untrusted_domain_resolve_error_becomes_the_download_error` — `DownloadError::from(ResolveError::UntrustedDomain { host: "evil.example".into() })` matches `DownloadError::UntrustedDomain { host }` with `host == "evil.example"`, and `!is_retryable()`, and its `to_string() == "untrusted domain: evil.example"`.
  - `error.rs`: add a row `DownloadError::UntrustedDomain { host: "evil.example".to_string() }` to the `not_retryable` list in `retryable_errors_follow_the_spec_table`.
  - `queue/mod.rs`: add `(DownloadError::UntrustedDomain { host: "evil.example".to_string() }, FailReason::UntrustedDomain)` to the cases of `from_error_covers_every_download_error`.
  - `queue/mod.rs`: `untrusted_domain_reason_uses_its_snake_case_name_in_the_state_file` — `serde_json::to_string(&FailReason::UntrustedDomain).unwrap() == "\"untrusted_domain\""`, and it round-trips through `from_str`. (If `serde_json` is already used in this crate's tests, as the store tests do, reuse it.)
  - `error.rs`: `untrusted_domain_is_not_swallowed_by_the_catch_all_resolve_arm` — the new row of the causes-style tests (`other_resolve_errors_are_retryable` stays as is; it must not list this cause): `DownloadError::from(ResolveError::UntrustedDomain { .. })` is **not** `DownloadError::Resolve(_)`. It fails if the arm is placed after `other`.
- [ ] **Step 2: Run** `cargo test -p fitgal-core error` and `cargo test -p fitgal-core queue::tests` → FAIL to compile (variants missing).
- [ ] **Step 3: Implement** the variants with `///` docs (say: the URL's host is not on the trusted list; the value is the host only, never the path), the `From` arm (before the catch-all `other` arm), the `is_retryable` arm (non-retryable) and the `from_error` arm. Let the compiler list every `match` that needs the new variant, and fix each one it reports (also in `src-tauri`).
- [ ] **Step 4: Run** the Step 2 commands → PASS, then the full check commands (`cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`, and `cargo test --workspace`).
- [ ] **Step 5: Commit** `git add crates/fitgal-core/src/error.rs crates/fitgal-core/src/queue/mod.rs` (add any other file the compiler forced, by explicit path) — `feat(core): non-retryable UntrustedDomain download error and fail reason`.

---

### Task 4: The `/go` direct URL is checked

**Review:** per-task — security (a host answer must not choose where we download from)

**Files:**
- Modify: `crates/fitgal-core/src/resolve/chrome.rs` (`direct_url_from` at line 600; imports)
- Test: `crates/fitgal-core/src/resolve/chrome.rs` (existing `mod tests`, next to the `direct_url_from` tests at lines 725–739; reuse the `link()` helper)

**Interfaces:**
- Consumes: `trust::check_trusted` (Task 1), `ResolveError::UntrustedDomain { host }` (Task 3).
- Produces: `fn direct_url_from(link: &ParsedLink, redirect: &str) -> Result<Url, ResolveError>` keeps its signature and stays pure (no logging). It joins as now (a join failure is still `BadRedirect`, checked first), then calls `check_trusted` on the joined URL; on `Err(Untrusted { host })` it returns `ResolveError::UntrustedDomain { host }`. The log goes at its caller: in `post_go`, where `direct_url_from(link, &redirect)` is called, match the error and on `ResolveError::UntrustedDomain { host }` log `tracing::warn!(host = %host, "untrusted domain rejected")` before returning it. The host only, never the URL.

- [ ] **Step 1: Write the failing tests** (in the same `mod tests`):
  - `an_absolute_download_host_url_is_trusted`: the existing test at line 725 already covers `https://dl.fuckingfast.co/dl/secret`; keep it unchanged and make sure it still passes.
  - `a_relative_redirect_resolves_on_the_link_host_and_passes`: the existing test at line 731 (`/dl/secret` → `https://fuckingfast.co/dl/secret`); keep unchanged.
  - `an_outside_host_is_untrusted`: `direct_url_from(&link(), "https://evil.example/dl/secret")` is `Err(ResolveError::UntrustedDomain { host })` with `host == "evil.example"`; `error.to_string()` does not contain `secret`.
  - `a_protocol_relative_url_to_an_outside_host_is_untrusted`: `"//evil.example/dl/secret"` gives `UntrustedDomain` with `host == "evil.example"`.
  - `an_http_download_url_is_untrusted`: `"http://dl.fuckingfast.co/dl/secret"` gives `UntrustedDomain` with `host == "dl.fuckingfast.co (not https)"`.
  - `an_unparsable_redirect_is_still_a_bad_redirect`: the existing `https://[::1/secret` test (line 737) stays and still gives `BadRedirect`.
- [ ] **Step 2: Run** `cargo test -p fitgal-core resolve::chrome` → the three new reject tests FAIL.
- [ ] **Step 3: Implement** the check in `direct_url_from` (after the existing `join`/`BadRedirect` step) and the `warn!` in `post_go`; update `direct_url_from`'s doc comment (it now also says "and must be on the trusted list"). `post_go` needs a live page, so the log line has no unit test; Task 7 greps for it.
- [ ] **Step 4: Run** `cargo test -p fitgal-core resolve::chrome` → PASS, then the full check commands.
- [ ] **Step 5: Commit** `git add crates/fitgal-core/src/resolve/chrome.rs` — `feat(core): check the /go direct URL against the trusted list`.

---

### Task 5: The download redirect policy

**Review:** per-task — security (the redirect hop is where a host answer can send us elsewhere)

**Files:**
- Modify: `crates/fitgal-core/src/download/fetcher.rs` (`ReqwestFetcher` line 30, `new` line 36, `fetch` line 69, add a helper near `network_error` line 104; module doc line 1–9)
- Test: `crates/fitgal-core/src/download/fetcher.rs` (existing `mod tests`, which already uses `wiremock`)

**Interfaces:**
- Consumes: `trust::{check_trusted, Untrusted}` (Task 1), `DownloadError::UntrustedDomain { host }` (Task 3).
- Produces (`fetcher.rs`):
  - `impl ReqwestFetcher { pub fn with_redirect_check(check: fn(&Url) -> Result<(), Untrusted>) -> Result<ReqwestFetcher, DownloadError> }`. Builds the same client as today (connect timeout 15 s, `.referer(false)`, no cookie jar) plus `.redirect(reqwest::redirect::Policy::custom(...))`. A custom policy drops reqwest's own 10-hop limit, so the closure enforces it. It takes the `Attempt`; it first runs `check(attempt.url())`, and on `Err(untrusted)` returns `attempt.error(untrusted)`; then, when `attempt.previous().len() > 10`, returns `attempt.error("too many redirects")` (this surfaces as `Network`, as today); otherwise `attempt.follow()`. `fn` pointer (not a generic closure) so `ReqwestFetcher` stays one concrete `Clone` type.
  - `ReqwestFetcher::new()` is `ReqwestFetcher::with_redirect_check(trust::check_trusted)`. Signature unchanged, so no caller (`src-tauri` `setup.rs`, `settings.rs`, `shutdown.rs`, the `examples/`) changes.
  - `fn untrusted_in(error: &reqwest::Error) -> Option<&Untrusted>`: walks `std::error::Error::source()` and returns the first cause that `downcast_ref::<Untrusted>()`s. (The spec leaves the helper to the builder.)
  - In `fetch`, the `send().await` error is mapped by one rule: if `untrusted_in(&error)` is `Some(u)`, log `tracing::warn!(host = %u.host, "untrusted domain rejected")` and return `DownloadError::UntrustedDomain { host: u.host.clone() }`; else `network_error(error)` as now. Only `Untrusted.host` is read: never `error.url()`, never the reqwest error's text (the previous URL holds the secret path). Body-stream errors (`bytes_stream`) cannot carry it and stay `network_error`. The first request is never checked in the fetcher (it was checked at link or `/go` time). Cookies stay matched against the first URL.

- [ ] **Step 1: Write the failing tests** in `mod tests` (`#[tokio::test]`; a `fn allow_local(url: &Url) -> Result<(), Untrusted>` helper that accepts `host_str() == Some("127.0.0.1")` on **any port and over `http`** (wiremock serves plain http and a `fn` pointer cannot capture a port), and `Err(Untrusted { host })` otherwise; and optionally a small `fn request(url: &Url) -> FetchRequest<'_>` helper with no cookies, empty user agent, `start: None`):
  - `a_redirect_to_an_untrusted_host_fails_without_retry_and_is_never_requested`: server A answers `GET /dl/file` with `302` and `Location: <server B uri>/dl/file`; server B has a `200` mock. `ReqwestFetcher::new()` (production check, which rejects `http://127.0.0.1`). `fetch` on A's URL is `Err(DownloadError::UntrustedDomain { host })` with `host == "127.0.0.1 (not https)"`, `!error.is_retryable()`, `format!("{error:?}")` and `error.to_string()` contain neither `/dl/file` nor `secret`; `serverB.received_requests().await.unwrap().len() == 0`; server A saw exactly 1 request.
  - `a_redirect_to_a_trusted_host_is_followed`: server A answers `302` with `Location: /dl/real` (a path on A); server A also has `GET /dl/real` → `200` with body `b"0123456789"`. `ReqwestFetcher::with_redirect_check(allow_local)`. `fetch` is `Ok` with `status == 200`, the body reads back as `b"0123456789"`, and A received 2 requests.
  - `a_redirect_to_another_host_the_check_allows_is_followed_across_servers`: same as above but the `Location` is B's absolute URL and `allow_local` accepts it (both are `127.0.0.1`); B received 1 request. (Proves the check, not a same-origin rule, decides.)
  - `a_later_hop_to_an_untrusted_host_is_still_rejected`: a check function `fn only_first_port(url)`—not possible with a `fn` pointer and a runtime port; instead use `allow_local` for A → A `/hop` and make the second hop's `Location` a different **host name** (`http://localhost:<B port>/dl/file`; `localhost` is not `127.0.0.1`, so `allow_local` rejects it). Expect `UntrustedDomain` with `host` starting `localhost` and B at 0 requests.
  - `a_redirect_loop_ends_in_a_network_error_after_the_hop_limit`: A answers `GET /loop` with `302 Location: /loop` forever; `with_redirect_check(allow_local)`. `fetch` is `Err(DownloadError::Network(_))` (and `!matches!(error, DownloadError::UntrustedDomain { .. })`, and `error.is_retryable()`). A received at most 12 requests (the policy errors when `previous().len() > 10`, so 11 or 12 requests arrive; the test only needs to prove the loop stops).
  - Keep every existing fetcher test unchanged (they use `ReqwestFetcher::new()` with no redirect, so they still pass).
- [ ] **Step 2: Run** `cargo test -p fitgal-core download::fetcher` → FAIL to compile (`with_redirect_check` missing), then after a stub, FAIL on the reject tests.
- [ ] **Step 3: Implement** the three items in Interfaces. Update the module doc (a third bullet: **Redirects are checked.** Each hop must pass the trusted-host check, or the fetch fails with `UntrustedDomain`). `with_redirect_check` has a `///` doc that says it exists so tests can trust `127.0.0.1`, and that production code uses `new()`.
- [ ] **Step 4: Run** `cargo test -p fitgal-core download::fetcher` → PASS; then the integration tests, which use `ReqwestFetcher::new()` against `127.0.0.1` without redirects: `cargo test -p fitgal-core --test download` (check the test target name in `crates/fitgal-core/tests/` / `Cargo.toml` first); then the full check commands (`cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`, and `cargo test --workspace`).
- [ ] **Step 5: Commit** `git add crates/fitgal-core/src/download/fetcher.rs` — `feat(core): check every download redirect against the trusted list`.

---

### Task 6: The UI says "untrusted domain"

**Files:**
- Modify: `src/lib/api.ts` (`FailReason` union, line 18), `src/lib/status.ts` (`failReasonWord`, line 97)
- Test: `src/lib/status.test.ts` (the `failReasonWord` describe, line 134)

**Interfaces:**
- Consumes: the Rust serde name `untrusted_domain` (Task 3).
- Produces: `FailReason` gains `| "untrusted_domain"`. `failReasonWord("untrusted_domain")` returns `"untrusted domain"`, so `fileStatusText` shows `failed · untrusted domain`.

- [ ] **Step 1: Write the failing test**: add the row `["untrusted_domain", "untrusted domain"]` to the `words` table in `has a short word for every reason`, and in the `fileStatusText` describe add `shows untrusted domain as the reason for a failure`: a file with status `{ Failed: "untrusted_domain" }` gives `"failed · untrusted domain"` (copy the arrangement from the `"failed · network"` test at line 129).
- [ ] **Step 2: Run** `pnpm test` → FAIL (type error / `undefined`); `pnpm check` also reports the missing union member.
- [ ] **Step 3: Implement**: add the union member (keep the union's existing order, new one last) and the `case "untrusted_domain": return "untrusted domain";` in the exhaustive `switch`.
- [ ] **Step 4: Run** `pnpm test` → PASS; `pnpm check` → 0 errors, 0 warnings.
- [ ] **Step 5: Commit** `git add src/lib/api.ts src/lib/status.ts src/lib/status.test.ts` — `feat(ui): show untrusted domain as a failure reason`.

---

### Task 7: Final review and guide backlog

**Files:**
- Modify: `/home/senuka/Documents/Code/FitGal-DL/.superpowers/guide-backlog.md` (the single backlog in the main checkout; gitignored; never committed). `guide.html` is paused: do **not** edit it.

- [ ] **Step 1: Run every check once**: `cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`, `cargo test --workspace` (repo root), `pnpm check`, `pnpm test`. All green.
- [ ] **Step 2: Spec coverage walk**: for each Goal (1 pasted links, 2 `/go` direct URL, 3 every redirect), the visible failure (rejected row naming the host; `failed · untrusted domain`), the host-only log line at both download points, and each Anti-goal (look-alike hosts, no path in any message or log, no retry loop), point at the test that proves it. Run `rg 'untrusted domain rejected' crates` → exactly 2 hits (`post_go` in `resolve/chrome.rs`, `fetch` in `download/fetcher.rs`), both host-only, and none inside `direct_url_from`. Run `rg 'ALLOWED_HOSTS' crates src-tauri/src` → no hits.
- [ ] **Step 3: Doc check**: every new item has a `///` or `//!` doc; no private-reference name in tracked files (`git grep` for it, using the name from the owner's rules, in the diff only).
- [ ] **Step 4: Append one line** to `/home/senuka/Documents/Code/FitGal-DL/.superpowers/guide-backlog.md` (do not create a copy in the worktree), in that file's line style (date · commit · files/symbols · what to teach and which guide section): `2026-11-25 · <commit> · trust.rs (TRUSTED_HOSTS, LINK_HOSTS, check_trusted, Untrusted), fetcher redirect policy + with_redirect_check, UntrustedDomain errors/FailReason · teach exact-host allowlist, reqwest custom redirect policy, error source-chain downcast · §3 walkthrough, §5 prior art, §6 decision log.` Do not touch `guide.html`.
- [ ] **Step 5: Commit** nothing new is expected here. If Step 2 or 3 found a fix, commit it by explicit path with `fix(core): …`; the backlog file is gitignored and stays uncommitted.
