# Download Engine Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a `download` module to `fitgal-core` that turns a resolved direct URL into a verified file on disk, with resume, retry with backoff, cancellation and progress, plus an `examples/fetch.rs` CLI that runs link → file end to end.

**Architecture:** Pure decisions (Content-Range parsing, what a response means, size checks, backoff, speed) live in small unit-tested modules. `engine.rs` is the I/O glue for one attempt (`download_once`); `retry.rs` wraps it in the FR-18 loop (`download_file`), re-resolving before every attempt. The HTTP client sits behind the `HttpFetcher` trait; `ReqwestFetcher` is the only implementation. Everything is plain `async fn`s that own what they touch: no shared `Mutex`, no spawned tasks inside the engine.

**Tech Stack:** Rust 1.96 (edition 2024), tokio 1 (+ `fs`, `io-util`, `sync`), tokio-util 0.7 (`CancellationToken`), reqwest 0.13 (+ `stream`), bytes 1, futures 0.3, thiserror 2, tracing 0.1. Dev only: wiremock 0.6, tempfile 3, tokio `signal` + `test-util`.

**Spec:** `docs/specs/2026-11-21-download-engine.md` (requirements §3, §4, FR-12–FR-20, §15 C1/C3/C5)

## Global Constraints

- No `unwrap`/`expect` outside tests and the example's startup. Errors use `thiserror`; logs use `tracing`.
- Every module starts with a `//!` doc; every public item has `///` docs. Small functions, explicit types where they help a Rust learner, no macros of our own, no needless generics beyond the spec's trait bounds.
- A direct URL, a cookie value or a body longer than 300 characters never appears in a log, an error's `Display`, or a `Debug` output. `FetchRequest` and `FetchResponse` do **not** derive `Debug`.
- No shared `Mutex`. The engine's futures stay `Send` (no `Rc`, no `RefCell`, no std lock guard held across `.await`), because the queue will `tokio::spawn` them.
- reqwest keeps default features plus `stream` only. No `gzip`/`brotli`/`deflate`: the bytes on the wire must be the file's bytes, so `Content-Length` matches what is written.
- No `rand` crate: jitter comes from `SystemTime`.
- Constants (exact values): connect timeout **15 s**; stall timeout **30 s**; progress interval **250 ms**; speed window **3 s**; maximum jitter **20 %**; `RetryPolicy::default()` = `max_attempts: 5`, `base: 2 s`, `cap: 60 s`.
- Never name the private reference in code, comments, docs or commit messages. A real link is typed on the command line only and never written to a tracked file.
- Checks, from the repo root: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test -p fitgal-core`.
- Commit per task with `git add <explicit paths>` and a conventional message (`feat(core): …`, `test(core): …`, `docs: …`). Never commit `guide.html`, `CLAUDE.md`, `AGENTS.md`, `.claude/`, `.trail/`, `.superpowers/`. Work stays on `feature/download-engine`.
- `guide.html` is updated once, in Task 9, after the live run (owner's process step 5). It is never committed.

## Decisions this plan makes (not spelled out in the spec)

1. **New variant `DownloadError::Incomplete { expected, actual }`.** The spec's tests want a body that ends early to resume in `download_file`, but its table says `SizeMismatch` is never retried. A short body is a dropped connection, so it gets its own retryable variant. `SizeMismatch` keeps its meaning: the file ran past the total, or the totals disagree. The spec is updated to match before Task 1.
2. **`max_attempts` counts every attempt**, the first included (spec: "after `max_attempts` failed attempts"). With the default 5, the waits are 2, 4, 8 and 16 s; the formula still gives 32 s for a sixth attempt.
3. **The 30 s stall timeout also covers waiting for the response headers**, so a server that accepts the connection and then says nothing can't hang an attempt.
4. **A restart from 0 happens at most once per attempt.** If the second response asks for another restart (a 206 at the wrong start again, or a 416 with the wrong total), the attempt fails with `HttpStatus(<that status>)`, which isn't retried.
5. **Effective total** = the total this response reports, else `Destination::known_total`. If both are present and differ, the result is `SizeMismatch { expected: known, actual: reported }`.
6. **`download_file` learns the total through the progress channel.** The engine sends a `Progress` with `bytes_total` as soon as it knows the total. After a failed attempt, `download_file` copies `progress.borrow().bytes_total` into its own `Destination::known_total` if that is still `None`. This keeps the spec's signatures.
7. **Never overwrite at rename.** Besides the spec's start check, the engine checks that the final file still doesn't exist right before the rename (`rename` replaces files silently on Linux). If it exists, the attempt returns `DestinationExists` and keeps the `.part` file.
8. **Cancelling during `resolve` drops the resolver's future.** The browser tab may stay on the link page; the next `resolve` navigates anyway.
9. **`Network` text** = the reqwest error after `without_url()`, followed by its `source()` chain joined with `": "` (the top-level text alone, "error sending request", says nothing useful). None of those layers holds the URL path, and a test proves it.
10. **Cancel-during-body and stall tests use a fake `HttpFetcher`** (one chunk, then a stream that never ends), not wiremock, because wiremock can't pause in the middle of a body. The stall test runs on tokio's paused clock, so it takes no real 30 s.
11. **Integration tests** live in one test crate, `crates/fitgal-core/tests/download/` (`main.rs` + modules), so shared helpers don't trip `dead_code` under `-D warnings`.
12. **Pure helpers** `agreed_total` and `check_length` sit in `range.rs` next to `plan_response`, so every size rule is unit-tested without I/O.

## Review Focus

1. **A body that stops arriving without the connection closing** (a slow or stuck host). The attempt must fail with `Network` after 30 s, not hang forever. Test: `stalled_body_is_a_network_error` (Task 5).
2. **The direct URL leaking through an error message.** A connection error's text and `Debug` must not contain the URL path. Test: `network_error_text_hides_the_url` (Task 4).
3. **A server that keeps failing.** The loop must stop after exactly `max_attempts` attempts, each re-resolving once. Test: `retries_stop_after_max_attempts` (Task 6).
4. **Pausing while the resolver waits for a Cloudflare click** (C2: pausing must release the resolver). `download_file` returns `Cancelled` within 1 s. Test: `cancel_while_resolving_returns_cancelled` (Task 6).
5. **A server that sends more bytes than its total** (a false `Done` is the spec's first anti-goal). The attempt fails with `SizeMismatch`, no final file appears, and the `.part` file is not longer than the total. Test: `body_longer_than_total_is_size_mismatch` (Task 5).

---

### Task 1: `DownloadError`, the `download` module and its public types

**Files:**
- Modify: `crates/fitgal-core/Cargo.toml` (add `bytes = "1"` to `[dependencies]`), `crates/fitgal-core/src/lib.rs`, `crates/fitgal-core/src/error.rs`
- Create: `crates/fitgal-core/src/download/mod.rs`
- Modify: `docs/specs/2026-11-21-download-engine.md` (decisions 1–5 and 10 above: the `Incomplete` row, `SizeMismatch` meaning, step 8's short/long split, the header wait in step 9, `max_attempts` counting, the cancel/stall tests using a fake fetcher)
- Commit: `Cargo.lock`, `docs/plans/2026-11-21-download-engine.md`

**Interfaces:**
- Produces (in `error.rs`, re-exported from `lib.rs` next to `LinkError`, `ResolveError`):
  ```rust
  #[derive(Debug, Error)]
  pub enum DownloadError {
      FileRemoved,                                   // "the file was removed from the host"
      ResolverUnavailable(ResolveError),             // "cannot resolve links: {0}"
      Resolve(ResolveError),                         // "resolving the link failed: {0}"
      HttpStatus(u16),                               // "the download server answered HTTP {0}"
      Network(String),                               // "network error: {0}"
      SizeMismatch { expected: u64, actual: u64 },   // "size mismatch: expected {expected} bytes, got {actual}"
      Incomplete { expected: u64, actual: u64 },     // "the download stopped at {actual} of {expected} bytes"
      UnexpectedBody,                                // "the server sent a web page instead of the file"
      DestinationExists(PathBuf),                    // "the file already exists: {}", .0.display()
      Io(#[from] std::io::Error),                    // "disk error: {0}"
      RetriesExhausted { attempts: u32, last: Box<DownloadError> }, // "gave up after {attempts} attempts: {last}"
  }
  impl DownloadError { pub fn is_retryable(&self) -> bool }
  impl From<ResolveError> for DownloadError        // written by hand: two variants hold a ResolveError
  ```
  `is_retryable` is true for `Resolve`, `Network`, `Incomplete`, `UnexpectedBody`, and `HttpStatus(429 | 500..=599)`; false for everything else. `From<ResolveError>`: `GoRejected { status: 404 | 410, .. }` → `FileRemoved`; `BrowserNotFound | NoAppDataDir | BadConfig(_)` → `ResolverUnavailable`; anything else → `Resolve`.
- Produces (in `download/mod.rs`; `lib.rs` gains `pub mod download;`): `FetchRequest<'a>`, `FetchResponse`, `HttpFetcher`, `Destination`, `Progress`, `DownloadOutcome` exactly as in the spec's Interfaces block, plus:
  ```rust
  pub type BodyStream = Pin<Box<dyn Stream<Item = Result<Bytes, DownloadError>> + Send>>;
  impl Destination {
      pub fn final_path(&self) -> PathBuf  // <folder>/<filename>
      pub fn part_path(&self) -> PathBuf   // <folder>/<filename>.part
  }
  ```
  Derives: `Destination: Debug, Clone`; `Progress: Debug, Clone, Copy, Default, PartialEq`; `DownloadOutcome: Debug, PartialEq, Eq`.

- [ ] **Step 1: Update the spec** with decisions 1–5 and 10, as listed under Files.

- [ ] **Step 2: Write the failing tests** (in `error.rs` and `download/mod.rs` test modules)

```rust
#[test] fn go_rejected_404_and_410_become_file_removed() {
    for status in [404, 410] {
        let error = DownloadError::from(ResolveError::GoRejected { status, body: String::new() });
        assert!(matches!(error, DownloadError::FileRemoved));
    }
}
#[test] fn missing_browser_or_config_is_resolver_unavailable() {
    // BrowserNotFound, NoAppDataDir, BadConfig("x") → ResolverUnavailable(_), and !is_retryable()
}
#[test] fn other_resolve_errors_are_retryable() {
    // GoRejected { status: 403, .. } and BadRedirect → Resolve(_), and is_retryable()
}
#[test] fn retryable_errors_follow_the_spec_table() {
    // retryable:     Network("x"), Incomplete{expected:10, actual:4}, UnexpectedBody, HttpStatus(429), HttpStatus(503)
    // not retryable: FileRemoved, HttpStatus(403), HttpStatus(206), SizeMismatch{expected:10, actual:12},
    //                DestinationExists("a".into()), Io(io::Error::other("x")),
    //                RetriesExhausted{attempts:5, last: Box::new(Network("x"))}
}
#[test] fn part_file_sits_next_to_the_final_file() {
    // folder "games/x", filename "a.rar" → final_path "games/x/a.rar", part_path "games/x/a.rar.part"
}
```

- [ ] **Step 3: Run them to see them fail**
Run: `cargo test -p fitgal-core download` and `cargo test -p fitgal-core error`. Expected: compile errors (types not defined).

- [ ] **Step 4: Implement** the types above. `mod.rs`'s `//!` doc explains the module's flow (resolve → `download_once` → verify → rename, wrapped by `download_file`) and why the fetcher is a trait (FR-14, E2/E5 later).

- [ ] **Step 5: Run the checks** — the full check command from Global Constraints. Expected: clean, all tests pass.

- [ ] **Step 6: Commit**
```bash
git add docs/specs/2026-11-21-download-engine.md docs/plans/2026-11-21-download-engine.md \
  crates/fitgal-core/Cargo.toml Cargo.lock crates/fitgal-core/src/lib.rs \
  crates/fitgal-core/src/error.rs crates/fitgal-core/src/download/mod.rs
git commit -m "feat(core): add DownloadError and the download module's types"
```

---

### Task 2: `range.rs`: what a response means, and the size rules

**Files:**
- Create: `crates/fitgal-core/src/download/range.rs` (with its tests)
- Modify: `crates/fitgal-core/src/download/mod.rs` (`mod range;`, private to the crate)
- Modify: `docs/requirements/2026-11-21-fitgal-dl-requirements.md` FR-16: the 206 bullet becomes "A `206` response whose `Content-Range` start matches appends to the file; the range end is ignored (the host reports it wrong, §3)."

**Interfaces:**
- Consumes: `FetchResponse`, `DownloadError` (Task 1).
- Produces:
  ```rust
  #[derive(Debug, PartialEq, Eq)]
  pub(crate) struct ContentRange { pub start: Option<u64>, pub total: Option<u64> }
  pub(crate) fn parse_content_range(value: &str) -> Option<ContentRange>;

  #[derive(Debug)]
  pub(crate) enum ResponsePlan {
      Append { total: Option<u64> },          // 206 at our start
      WriteFromStart { total: Option<u64> },  // 200: empty the .part, write from byte 0
      AlreadyComplete { total: u64 },         // 416 whose total == .part length
      RestartFromZero,                        // 206 elsewhere, or 416 with another/no total
      Fail(DownloadError),
  }
  pub(crate) fn plan_response(response: &FetchResponse, part_len: u64) -> ResponsePlan;

  /// The total to verify against (decision 5).
  pub(crate) fn agreed_total(known: Option<u64>, reported: Option<u64>) -> Result<Option<u64>, DownloadError>;
  /// The final length check: Ok(verified total) or Incomplete / SizeMismatch. `None` total → Ok(len) (C5).
  pub(crate) fn check_length(len: u64, total: Option<u64>) -> Result<u64, DownloadError>;
  ```
- `parse_content_range`: strip `"bytes "`; split at `/`; left is `*` (start `None`) or `a-b` (both must be `u64`; `b` is read and thrown away); right is `*` (total `None`) or a `u64`. Anything else → `None`.
- `plan_response` checks in this order: 404/410 → `Fail(FileRemoved)`; 200/206 whose `Content-Type` media type is `text/html` (case-insensitive, parameters ignored) → `Fail(UnexpectedBody)`; 206 → `Append` if the parsed start is `Some(part_len)`, else `RestartFromZero`; 200 → `WriteFromStart { total: Content-Range total, else Content-Length }`; 416 → `AlreadyComplete` if the parsed total is `Some(part_len)`, else `RestartFromZero`; any other status → `Fail(HttpStatus(status))`.

- [ ] **Step 1: Write the failing tests** (a test helper builds a `FetchResponse` with an empty body: `Box::pin(futures::stream::empty())`)

```rust
#[test] fn parses_a_byte_range_with_total()  // "bytes 4-9/10" → start Some(4), total Some(10)
#[test] fn parses_an_unsatisfied_range()     // "bytes */10"   → start None,    total Some(10)
#[test] fn parses_an_unknown_total()         // "bytes 4-9/*"  → start Some(4), total None
#[test] fn rejects_garbage()                 // "", "bytes", "bytes x-9/10", "items 0-9/10", "bytes 4-9/ten", "bytes 4-9" → None

#[test] fn partial_content_at_our_start_appends()          // 206, "bytes 4-9/10", len 4 → Append { total: Some(10) }
#[test] fn partial_content_with_a_wrong_end_still_appends() // 206, "bytes 4-99999/10", len 4 → Append { total: Some(10) } (E1 quirk)
#[test] fn partial_content_at_another_start_restarts()     // 206, "bytes 0-9/10", len 4 → RestartFromZero; 206 with no Content-Range → RestartFromZero
#[test] fn full_response_writes_from_start()               // 200, Content-Length 10, len 4 → WriteFromStart { total: Some(10) }
#[test] fn unsatisfiable_range_with_our_length_is_complete() // 416, "bytes */10", len 10 → AlreadyComplete { total: 10 }
#[test] fn unsatisfiable_range_with_another_total_restarts() // 416, "bytes */12", len 10 → RestartFromZero; 416 with no header → RestartFromZero
#[test] fn gone_statuses_mean_file_removed()                // 404, 410 → Fail(FileRemoved)
#[test] fn other_statuses_are_http_status_errors()          // 403, 429, 500, 503 → Fail(HttpStatus(same code))
#[test] fn html_on_200_or_206_is_unexpected_body()          // "text/html; charset=utf-8" on 200 and 206, "TEXT/HTML" on 200 → Fail(UnexpectedBody);
                                                            // "application/octet-stream" on 200 → WriteFromStart

#[test] fn agreed_total_rules() {
    // (None, None) → Ok(None); (Some(10), None) → Ok(Some(10)); (None, Some(10)) → Ok(Some(10));
    // (Some(10), Some(10)) → Ok(Some(10)); (Some(10), Some(20)) → Err(SizeMismatch { expected: 10, actual: 20 })
}
#[test] fn check_length_rules() {
    // (10, Some(10)) → Ok(10); (4, Some(10)) → Err(Incomplete { expected: 10, actual: 4 });
    // (12, Some(10)) → Err(SizeMismatch { expected: 10, actual: 12 }); (7, None) → Ok(7)
}
```

- [ ] **Step 2: Run them to see them fail.** Run: `cargo test -p fitgal-core range`. Expected: compile errors.
- [ ] **Step 3: Implement** the functions in `range.rs`, and update FR-16 in the requirements.
- [ ] **Step 4: Run the checks.** Expected: clean.
- [ ] **Step 5: Commit**
```bash
git add crates/fitgal-core/src/download/range.rs crates/fitgal-core/src/download/mod.rs \
  docs/requirements/2026-11-21-fitgal-dl-requirements.md
git commit -m "feat(core): decide what a download response means"
```

---

### Task 3: `backoff.rs` and `speed.rs`

**Files:**
- Create: `crates/fitgal-core/src/download/backoff.rs`, `crates/fitgal-core/src/download/speed.rs` (each with its tests)
- Modify: `crates/fitgal-core/src/download/mod.rs` (`mod backoff; mod speed;`, crate-private)

**Interfaces:**
- Produces:
  ```rust
  /// min(base * 2^(attempt-1), cap), plus `jitter` × 20 % of that. `attempt` 0 counts as 1.
  /// `jitter` is a fraction in 0.0..=1.0. Saturates instead of overflowing.
  pub(crate) fn backoff_delay(attempt: u32, base: Duration, cap: Duration, jitter: f64) -> Duration;
  /// A fraction in 0.0..1.0 from `SystemTime::now()`: (subsec_nanos / 1_000) % 1_000 / 1_000.0.
  /// Microseconds, not nanoseconds, because Windows' clock ticks in 100 ns steps.
  pub(crate) fn jitter_from_clock() -> f64;

  /// Rolling 3-second speed over (Instant, bytes_done) samples (std::time::Instant).
  pub(crate) struct SpeedMeter { samples: VecDeque<(Instant, u64)> }
  impl SpeedMeter {
      pub(crate) fn new() -> SpeedMeter;
      /// Adds a sample and drops samples more than 3 s older than `now`.
      pub(crate) fn record(&mut self, now: Instant, bytes_done: u64);
      /// (newest.bytes - oldest.bytes) / seconds between them; 0.0 with fewer than 2 samples or no time between them.
      pub(crate) fn bytes_per_second(&self) -> f64;
      /// (total - done) / speed; None if `total` is None or the speed is 0.
      pub(crate) fn seconds_left(&self, bytes_done: u64, bytes_total: Option<u64>) -> Option<f64>;
  }
  ```

- [ ] **Step 1: Write the failing tests**

```rust
// backoff.rs
#[test] fn doubles_from_two_seconds_without_jitter() {
    for (attempt, seconds) in [(1, 2), (2, 4), (3, 8), (4, 16), (5, 32)] {
        assert_eq!(backoff_delay(attempt, secs(2), secs(60), 0.0), secs(seconds));
    }
}
#[test] fn caps_at_sixty_seconds()               // attempts 6, 40 and u32::MAX → secs(60)
#[test] fn jitter_adds_at_most_twenty_percent()  // (1, jitter 1.0) → 2.4 s; (1, 0.5) → 2.2 s; (6, 1.0) → 72 s
#[test] fn clock_jitter_is_a_fraction()          // 0.0 <= jitter_from_clock() < 1.0

// speed.rs (t0 = Instant::now(); later instants are t0 + Duration)
#[test] fn steady_rate_gives_that_speed()        // (t0,0) (t0+1s,1000) (t0+2s,2000) → 1000.0
#[test] fn samples_older_than_three_seconds_are_dropped()
    // (t0,0) (t0+1s,10_000) (t0+5s,11_000) (t0+6s,12_000) → 1000.0
#[test] fn one_sample_means_zero_speed()         // (t0,500) → 0.0
#[test] fn seconds_left_needs_a_total_and_a_speed()
    // 1000 B/s, done 2000, total Some(5000) → Some(3.0); total None → None; one sample, total Some(5000) → None
```

- [ ] **Step 2: Run them to see them fail.** Run: `cargo test -p fitgal-core backoff speed`. Expected: compile errors.
- [ ] **Step 3: Implement** both files.
- [ ] **Step 4: Run the checks.** Expected: clean.
- [ ] **Step 5: Commit**
```bash
git add crates/fitgal-core/src/download/backoff.rs crates/fitgal-core/src/download/speed.rs \
  crates/fitgal-core/src/download/mod.rs
git commit -m "feat(core): add retry backoff and rolling download speed"
```

---

### Task 4: `ReqwestFetcher`

**Review:** per-task — security (cookie scoping, URL secrecy in errors)

**Files:**
- Create: `crates/fitgal-core/src/download/fetcher.rs` (with its tests)
- Modify: `crates/fitgal-core/src/download/mod.rs` (`pub mod fetcher;` + `pub use fetcher::ReqwestFetcher;`)
- Modify: `crates/fitgal-core/Cargo.toml`: `reqwest = { version = "0.13", features = ["stream"] }` in `[dependencies]`; the `[dev-dependencies]` reqwest line stays only for `resolve_probe`'s `cookies` feature, with its comment updated to say so; add `wiremock = "0.6"` to `[dev-dependencies]`.
- Commit: `Cargo.lock`

**Interfaces:**
- Consumes: `HttpFetcher`, `FetchRequest`, `FetchResponse`, `BodyStream`, `DownloadError` (Task 1); `BrowserCookie` (`resolve`).
- Produces:
  ```rust
  pub struct ReqwestFetcher { client: reqwest::Client }
  impl ReqwestFetcher {
      /// One client: connect timeout 15 s, no cookie jar, no fixed User-Agent.
      pub fn new() -> Result<ReqwestFetcher, DownloadError>;
  }
  impl HttpFetcher for ReqwestFetcher { … }
  /// Turns a reqwest error into `Network`, URL removed (decision 9).
  pub(crate) fn network_error(error: reqwest::Error) -> DownloadError;
  /// `name=value; name=value` for the cookies that match `url`, or None if none match.
  fn cookie_header(cookies: &[BrowserCookie], url: &Url) -> Option<String>;
  /// Host: exact match, or for a domain starting with '.', the bare domain or any host ending in it.
  /// Path: equal, or a prefix that ends with '/' or is followed by '/' in the request path.
  fn cookie_matches(cookie: &BrowserCookie, host: &str, path: &str) -> bool;
  ```
- `fetch` sends `GET` with: `Range: bytes=<n>-` when `start` is `Some(n)`; `User-Agent` when non-empty; `Cookie` when `cookie_header` returns `Some`. `content_length` is the parsed `Content-Length` header (not reqwest's body size hint); `content_range`/`content_type` are the header texts; `body` is `response.bytes_stream()` with errors mapped through `network_error`, boxed and pinned.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn cookie_for_the_exact_host_is_sent()          // domain "dl.fuckingfast.co", host "dl.fuckingfast.co" → true
#[test] fn dot_domain_cookie_covers_the_domain_and_subdomains()
    // ".fuckingfast.co": "fuckingfast.co" → true, "dl.fuckingfast.co" → true, "evilfuckingfast.co" → false
#[test] fn cookie_for_another_host_is_left_out()        // "example.com" vs "dl.fuckingfast.co" → false;
                                                        // "fuckingfast.co" (no dot) vs "dl.fuckingfast.co" → false
#[test] fn cookie_path_must_be_a_path_prefix()          // "/dl": "/dl" → true, "/dl/abc" → true, "/dlx" → false, "/" → false; "/" matches "/anything"
#[test] fn cookie_header_joins_matching_cookies()       // a=1 (match), b=2 (match), c=3 (other host) → Some("a=1; b=2"); none match → None

#[tokio::test] async fn request_carries_cookie_user_agent_and_range() {
    // wiremock: GET /dl/file with header("cookie", "cf_clearance=abc"), header("user-agent", "FitGalTest/1.0"),
    // header("range", "bytes=4-") → 206, content-range "bytes 4-9/10", body "456789".
    // Request: cookies [cf_clearance=abc @ "127.0.0.1" "/", other=zzz @ "example.com" "/"], start Some(4).
    // Assert: status 206, content_range Some("bytes 4-9/10"), content_length Some(6), body collects to b"456789".
}
#[tokio::test] async fn fresh_request_sends_no_range_header()
    // start None → the received request has no "range" header (server.received_requests())
#[tokio::test] async fn network_error_text_hides_the_url() {
    // Bind std::net::TcpListener on 127.0.0.1:0, read the port, drop the listener.
    // Fetch http://127.0.0.1:<port>/dl/secret-path → Err(Network(text));
    // assert !text.contains("secret-path") and !format!("{error:?}").contains("secret-path")
}
```

- [ ] **Step 2: Run them to see them fail.** Run: `cargo test -p fitgal-core fetcher`. Expected: compile errors.
- [ ] **Step 3: Implement** `fetcher.rs` and the `Cargo.toml` changes.
- [ ] **Step 4: Run the checks.** Expected: clean.
- [ ] **Step 5: Commit**
```bash
git add crates/fitgal-core/src/download/fetcher.rs crates/fitgal-core/src/download/mod.rs \
  crates/fitgal-core/Cargo.toml Cargo.lock
git commit -m "feat(core): add ReqwestFetcher with per-request cookies and User-Agent"
```

---

### Task 5: `download_once`

**Review:** per-task — concurrency (cancellation, timeouts) and destructive file operations (truncate, rename)

**Files:**
- Create: `crates/fitgal-core/src/download/engine.rs` (with the `ProgressReporter` unit test)
- Create: `crates/fitgal-core/tests/download/main.rs` (`//!` doc, `mod support; mod once;`), `tests/download/support.rs`, `tests/download/once.rs`
- Modify: `crates/fitgal-core/src/download/mod.rs` (`mod engine;` + `pub use engine::download_once;`)
- Modify: `crates/fitgal-core/Cargo.toml`: add `tokio-util = "0.7"`; tokio features become `["fs", "io-util", "macros", "rt", "sync", "time"]`; dev tokio adds `"test-util"`; dev adds `tempfile = "3"`.
- Commit: `Cargo.lock`

**Interfaces:**
- Consumes: Task 1 types; `plan_response`, `ResponsePlan`, `agreed_total`, `check_length` (Task 2); `SpeedMeter` (Task 3); `HttpFetcher` (Task 1). Tests use `ReqwestFetcher` (Task 4).
- Produces:
  ```rust
  pub async fn download_once<F: HttpFetcher>(
      fetcher: &F, resolved: &Resolved, dest: &Destination,
      cancel: &CancellationToken, progress: &watch::Sender<Progress>,
  ) -> Result<DownloadOutcome, DownloadError>;
  /// Length of the `.part` file, 0 if it doesn't exist.
  pub(crate) async fn part_length(path: &Path) -> Result<u64, DownloadError>;
  ```
  Private (names fixed so the guide can refer to them): `const STALL_TIMEOUT: Duration = 30 s`, `const PROGRESS_INTERVAL: Duration = 250 ms`, and
  ```rust
  struct ProgressReporter<'a> { sender: &'a watch::Sender<Progress>, meter: SpeedMeter, total: Option<u64>, last_sent: Option<Instant> }
  impl ProgressReporter<'_> {
      fn new(sender: &watch::Sender<Progress>, total: Option<u64>) -> ProgressReporter<'_>;
      /// Records a sample; sends (send_replace) only if nothing was sent yet or 250 ms have passed.
      fn update(&mut self, bytes_done: u64, now: Instant);
      /// Always sends.
      fn finish(&mut self, bytes_done: u64, now: Instant);
  }
  ```
- **Flow of one attempt** (spec "One attempt", plus decisions 3–5 and 7):
  1. Final file exists and `.part` doesn't → `DestinationExists(final_path)`. `create_dir_all(folder)`.
  2. Up to two passes: `len = part_length`; build `FetchRequest` from `resolved` with `start = (len > 0).then_some(len)`; wait for `fetcher.fetch` inside `tokio::select! { biased; cancel → Ok(Cancelled { bytes_done: len }), timeout(STALL_TIMEOUT, fetch) → … }`; `plan_response(&response, len)`.
  3. `RestartFromZero` on the first pass → set the `.part` length to 0 and loop; on the second pass → `HttpStatus(response.status)`. `Fail(e)` → `Err(e)`.
  4. `Append`/`WriteFromStart`/`AlreadyComplete`: `total = agreed_total(dest.known_total, reported)?`; create the `ProgressReporter` and `update(len)` at once (so `bytes_total` reaches the channel before any body byte, decision 6).
  5. `Append`/`WriteFromStart`: open the `.part` for append (`WriteFromStart` sets its length to 0 first). Body loop: `select! { biased; cancel → stop as Cancelled, timeout(STALL_TIMEOUT, body.next()) → … }`. A timeout → `Network("no data for 30 seconds")`. `Some(Err(e))` → `e`. A chunk that would take the length past `Some(total)` → `SizeMismatch { expected: total, actual: length + chunk.len() }` without writing it. Otherwise `write_all`, add to the count, `reporter.update`.
  6. Flush the file on **every** way out of the body loop (end, error, cancel). If the flush fails on a path that is already failing, log it and return the first error.
  7. On cancel: `reporter.finish`, return `Cancelled { bytes_done }`.
  8. On end of stream (and for `AlreadyComplete`): `sync_all`, drop the file (Windows can't rename an open file), `check_length(len_on_disk, total)?`; warn if the total was `None` (C5); if the final file exists now → `DestinationExists` (decision 7); `rename(part, final)`; `reporter.finish`; `Done { path: final_path, total }`.

- [ ] **Step 1: Write the support helpers** (`tests/download/support.rs`)

```rust
pub const CONTENT: &[u8] = b"0123456789";
pub fn destination(dir: &TempDir) -> Destination        // folder dir/"game" (not yet created), filename "file.bin", known_total None
pub fn resolved_for(server: &MockServer) -> Resolved    // direct_url <server>/dl/file, no cookies, user_agent "FitGalTest/1.0"
pub fn fake_resolved() -> Resolved                      // direct_url https://dl.example.invalid/dl/file
pub fn no_range() -> impl wiremock::Match               // |request: &Request| !request.headers.contains_key("range")
/// Replies 206 "bytes 0-9/10", sends `first_chunk`, then never sends anything again.
pub struct StallingFetcher { pub first_chunk: &'static [u8] }
impl HttpFetcher for StallingFetcher { … }               // body: stream::iter([Ok(chunk)]).chain(stream::pending())
```

- [ ] **Step 2: Write the failing tests** (`tests/download/once.rs`; each test makes its own `TempDir` and `watch::channel(Progress::default())`)

```rust
#[tokio::test] async fn fresh_download_writes_verifies_and_renames()
    // mock (no_range) → 200 body CONTENT.
    // Ok(Done { path: final_path, total: 10 }); final file == CONTENT; no .part;
    // *receiver.borrow() has bytes_done 10, bytes_total Some(10)
#[tokio::test] async fn resume_sends_an_open_range_and_appends()
    // .part = "0123"; mock header("range","bytes=4-") → 206 "bytes 4-9/10" body "456789" → Done, final == CONTENT
#[tokio::test] async fn resume_ignores_a_wrong_content_range_end()
    // same, content-range "bytes 4-99999/10" → Done, final == CONTENT
#[tokio::test] async fn server_ignoring_range_restarts_from_zero()
    // .part = "XXXX"; mock → 200 body CONTENT → Done, final == CONTENT
#[tokio::test] async fn unsatisfiable_range_with_our_length_verifies_without_a_body()
    // .part = CONTENT; mock → 416 "bytes */10" → Done { total: 10 }, final == CONTENT
#[tokio::test] async fn unsatisfiable_range_with_another_total_restarts_from_zero()
    // .part = "0123456789AB"; mock header("range","bytes=12-") → 416 "bytes */10"; mock no_range → 200 CONTENT → Done, final == CONTENT
#[tokio::test] async fn body_ending_before_the_total_is_incomplete_and_keeps_the_part()
    // mock no_range → 206 "bytes 0-9/10" body "0123" → Err(Incomplete { expected: 10, actual: 4 }); .part == "0123"; no final
#[tokio::test] async fn total_different_from_the_known_total_is_size_mismatch()
    // known_total Some(10); mock → 200 body 12 bytes → Err(SizeMismatch { expected: 10, actual: 12 }); no final
#[tokio::test] async fn body_longer_than_total_is_size_mismatch()
    // mock → 206 "bytes 0-4/5" body CONTENT → Err(SizeMismatch { expected: 5, actual: 10 }); no final; .part length <= 5
#[tokio::test] async fn not_found_is_file_removed()
    // mock → 404 → Err(FileRemoved)
#[tokio::test] async fn html_body_is_unexpected_and_not_written()
    // mock → 200, content-type "text/html; charset=utf-8", body "<html>" → Err(UnexpectedBody); no .part
#[tokio::test] async fn existing_final_file_without_part_is_destination_exists()
    // final file = "old"; → Err(DestinationExists(final_path)); final still "old"; server received 0 requests
#[tokio::test] async fn wrong_start_twice_fails_after_one_restart()
    // .part = "0123"; mock → always 206 "bytes 7-9/10" → Err(HttpStatus(206)); exactly 2 requests; the 2nd has no range header
#[tokio::test] async fn cancel_during_the_body_returns_cancelled_within_one_second_and_keeps_the_part()
    // StallingFetcher { first_chunk: b"0123" }; a spawned task cancels after 200 ms;
    // timeout(1 s, download_once(..)) → Ok(Ok(Cancelled { bytes_done: 4 })); .part == "0123"
#[tokio::test(start_paused = true)] async fn stalled_body_is_a_network_error()
    // StallingFetcher { first_chunk: b"0123" }, never cancelled → Err(Network(_)); .part == "0123"
```
Plus, in `engine.rs`:
```rust
#[test] fn progress_reporter_sends_at_most_every_250_ms() {
    // t0: update(1) → borrow().bytes_done == 1; t0+100ms: update(2) → still 1;
    // t0+250ms: update(3) → 3; t0+300ms: finish(4) → 4
}
```

- [ ] **Step 3: Run them to see them fail.** Run: `cargo test -p fitgal-core --test download` and `cargo test -p fitgal-core engine`. Expected: compile errors.
- [ ] **Step 4: Implement** `engine.rs` and the `Cargo.toml` changes. Keep each private function under about 40 lines.
- [ ] **Step 5: Run the checks.** Expected: clean.
- [ ] **Step 6: Commit**
```bash
git add crates/fitgal-core/src/download/engine.rs crates/fitgal-core/src/download/mod.rs \
  crates/fitgal-core/tests/download/main.rs crates/fitgal-core/tests/download/support.rs \
  crates/fitgal-core/tests/download/once.rs crates/fitgal-core/Cargo.toml Cargo.lock
git commit -m "feat(core): add download_once with resume, verification and cancellation"
```

---

### Task 6: `download_file` and `RetryPolicy`

**Review:** per-task — concurrency (cancellation during resolve and backoff, retry limits)

**Files:**
- Create: `crates/fitgal-core/src/download/retry.rs`, `crates/fitgal-core/tests/download/retry.rs`
- Modify: `crates/fitgal-core/src/download/mod.rs` (`mod retry;` + `pub use retry::{RetryPolicy, download_file};`), `tests/download/main.rs` (`mod retry;`), `tests/download/support.rs` (fake resolver)

**Interfaces:**
- Consumes: `download_once`, `part_length` (Task 5); `backoff_delay`, `jitter_from_clock` (Task 3); `DownloadError::is_retryable` (Task 1); `LinkResolver`, `ParsedLink`.
- Produces:
  ```rust
  #[derive(Debug, Clone)]
  pub struct RetryPolicy { pub max_attempts: u32, pub base: Duration, pub cap: Duration }
  impl Default for RetryPolicy { /* 5, 2 s, 60 s */ }
  pub async fn download_file<R: LinkResolver, F: HttpFetcher>(
      resolver: &mut R, fetcher: &F, link: &ParsedLink, dest: &Destination,
      policy: &RetryPolicy, cancel: &CancellationToken, progress: &watch::Sender<Progress>,
  ) -> Result<DownloadOutcome, DownloadError>;
  ```
- **Loop:** clone `dest` into a local `Destination`. Each attempt: `select! { biased; cancel → Cancelled { bytes_done: part_length }, resolver.resolve(link) → …? }` (the `?` uses `From<ResolveError>`), then `download_once` with the fresh `Resolved`. `Ok` → return it. A non-retryable error → return it unchanged. A retryable one → `failures += 1`; if `failures >= policy.max_attempts` → `RetriesExhausted { attempts: failures, last: Box::new(error) }`; else fill `known_total` from `progress.borrow().bytes_total` if still `None` (decision 6), log `warn!` with the error's `Display` and the delay, and wait `backoff_delay(failures, base, cap, jitter_from_clock())` inside `select! { biased; cancel → Cancelled { bytes_done: part_length }, sleep(delay) → () }`.

- [ ] **Step 1: Add the fake resolver** to `support.rs`

```rust
/// A LinkResolver for tests. Counts calls; returns scripted errors first, then a Resolved for the mock server.
pub struct FakeResolver { pub calls: u32, … }
impl FakeResolver {
    pub fn pointing_at(server: &MockServer) -> FakeResolver;
    pub fn failing_first_with(error: ResolveError, server: &MockServer) -> FakeResolver;
    /// Never answers, like a resolver waiting for a Cloudflare click.
    pub fn hanging() -> FakeResolver;
}
pub fn tiny_policy() -> RetryPolicy  // max_attempts 5, base 1 ms, cap 10 ms
pub fn link() -> ParsedLink          // parse_link("https://fuckingfast.co/abc123#file.bin")
```

- [ ] **Step 2: Write the failing tests** (`tests/download/retry.rs`)

```rust
#[tokio::test] async fn early_end_resumes_on_the_next_attempt()
    // no_range → 206 "bytes 0-9/10" body "0123" (up_to_n_times 1); header("range","bytes=4-") → 206 "bytes 4-9/10" "456789"
    // → Done, final == CONTENT, resolver.calls == 2
#[tokio::test] async fn total_changing_between_attempts_is_size_mismatch()
    // no_range → 206 "bytes 0-9/10" "0123" (once); range bytes=4- → 206 "bytes 4-19/20" with 16 bytes
    // → Err(SizeMismatch { expected: 10, actual: 20 }), resolver.calls == 2
#[tokio::test] async fn not_found_is_file_removed_without_retry()
    // 404 → Err(FileRemoved), resolver.calls == 1
#[tokio::test] async fn removed_link_at_resolve_is_file_removed_without_download()
    // failing_first_with(GoRejected { status: 404, body: "Not Found" }) → Err(FileRemoved); calls == 1; server got 0 requests
#[tokio::test] async fn missing_browser_is_not_retried()
    // failing_first_with(BrowserNotFound) → Err(ResolverUnavailable(_)); calls == 1
#[tokio::test] async fn two_server_errors_then_success_after_two_backoffs()
    // 503 (priority 1, up_to_n_times 2), then 200 CONTENT → Done; calls == 3
#[tokio::test] async fn retries_stop_after_max_attempts()
    // always 503 → Err(RetriesExhausted { attempts: 5, last }) with *last == HttpStatus(503); calls == 5
#[tokio::test] async fn cancel_during_backoff_returns_cancelled()
    // always 503; policy base 10 s, cap 60 s; cancel after 200 ms;
    // timeout(1 s, download_file(..)) → Ok(Ok(Cancelled { bytes_done: 0 }))
#[tokio::test] async fn cancel_while_resolving_returns_cancelled()
    // FakeResolver::hanging(); cancel after 200 ms; timeout(1 s, ..) → Ok(Ok(Cancelled { bytes_done: 0 }))
```

- [ ] **Step 3: Run them to see them fail.** Run: `cargo test -p fitgal-core --test download retry`. Expected: compile errors.
- [ ] **Step 4: Implement** `retry.rs`.
- [ ] **Step 5: Run the checks.** Expected: clean.
- [ ] **Step 6: Commit**
```bash
git add crates/fitgal-core/src/download/retry.rs crates/fitgal-core/src/download/mod.rs \
  crates/fitgal-core/tests/download/main.rs crates/fitgal-core/tests/download/support.rs \
  crates/fitgal-core/tests/download/retry.rs
git commit -m "feat(core): add download_file with re-resolve and backoff"
```

---

### Task 7: `examples/fetch.rs`

**Files:**
- Create: `crates/fitgal-core/examples/fetch.rs`
- Modify: `crates/fitgal-core/Cargo.toml` (dev tokio adds `"signal"`)
- Commit: `Cargo.lock`

**Interfaces:**
- Consumes: `parse_link`, `ChromeOptions`, `ChromeResolver`, `ReqwestFetcher`, `download_file`, `RetryPolicy`, `Destination`, `Progress`, `DownloadOutcome`.
- Functions (all in the example):
  ```rust
  struct Args { link: String, dir: PathBuf, show: bool }
  fn parse_args() -> Option<Args>                          // <link> [--dir <folder>] [--show]; dir defaults to current_dir()
  fn listen_for_ctrl_c(cancel: CancellationToken)          // tokio::spawn: ctrl_c().await is Ok → cancel.cancel()
  async fn print_progress(mut receiver: watch::Receiver<Progress>)
      // while receiver.changed().await.is_ok(): print at most once a second; returns when the sender is dropped
  fn progress_line(progress: &Progress) -> String
      // "  42.0%   2.9 / 6.8 MiB   0.31 MiB/s   12s left"; unknown total → "?", unknown time → "--"
  fn format_seconds(seconds: f64) -> String                // "1h02m03s", "4m05s", "12s"
  ```
- `main`: tracing subscriber like `resolve_probe`; parse the link (`parse_link` error → print it, exit 2); launch `ChromeResolver` (`show_window = --show`); `ReqwestFetcher::new()`; `Destination { folder: dir, filename: link.filename(), known_total: None }`; start the Ctrl-C listener **before** resolving; `watch::channel(Progress::default())`; spawn `print_progress`; `download_file(.., &RetryPolicy::default(), ..)`; drop the sender and await the printer; `resolver.close()` (log a failure); then print `done: <path> (<total> bytes)`, or `paused at <n> bytes; run again to resume`, or `failed: <error>` and exit 1. Never print the direct URL or cookie values.

- [ ] **Step 1: Implement** `fetch.rs` and the `signal` feature.
- [ ] **Step 2: Build and check.** Run: `cargo build -p fitgal-core --example fetch` then the full check command. Expected: clean.
- [ ] **Step 3: Smoke the argument handling.** Run: `cargo run -p fitgal-core --example fetch` and `cargo run -p fitgal-core --example fetch -- https://example.com/x#a`. Expected: usage text with exit 2; then a `WrongHost` message with exit 2. Neither starts a browser.
- [ ] **Step 4: Commit**
```bash
git add crates/fitgal-core/examples/fetch.rs crates/fitgal-core/Cargo.toml Cargo.lock
git commit -m "feat(core): add fetch example for an end-to-end download"
```

---

### Task 8: Live end-to-end run (no commit)

- [ ] **Step 1:** Ask the owner for one real multi-MB `fuckingfast.co` link in chat. Never write it to a file in the repo.
- [ ] **Step 2: Full run.** `cargo build -p fitgal-core --example fetch`, then `target/debug/examples/fetch '<link>' --dir /tmp/fitgal-fetch`. Expected: progress lines about once a second, then `done: …`; the file's size equals the reported total; no `.part` remains.
- [ ] **Step 3: Pause and resume.** Delete the finished file. Start the run in its own process group (`setsid`) and send `SIGINT` to the whole group after about 40 % (as a terminal's Ctrl-C would, browser included). Expected: `paused at N bytes; run again to resume`, exit 0, and a `.part` of N bytes. Run again: the first request sends `Range: bytes=N-` (visible with `RUST_LOG=fitgal_core=debug`), and the run ends in `done:` with the right size.
- [ ] **Step 4:** Record the speed, the sizes and the pause/resume behaviour for the guide's experiment results (Task 9).

---

### Task 9: Guide update (`guide.html`, never committed)

Follows the guide rules in `CLAUDE.md`:
- **§1:** the "Link → file" sequence diagram and the file-states diagram lose their *planned* tag where built; add a `sequenceDiagram` of `download_file` → `resolve` → `download_once` → `fetch` → body loop, and a `stateDiagram-v2` of one attempt's plans (`Append`, `WriteFromStart`, `AlreadyComplete`, `RestartFromZero`, `Fail`).
- **§2:** add every new file and folder (`src/download/*`, `tests/download/*`, `examples/fetch.rs`, the plan).
- **§3:** add `examples/fetch.rs` `main` as the **second entry point**, with its own call tree (Mermaid flowchart) and breadcrumbs (`main → download_file → download_once → plan_response`, …). Step into every new function line by line in execution order: `parse_args`, `listen_for_ctrl_c`, `ReqwestFetcher::new`, `print_progress`, `download_file`, `resolve` (link back to the first walkthrough), `download_once`, `part_length`, `fetch`, `cookie_header`/`cookie_matches`, `plan_response`, `parse_content_range`, `agreed_total`, `ProgressReporter`, `SpeedMeter`, the body loop, `check_length`, `backoff_delay`, `jitter_from_clock`, `network_error`, `DownloadError` and its `From<ResolveError>`. Teach at first encounter, fully: `tokio::select!` (and `biased`), `watch` channels, streams and `StreamExt::next`, `Pin` and `Box<dyn Trait>` (boxed streams), `CancellationToken`, generic functions with trait bounds (`<F: HttpFetcher>`) versus `impl Trait`, `tokio::time::timeout`, `VecDeque`, a hand-written `From` impl, and `Box` inside an enum (why `RetriesExhausted` needs it). Tests, `Cargo.toml` and the paused-clock stall test go in the "off the main path" part.
- **§4 Crates:** reqwest (now a normal dependency, `stream`), tokio-util, bytes, the new tokio features, wiremock, tempfile; each with why and the alternatives.
- **§5:** the "Downloading & resume" and "Retry & parallelism" rows get our built approach next to the reference's; add the Task 8 live results.
- **§6 Decision log:** decisions 1–12 above and the spec's calls (watch over mpsc, never overwrite, no total timeout, SystemTime jitter, 429 retryable, cookies still sent).
- **§7 Changelog:** one line each for the branching model (`feature/<topic>` from `develop`), the download-engine spec, this plan, and the engine itself, linking the touched sections.
