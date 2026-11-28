# Spec E1 — Resolver spike

Status: draft · Date: 2026-11-21 · Requirements: §3, §5.2, §10 (E1), §15 (C3, C4, C7)

## Purpose

Prove the riskiest part of FitGal-DL before building anything around it. Turn one `fuckingfast.co` link into a working direct download, using Rust that drives a real Chromium browser. Answer the open questions in requirements §10/E1, using measurements instead of assumptions.

## Questions this spike must answer

| # | Question | How it is measured |
|---|---|---|
| Q1 | Does `POST /f/<id>/go` with the Turnstile token return `200` + `Hx-Redirect`? | The probe prints the status and header |
| Q2 | Does the invisible check pass without a click on a fresh profile? Does it still pass on a reused profile after a restart? | Run twice, then restart and run again; record whether a click was needed each time |
| Q3 | Is the direct URL usable **without** cookies? With cookies only? Does it need cookies **and** the browser's User-Agent? | Three `reqwest` `HEAD`/`Range: bytes=0-0` requests, one per variant |
| Q4 | Does a plain `reqwest` request (rustls) get blocked where the browser is not? This is the E2 trigger. | Compare the status codes from Q3 |
| Q5 | How long does a direct URL stay valid? | Re-request it at +1, +5, +15, +60 minutes |
| Q6 | Is the direct URL single-use? Can a download be resumed from the same URL? | Two `Range` requests on the same URL |
| Q7 | What does a removed or invalid file look like (page, `/go` status, body)? | Probe one known-dead link |
| Q8 | Do off-screen placement and raising the window work on CachyOS (Wayland)? | Observe the window; record the result |

## Code shape (decided here, kept afterwards)

Turn the repo into a **Cargo workspace** with one library crate that has no Tauri dependency:

```
Cargo.toml                 # [workspace] members = ["crates/fitgal-core"]  (src-tauri joins later)
crates/fitgal-core/
  Cargo.toml
  src/lib.rs               # //! crate docs; pub mod links; pub mod resolve;
  src/links.rs             # parse_link(&str) -> Result<ParsedLink, LinkError>   (FR-2, FR-3)
  src/resolve/mod.rs       # trait LinkResolver; struct Resolved { url, cookies, user_agent }
  src/resolve/chrome.rs    # ChromeResolver: discovery (FR-7), profile (FR-8), flow (FR-10)
  src/error.rs             # LinkError, ResolveError (thiserror)
  examples/resolve_probe.rs  # the spike CLI; prints a report for Q1–Q8
```

Why a separate core crate (builder call): the download engine can then be tested and run without a GUI. Tauri becomes a thin shell over it, and E1 doesn't have to wait for the UI scaffold.

- **Kept after the spike:** `links.rs`, with full unit tests, and the `LinkResolver` trait. `ChromeResolver` is kept only if it works, and gets cleaned up in the resolver spec.
- **Throwaway:** `resolve_probe.rs`, the measurement CLI. It stays as an example only if it's still useful for debugging.

### `ChromeResolver` behaviour in the spike
- **Find the browser.** Use the `FITGAL_BROWSER` env var if set (warn and keep searching if it isn't a file). Otherwise search PATH for `chromium`, `chromium-browser`, `google-chrome`, `google-chrome-stable`, `brave`, `brave-browser`, `microsoft-edge`, `microsoft-edge-stable`. On Windows, check the standard Chrome/Edge install paths.
- **Launch** with:
  - a persistent profile at `<app-data>/FitGal-DL/browser-profile`
  - the window headful, not minimized
  - `--window-position=-2400,-2400`, or a visible window when the probe's `--show` flag is set
  - `--disable-blink-features=AutomationControlled`, so `navigator.webdriver` stays `false` (E1 showed that `true` makes Cloudflare refuse `/go`)
- **Resolve a link:**
  1. Navigate to the link.
  2. Poll every 500 ms for up to 15 s while the page still shows a Turnstile widget or a Cloudflare challenge (navigation status 403/503) and has no token. A page with neither is ready at once.
  3. If it is still not ready, print "click needed", raise the window, and wait until a token appears, or the challenge page is replaced by the download page, or Ctrl-C.
- Run the `/go` POST in the page through `fetch`. Pass `file_id`, `link` and `token` as **function arguments**, using CDP `Runtime.callFunctionOn` / chromiumoxide `evaluate_function` with JSON-serialized args, never by building the script as a string.
- Read cookies with CDP `Storage.getCookies` (chromiumoxide `Browser::get_cookies`; `Network.getAllCookies` is deprecated), and the User-Agent with `navigator.userAgent`.
- Write the browser's PID to `<app-data>/FitGal-DL/browser.pid` (C7). The spike only logs it; killing a stale browser comes later.

## Probe CLI

```
cargo run -p fitgal-core --example resolve_probe -- <link> [--show] [--expiry]
```

The probe prints a report: browser path, whether a click was needed, `/go` status, the direct URL host (with the query string redacted), the cookie names (not their values), and Q3/Q4/Q6 status codes. `--expiry` keeps running and checks Q5 at the listed intervals. The results are copied by hand into the guide (§6 Experiments) and the decision log.

## Tests
- `links.rs` unit tests cover:
  - valid `.co` and `www.` links
  - rejected `.com` and other hosts
  - trailing slash and query strings
  - a missing fragment
  - percent-decoded filenames
  - Windows-illegal characters
  - `- ` bullet prefixes
- The resolver isn't unit-tested in this spike. The probe report is its evidence.

## Done when
1. The probe resolves a real link and downloads its first 1 MiB via `reqwest`, with output that answers Q1–Q4 and Q6–Q8.
2. Q5 has at least the +1/+5/+15 minute data points.
3. `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test -p fitgal-core` pass.
4. The guide documents every item in `fitgal-core`, the spike's results, and the reasons behind any decision that changed.

## Inputs needed from the owner
- One **live** `fuckingfast.co` link. A small file is ideal; any FitGirl part works.
- Optionally, one **dead or removed** link, for Q7.
