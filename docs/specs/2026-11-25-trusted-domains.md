# Trusted domains only (FR-2a)

**Status:** draft for owner approval, 2026-11-25. **Requirement:** `docs/requirements/2026-11-21-fitgal-dl-requirements.md` FR-2a.

## Intent

The app must never send a request to a domain the owner has not approved. A paste, a host answer or a download redirect must not be able to make the app fetch from somewhere else. Today only pasted links are checked. The direct URL from `/go` and the redirects that reqwest follows are not checked at all.

## Goals

- One fixed list of trusted hosts, in code, in one module.
- The list is checked everywhere **our code** takes in a URL:
  1. pasted and imported links;
  2. the direct URL built from the `/go` answer (`Hx-Redirect`);
  3. every HTTP redirect the download follows.
- A URL that fails the check is never requested.
- The failure is visible. A link shows a rejected row in the paste/import list that names the host. A direct URL or redirect gives a **non-retryable** file error, `failed · untrusted domain`.
- Each rejection is logged with the host only, never the path (requirements §3).

## Non-goals

- **Requests the resolver browser makes by itself** (Cloudflare challenge scripts, page assets). Owner decision 2026-11-25: FR-2a covers only URLs our code requests. The browser only navigates to a link that has already passed the check.
- Page import hosts (`fitgirl-repacks.site`, `paste.fitgirl-repacks.site`). They are added together with B2, not before. No unused code now.
- A user-editable list.

## Anti-goals

- No suffix or substring matching. `fuckingfast.co.evil.com`, `evilfuckingfast.co` and `fuckingfast.com` all fail.
- No URL path in any error message or log line.
- No retry loop on an untrusted URL. It fails once and stops.

## The rule

A URL is trusted when **all** of these hold:

- the scheme is `https`;
- the host, as parsed by the `url` crate (lowercased; IDNA turned into punycode), is **exactly** one of:
  - `fuckingfast.co`
  - `www.fuckingfast.co`
  - `dl.fuckingfast.co`

An IP address or a URL with no host fails. The port is not checked. `url` drops `:443`, and the rule never needs a custom port.

Pasted links must also be a **page** host (`fuckingfast.co` or `www.fuckingfast.co`). `dl.fuckingfast.co` is trusted for downloads but is not a link someone can paste. This keeps today's FR-1 behaviour.

## Approaches considered

| | Where | Trade-off |
|---|---|---|
| **A (chosen by owner)** | `trust` module; check in `parse_link`, in `direct_url_from`, and in a reqwest redirect policy | Wiremock tests keep working, because the fake resolver hands URLs straight to the engine and they don't redirect |
| B | A plus a check in `download_once` before every request | Strongest guarantee, but every `127.0.0.1` test needs an allowlist passed down through the queue (about 30 tests) |
| C | Turn redirects off, so every 3xx is an error | Simplest, but would break a redirect inside `dl.fuckingfast.co` if the host uses one (not measured) |

## Design (A)

### `crates/fitgal-core/src/trust.rs` (new)

- `pub const TRUSTED_HOSTS: [&str; 3]`, the three hosts above.
- `pub const LINK_HOSTS: [&str; 2]`, the page hosts, a subset of the list above (moved here from `links.rs` `ALLOWED_HOSTS`).
- `pub fn check_trusted(url: &Url) -> Result<(), Untrusted>`.
- `pub struct Untrusted { pub host: String }`. It derives `Debug`, `Clone` and `thiserror::Error`, so it is `std::error::Error + Send + Sync + 'static` and can travel inside a `reqwest::Error`. The host is shown as written, `"(none)"` when missing, and with the scheme added when that is what failed (for example `http://fuckingfast.co` gives `host = "fuckingfast.co (not https)"`, builder may choose the exact text). It has no path field.
- Unit tests: the exact hosts pass; uppercase passes; `http` fails; non-http schemes (`file:`, `ftp:`) fail; the anti-goal hosts fail; an IP fails; a trailing-dot host (`fuckingfast.co.`) fails.

### Pasted and imported links (`links.rs`)

- `parse_link` keeps its order. `NotHttps` keeps its current reason. The host check uses `trust::LINK_HOSTS`, and its failure stays `LinkError::WrongHost(host)`. The `WrongHost` payload stays the bare host, so the existing `links.rs` tests that match on it stay valid. Only `Display` changes.
- The message changes to `untrusted domain: {host} (only fuckingfast.co links are accepted)`. `RejectReason::WrongHost` and the TS union do not change. The paste list already shows the reason word, the raw link and this message. The `LinkError::WrongHost` doc comment is updated to match.
- Saved games are re-parsed on load (`store/state_file.rs`), so they keep the same rule. Nothing new is needed there.

### Direct URL from `/go` (`resolve/chrome.rs`)

- `direct_url_from` joins the answer as it does now, keeps its `BadRedirect` check first, then calls `check_trusted` on the joined URL. If the check fails it returns a new `ResolveError::UntrustedDomain { host }`. `direct_url_from` stays pure; the `warn!` log goes at its caller in `post_go`.
- `From<ResolveError> for DownloadError` maps it to a new `DownloadError::UntrustedDomain { host }`. This arm sits **before** the catch-all `other => DownloadError::Resolve(other)` arm, which would otherwise make it retryable.
- Unit tests: an absolute `https://dl.fuckingfast.co/…` passes; a relative redirect passes because it resolves on the link host; `https://evil.example/…` fails; `http://dl.fuckingfast.co/…` fails.

### Download redirects (`download/fetcher.rs`)

- `ReqwestFetcher::new()` sets `redirect::Policy::custom`. Each hop runs the check and stops with an error when it fails. A custom policy drops reqwest's default 10-hop limit, so the closure itself errors when `attempt.previous().len() > 10`. That error maps to `Network`, as today.
- In `fetch`, a reqwest error from `send().await` whose source chain holds our `Untrusted` becomes `DownloadError::UntrustedDomain { host }`, not `Network`. Body-stream errors cannot carry it. The mapping reads only `Untrusted.host`. The reqwest error's URL and text are dropped, because the previous URL holds the secret path. All other errors map as they do now.
- **Test seam (builder call):** `ReqwestFetcher::with_redirect_check(check: fn(&Url) -> Result<(), Untrusted>)` lets wiremock tests trust `127.0.0.1`. The test check allows host `127.0.0.1` on any port and over `http`, since wiremock serves plain http and a `fn` pointer cannot capture a port. `new()` is `with_redirect_check(trust::check_trusted)`, so all existing `new()` callers get the production check unchanged. The first request is never checked inside the fetcher. It was checked upstream at link or `/go` time.
- Wiremock tests:
  1. with the production check, a 302 to another host gives `UntrustedDomain`, and the second server gets **zero** requests;
  2. with a check that allows the local host, a 302 to a trusted path is followed and the file downloads;
  3. a redirect loop still ends in `Network`, not `UntrustedDomain`.
- Cookies stay matched against the first URL, as now. Sending cookies on a redirect is out of scope.

### Errors and the UI

- `DownloadError::UntrustedDomain { host }` displays as `untrusted domain: {host}`. `is_retryable` puts it in the **non-retryable** arm, and the `error.rs` tests (the causes list and the non-retryable table) each get a row. The retry loop already returns non-retryable errors unchanged.
- `queue::FailReason::UntrustedDomain`. Its serde name is `untrusted_domain` and it is stored in the state file. Only new variants are added, so old state files still load. `FailReason::from_error` maps it, and the mapping table test in `queue/mod.rs` gets a row.
- `src/lib/api.ts` adds `"untrusted_domain"` to the `FailReason` union. `status.ts` `failReasonWord` gives "untrusted domain", and `status.test.ts` gets a row. COPY ERROR already copies `last_error`, which is the message with the host.
- Log: one `tracing::warn!(host = %host, "untrusted domain rejected")` at each of the two download points (resolve and redirect). Link rejections already appear in the paste list and are not logged per row.

## Constraints

- Requirements §3 redaction, no new crate (`url`, `reqwest` and `thiserror` are already in use), `cargo clippy -D warnings`, `pnpm check` clean, and the AGENTS.md doc-comment rules.
- No real download needs testing for this change. Wiremock and unit tests cover it.

## Left to the builder

- The exact wording of `Untrusted.host` when the scheme or the host is the problem.
- Whether `LINK_HOSTS` sits in `trust.rs` or stays in `links.rs` and reads from it. Either way there is one source of host strings.
- The helper that walks the reqwest error source chain.
