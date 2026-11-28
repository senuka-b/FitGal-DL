# Spec: download engine

Status: draft · Date: 2026-11-21 · Requirements: §3 (Ranges, Downloading), §4 (File states, failure reasons), FR-12–FR-20, §15 C1/C3/C5 · Follows: E1 resolver spike

## Purpose

Build the second half of "link → file": take a resolved direct URL and turn it into a complete, verified file on disk. The download must resume after a pause, a crash or a lost connection, retry with backoff, cancel within a second, and report progress. It goes in `fitgal-core` with no UI. The queue, persistence and Tauri come in later specs and will call this engine.

A small CLI example drives a real link end to end (resolve, then download), so the owner can watch the whole link-to-file path work before any UI exists.

## What E1 already settled (inputs to this design)

- A plain `reqwest` request gets `206` from the direct URL with **no cookies and no User-Agent**. The engine still sends the resolver's cookies and User-Agent (FR-14, C3 step 1), because that is the safer default and costs nothing.
- Direct URLs stayed valid for at least 15 minutes and can be reused and resumed. They are still resolved just in time and never stored (FR-12).
- **The host's `Content-Range` end is wrong.** `Range: bytes=a-b` returns exactly `b - a + 1` bytes with a correct `Content-Length`, but the header says `bytes a-<last>/<total>`. Trust only the **start** and the **total** in `Content-Range`. The engine always asks for an open range (`bytes=<len>-`) and counts the bytes it writes.
- An unknown or removed id gives `/go` status `404` (`ResolveError::GoRejected { status: 404, .. }`).
- One connection gave about 0.3 MiB/s. Multi-connection downloads are E4 and **not** part of this spec.

## Goals

1. Download one file to `<folder>/<filename>.part`, then verify its size and rename it to `<folder>/<filename>` (FR-16, FR-17).
2. Resume from the `.part` length with the Range rules below, across restarts of the program.
3. Retry network, timeout and 5xx errors automatically, re-resolving the link each time, with the FR-18 backoff. Never retry `FileRemoved`.
4. Pause or cancel through a `CancellationToken` within 1 second, keeping the `.part` file (FR-19).
5. Report progress (bytes done, total, speed, time left) at most 4 times a second (FR-20).
6. Hide the HTTP client behind an `HttpFetcher` trait, so E2 (`wreq`) or E5 (the browser downloads the file) can be swapped in later (FR-14).
7. Have a `wiremock` test for every edge case in NFR-6, plus unit tests for every pure decision.

## Non-goals

- The queue, `max_concurrent` slots, the file state machine as stored data, and persistence (the next specs).
- Several connections per file (E4).
- `wreq` (E2 not triggered) and browser downloads (E5).
- Checksums or archive tests (Phase 2 extraction surfaces corruption).
- FR-10 step 3 (the Cloudflare cookie reset). That belongs to the resolver spec.

## Anti-goals (a failure even if it "works")

- A `Done` file whose size does not equal the server's total (NFR-2).
- A direct URL or cookie value printed in a log, an error message or a `Debug` output.
- A retry loop with no backoff or no limit.
- Shared `Mutex` state. The engine is a plain `async fn` that owns what it touches.

## Module layout (in `crates/fitgal-core`)

```
src/download/mod.rs       # the module doc, HttpFetcher trait, public types, re-exports
src/download/fetcher.rs   # ReqwestFetcher: the reqwest implementation of HttpFetcher
src/download/range.rs     # pure: parse Content-Range, decide what a response means
src/download/engine.rs    # download_once: one attempt, from .part length to verified file
src/download/retry.rs     # download_file: resolve + download_once + backoff loop
src/download/backoff.rs   # pure: delay for attempt N with jitter
src/download/speed.rs     # pure: 3-second rolling speed and time left
src/error.rs              # + DownloadError
examples/fetch.rs         # end-to-end CLI: resolve a real link, download it
```

`lib.rs` gains `pub mod download;` and re-exports `DownloadError`.

## Interfaces

These shapes are decided. The builder may add private helpers and fields, but not change these meanings.

```rust
/// What a download needs from the resolver: where to fetch, and as whom.
pub struct FetchRequest<'a> {
    pub url: &'a Url,
    pub cookies: &'a [BrowserCookie],
    pub user_agent: &'a str,
    /// `None` = whole file; `Some(n)` = send `Range: bytes=n-`.
    pub start: Option<u64>,
}

/// The status line and headers that matter, plus a byte stream for the body.
pub struct FetchResponse {
    pub status: u16,
    pub content_length: Option<u64>,
    pub content_range: Option<String>,
    pub content_type: Option<String>,
    pub body: BodyStream, // a boxed Stream<Item = Result<Bytes, DownloadError>> + Send
}

pub trait HttpFetcher {
    fn fetch(&self, request: FetchRequest<'_>)
        -> impl Future<Output = Result<FetchResponse, DownloadError>> + Send;
}

/// Where a file goes and what we already know about it.
pub struct Destination {
    pub folder: PathBuf,
    pub filename: String,       // already sanitized by links.rs
    pub known_total: Option<u64>, // from an earlier attempt (C5 agreement)
}

/// One progress report.
pub struct Progress {
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    pub bytes_per_second: f64,
    pub seconds_left: Option<f64>,
}

pub enum DownloadOutcome {
    /// Verified and renamed. `total` is the verified size.
    Done { path: PathBuf, total: u64 },
    /// The token was cancelled. The `.part` file is kept; the caller decides
    /// whether this was a pause or a remove (and deletes files if asked).
    Cancelled { bytes_done: u64 },
}

/// One attempt: resolved URL in, verified file (or error) out. No retries.
pub async fn download_once<F: HttpFetcher>(
    fetcher: &F, resolved: &Resolved, dest: &Destination,
    cancel: &CancellationToken, progress: &watch::Sender<Progress>,
) -> Result<DownloadOutcome, DownloadError>;

/// The full FR-18 loop: resolve, download_once, back off, re-resolve, ...
pub async fn download_file<R: LinkResolver, F: HttpFetcher>(
    resolver: &mut R, fetcher: &F, link: &ParsedLink, dest: &Destination,
    policy: &RetryPolicy, cancel: &CancellationToken, progress: &watch::Sender<Progress>,
) -> Result<DownloadOutcome, DownloadError>;
```

- Progress uses `tokio::sync::watch` (the receiver always sees the latest value, and slow readers never build a backlog), sent at most every 250 ms plus once at the end.
- `RetryPolicy { max_attempts: u32 /* 5 */, base: Duration /* 2 s */, cap: Duration /* 60 s */ }` with `Default`.
- The engine is generic over the traits (not `dyn`), matching `LinkResolver`.

### `DownloadError` (in `error.rs`, `thiserror`)

The variants map onto the requirements' failure reasons (§4):

| Variant | Meaning | Retried by `download_file`? |
|---|---|---|
| `FileRemoved` | `/go` gave 404 or 410 (from `ResolveError::GoRejected`), or the direct URL gave 404/410 | no |
| `ResolverUnavailable(ResolveError)` | `BrowserNotFound` / `NoAppDataDir` / `BadConfig` | no |
| `Resolve(ResolveError)` | any other resolver failure | yes |
| `HttpStatus(u16)` | a direct-URL status the engine can't use; 5xx and 429 are retried, 4xx are not | 5xx/429 only |
| `Network(String)` | connect, timeout, reset, mid-stream disconnect. The text comes from `reqwest::Error::without_url()`, so it never holds the URL | yes |
| `SizeMismatch { expected: u64, actual: u64 }` | the file ran past the total, or two totals disagree (C5) | no (the user retries) |
| `Incomplete { expected: u64, actual: u64 }` | the body ended before the total: a dropped connection. The `.part` file is kept, so the next attempt resumes | yes |
| `UnexpectedBody` | an HTML body where a file was expected (a challenge page) | yes |
| `DestinationExists(PathBuf)` | the final file already exists (any `.part` is kept) | no |
| `Io(std::io::Error)` | disk errors | no |
| `RetriesExhausted { attempts: u32, last: Box<DownloadError> }` | the loop gave up | n/a |

`Debug`/`Display` must never contain the direct URL, a cookie value or a body longer than the existing 300-character `GoRejected` excerpt.

## Behaviour

### One attempt (`download_once`)

1. If `<filename>` exists, return `DestinationExists` before any request, and leave any `.part` file alone. Never overwrite a finished file.
2. `len` = length of `.part` (0 if it doesn't exist). Create the folder if needed.
3. Send the request with `start = None` if `len == 0`, else `Some(len)`.
4. Decide from the response (a pure function in `range.rs`, unit-tested):

| Response | Action |
|---|---|
| `206`, `Content-Range` start == `len` | append to `.part` |
| `206`, start != `len` | truncate `.part` to 0 and retry this attempt once from 0 with no Range |
| `200` (with or without our Range) | truncate `.part` to 0, write from the start |
| `416`, `Content-Range: bytes */N`, N == `len` | skip the body, go to verification |
| `416`, N != `len` (or no N) | truncate `.part` to 0 and retry this attempt once from 0 |
| `404` / `410` | `FileRemoved` |
| other 4xx | `HttpStatus(code)` |
| 5xx / 429 | `HttpStatus(code)` (retryable) |
| `Content-Type: text/html` on a 200/206 | `UnexpectedBody` (don't write it) |

5. **Total.** Take it from the `/N` of `Content-Range`, else from `Content-Length` on a 200. Never from the range end. The effective total is the total this response reports, else `known_total`. If both are present and differ, return `SizeMismatch { expected: known, actual: reported }`. If the server gives no total at all, finish on a clean end of stream and log a warning (C5).
6. **Writing.** Stream chunks into the `.part` file (opened for append), counting bytes. Stop on end of stream. If a write would push the length past a known total, stop and return `SizeMismatch`.
7. **Cancellation.** Between chunks, and while waiting for the next chunk or for headers, use `tokio::select!` on the token. On cancel: flush, return `Cancelled { bytes_done }` within 1 second. Nothing is deleted.
8. **Verification.** Flush and `sync_all` the `.part` file. If its length equals the total, rename it to the final name (on the same filesystem, so the rename is atomic) and return `Done`. If it is shorter, return `Incomplete` (retryable); if it is longer, return `SizeMismatch`. Either way the `.part` file is kept.
9. **Timeouts.** Connect timeout 15 s. A stall longer than 30 s, while waiting for the response headers or for the next chunk, is a `Network` error. No total-request timeout: big parts take a long time on a slow host.

### The retry loop (`download_file`)

- Each attempt: `resolver.resolve(link)` (just in time, FR-12), then `download_once` with the fresh `Resolved`.
- On a retryable error: increment `attempts`, wait `backoff_delay(attempts)` (with `select!` on the token, so a pause during the wait also returns `Cancelled`), then try again with a fresh resolution.
- On a non-retryable error: return it as it is.
- `max_attempts` counts every attempt, the first included. After `max_attempts` failed attempts: `RetriesExhausted`. With the default 5, the waits are 2, 4, 8 and 16 s.
- `backoff_delay(n)` = `min(base * 2^(n-1), cap)` plus up to 20 % jitter. The jitter fraction is a parameter of the pure function, so tests are deterministic. The live caller derives it from the low bits of `SystemTime::now()` nanoseconds. This is "a few lines of std", so no `rand` crate.
- A resume needs no state from the previous attempt except `known_total` (the `.part` length is the resume point), so the loop passes the total it learned forward in its `Destination`.

### Speed (`speed.rs`)

A small struct that keeps the samples from the last 3 seconds (`(Instant, bytes_done)`) and gives `bytes_per_second` and `seconds_left` (`None` while the total is unknown or the speed is 0). It is a pure struct with tests that pass `Instant`s in.

## The `ReqwestFetcher`

- One `reqwest::Client`, built once (rustls, `stream` feature, connect timeout). It has **no cookie jar and no fixed User-Agent**: the cookies go in a `Cookie` header and the User-Agent in a `User-Agent` header per request, both built from the `FetchRequest`. Cookies are matched to the URL host the way a browser would (exact host, or a parent domain when the cookie's domain starts with `.`), and path-prefix matched.
- `reqwest` moves from `[dev-dependencies]` to `[dependencies]` with the `stream` feature.
- Every `reqwest::Error` becomes `DownloadError::Network(error.without_url().to_string())`.

## The CLI example (`examples/fetch.rs`)

```
cargo run -p fitgal-core --example fetch -- <link> [--dir <folder>] [--show]
```

- Parses the link with `parse_link` and launches `ChromeResolver`.
- `--dir` is the target folder (default: the current directory). `--show` keeps the browser window visible.
- Calls `download_file` and prints a progress line from the `watch` receiver about once a second: percent, MiB done / total, MiB/s, time left.
- Ctrl-C (`tokio::signal::ctrl_c`) cancels the token: the run prints "paused at N bytes; run again to resume" and exits cleanly, closing the browser. Running it again resumes from the `.part` file.
- It prints the outcome and never prints the direct URL or cookie values.

New dev-only needs: `tokio` `signal` feature.

## Crates added (each justified in the guide)

- `reqwest` (moves to normal deps, plus `stream`), `tokio-util` (`CancellationToken`), `bytes` (the chunk type the stream yields), and `tokio` features `fs`, `io-util`, `sync`.
- Dev only: `wiremock`, `tempfile` (each test gets its own folder).

## Tests

Unit (pure):
- `range.rs`: parse `bytes a-b/N`, `bytes */N`, `bytes a-b/*`, garbage. Plus every row of the response table, including "206 whose range end runs past the request" (the E1 quirk) being accepted.
- `backoff.rs`: 2, 4, 8, 16, 32 s with zero jitter. The cap at 60 s. Jitter stays within 20 %.
- `speed.rs`: a steady rate, samples older than 3 s dropped, `seconds_left` `None` without a total or at speed 0.
- `ReqwestFetcher` cookie matching: exact host, a dot-domain parent, a wrong host left out, path prefix.

`wiremock` (each test in its own `tempfile` folder; names describe behaviour):
- a fresh download gets 200 with `Content-Length`, verifies and renames;
- resume: an existing `.part` of N bytes sends `Range: bytes=N-`, gets 206, appends, and ends with the right content;
- resume where the server's `Content-Range` end is wrong (E1 quirk) still verifies by byte count;
- a server that ignores Range (200 on a resume) truncates and ends correct;
- 416 with a matching total verifies without a body;
- 416 with a different total restarts from 0;
- a mid-stream disconnect (the body ends early) gives `Incomplete` from `download_once` and resumes in `download_file`'s next attempt;
- a total that changes between attempts gives `SizeMismatch`;
- 404 gives `FileRemoved` and no retry;
- 503 twice then 200 succeeds after two backoffs (use a tiny `RetryPolicy` base in tests);
- an HTML body gives `UnexpectedBody`;
- cancel during the body returns `Cancelled` within 1 s and keeps the `.part` (uses a fake `HttpFetcher` that sends one chunk and then never ends, because `wiremock` can't pause in the middle of a body);
- a stalled body gives `Network` after 30 s (the same fake fetcher, on tokio's paused clock, so it takes no real 30 s);
- cancel during a backoff wait returns `Cancelled`;
- an existing final file with no `.part` gives `DestinationExists`;
- the request carries the cookie header and User-Agent.

`download_file` tests use a fake `LinkResolver` (in the test module) that returns a `Resolved` pointing at the `wiremock` server, or a scripted `ResolveError`, and counts its calls (to prove re-resolution per retry).

## Done when

1. Every test above passes. `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test -p fitgal-core` are clean.
2. `examples/fetch.rs` downloads a real multi-MB link to a verified file. Ctrl-C mid-way and re-running it resumes from the `.part` and finishes with the right size. The owner provides the link in chat, and it is never committed.
3. `guide.html` is updated under the guide rules in `CLAUDE.md`. That means the §3 execution-flow walkthrough gains the `fetch` example's `main` as a second entry point and steps into every new function line by line. New Rust concepts are taught at first encounter, for example `select!`, `watch`, streams, `Box<dyn …>`/boxed streams, `Pin`, cancellation tokens, generic functions with trait bounds and `impl Trait` arguments. Crates, the decision log and the changelog are updated too.
4. Requirements are updated if anything here changes them (expected: none, except FR-16's 206 row now saying "start matches; the end is ignored").

## Calls made by the spec author (owner can override)

- Progress goes over `watch`, not `mpsc`: the UI only needs the latest value.
- A finished file is never overwritten (`DestinationExists`). The queue decides what "redownload" deletes.
- There is no total-request timeout, only connect (15 s) and stall (30 s) timeouts.
- Jitter comes from `SystemTime`, not the `rand` crate.
- 429 is treated as retryable, like 5xx.
- Cookies and User-Agent are still sent even though E1 showed they aren't needed.
