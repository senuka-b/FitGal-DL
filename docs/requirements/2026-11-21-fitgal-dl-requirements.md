# FitGal-DL — Project Requirements

Status: draft for approval · Date: 2026-11-21 · Owner: Senuka

Decisions marked **(owner)** were made by the project owner. Decisions marked **(builder call)** are defaults proposed during planning; they may be changed in a spec without reopening this document.

---

## 1. Intent

FitGal-DL is a desktop download manager for **one file host: `fuckingfast.co`**. The user pastes the links for a game (typically a FitGirl repack split into many `.partNN.rar` files), and the app downloads them into one folder. It can pause, resume and retry them, and it survives restarts. It is meant to run unattended once started.

The project has two purposes, and both count equally:

1. **A working tool** that the owner uses for real downloads.
2. **A Rust learning vehicle.** The owner is learning Rust by building this. Every piece of code must be readable, and a living HTML guide (§9) explains every file, type, function and decision.

Long-term direction (not in scope now): the app becomes a **game launcher**, where the user can download, extract, install and run games from the app. Phase 1 decisions must not block that (see §11).

## 2. Goals, non-goals, anti-goals

**Goals (Phase 1)**
- G1. The user pastes N fuckingfast links, gets one named game, and those files download into one folder.
- G2. Pass Cloudflare Turnstile with at most one human click per session in the normal case, then run unattended.
- G3. **Parallel downloads:** several files download at the same time (FR-15).
- G3a. **Retry:** failed downloads retry automatically with backoff, and the user can retry manually (FR-18).
- G3b. **Pause and resume:** a single file, a whole game, or everything can be paused and resumed. Resume continues from the bytes already on disk, including after an app restart or a crash (FR-16, FR-19, FR-21, FR-23).
- G4. Use a dark, game-launcher look (§8) that does not read as AI-generated.
- G5. Run on **Windows 10/11 and Linux** (owner's machine: CachyOS) **(owner)**.
- G6. Keep the code clean and idiomatic, with a guide that always matches the current code.

**Non-goals (Phase 1)**
- Other hosts (datanodes, bzzhr, filekeeper, generic URLs). Only `fuckingfast.co` and `www.fuckingfast.co` are accepted. `.com` is rejected **(owner)**.
- Archive extraction, installation and launching games. These are later phases.
- Bandwidth limits, off-peak scheduling (now backlog B4, §11.1), a CLI and macOS support.
- Multi-connection (segmented) downloads per file. These may come later as an experiment (§10).

**Anti-goals (a failure even if it "works")**
- A UI that looks AI-made: purple gradients, glassmorphism, eyebrow labels above every heading, emoji icons, generic dashboard cards.
- A file that looks finished but isn't: a truncated download under its final name.
- Code copied wholesale from a reference implementation. Prior art is studied privately and compared against, never used as a template **(owner)**.
- Any mention of the private reference implementation in source code, comments, commit messages, or committed docs **(owner)**. The agent's own instruction files and tooling may reference it freely, because they are gitignored (§12).
- A guide that falls behind the code.
- Downloads silently stalling forever with no visible reason.

## 3. Host protocol (observed)

This protocol was first taken from prior art that was studied privately. Its details and comparison notes are in gitignored files only (§9, §12). E1 (§10) checked it against the live site on 2026-11-21, and the bullets below describe what E1 observed.

- **Link format.** Links look like `https://fuckingfast.co/<id>#<filename>`. The filename is the URL fragment, percent-decoded.
- **Resolving a link** (as observed live in E1, 2026-11-21).
  1. A real Chromium page loads the link. The download page has **no Turnstile widget** today; its DOWNLOAD button is an htmx `POST /f/<id>/go`.
  2. If a Turnstile token (`window.turnstileToken` or `[name="cf-turnstile-response"]`) ever appears, it is sent; today the field is sent empty and that works.
  3. The page runs `POST /f/<id>/go` with `HX-Request: true` and the form field `cf-turnstile-response=<token or empty>`.
  4. The **direct URL is the `Hx-Redirect` response header** (status 200). Its secret is in the URL **path** (`https://dl.fuckingfast.co/dl/<secret>`), so logs must redact the path.
  5. A removed or unknown id answers the page with **404 "Not Found"** and `/go` with **404** (tested with a synthetic id only).
- **Automation signals.** Cloudflare refuses `/go` (403 "Just a moment..." challenge) when `navigator.webdriver` is `true`. The browser must launch with `--disable-blink-features=AutomationControlled` and without `--enable-automation`.
- **Poisoned clearance.** A `cf_clearance` cookie (and `cf_chl_rc_ni`) issued while the browser looked automated stays bad: every later page load in that profile gets a 403 challenge that loops even after a human solves it. Deleting the `fuckingfast.co` and `cloudflare.com` cookies (including partitioned ones) clears it at once. A good `cf_clearance` lasts **one year**.
- **Downloading.** A plain `reqwest` request with **no cookies and no special User-Agent** gets `206` from the direct URL; cookies and User-Agent are still kept as a fallback. No Chrome-like TLS fingerprint was needed (E2 not triggered).
- **Ranges.** The download host sends exactly the requested bytes (`Content-Length` is right), but its `Content-Range` header always claims the range runs to the end of the file: `Range: bytes=a-b` comes back as `Content-Range: bytes a-<last>/<total>` with `b - a + 1` bytes of body. Only the **start** and the **total** in `Content-Range` can be trusted; the downloader counts bytes itself.
- **Cookie persistence.** A persistent browser profile keeps Cloudflare's trust cookies across restarts.
- **Pitfalls to design against:**
  - Writing straight to the final filename with no size check at the end.
  - Retrying with no backoff.
  - Not detecting removed files.
  - Building JavaScript by string concatenation.
  - Parsing the file id by splitting strings.

## 4. Domain model

```
Game 1──* File
```

**Game** — one pasted batch **(owner)**.
- `id` — a UUID.
- `name` — suggested from the filenames, editable at add time.
- `folder` — absolute path, default `<download root>/<name>`.
- `files` — ordered.
- `origin` — optional: where the links came from, either `pasted` (typed or pasted by hand), `text_file` (with the file's name) or `page` (B2: `{kind:"page", url}`, the FitGirl post or paste URL the links were read from). It is empty for games saved before B1. A `page` URL must pass the page trust check (FR-2a) before it is stored, and a stored one that fails it loads as empty. A paste URL keeps its `#key`, which is never logged. The FitGirl release name is derived from the tagged filenames and never stored.
- `created_at`.
- Reserved for later phases: `install_dir`, `executable`. They are not stored yet, but nothing may assume they don't exist.
- Its status, progress, speed and time left are **derived** from its files, never stored.

**File** — one link.
- `id`
- `link` — original URL.
- `file_id` — parsed from the path.
- `filename` — from the fragment.
- `status`
- `bytes_done`
- `bytes_total` — optional until known.
- `attempts`
- `last_error` — optional.

**File status (state machine)**

```
Queued → Resolving → (WaitingForUser) → Resolving → Downloading → Verifying → Done
          any active state → Paused (user)            Paused → Queued (resume)
          any active state → Failed(reason)           Failed → Queued (retry)
          Downloading --network error--> Retrying(backoff) → Resolving
```

- The engine reports a `Phase` (`Resolving`, `Downloading`, `Verifying`, `Retrying { attempt }`); the queue turns it into the active states above. `WaitingForUser` is the one active state that does not come from the engine: the resolver signals it while it waits for a click.
- `WaitingForUser` means Cloudflare needs a click. It is **not** a failure and does not time out into `Failed`.
- Failure reasons are typed: `FileRemoved`, `HttpStatus(code)`, `SizeMismatch`, `Incomplete` (the file ended short of its total), `Network`, `UnexpectedBody` (an HTML page instead of the file), `DestinationExists` (the final file and its `.part` both exist), `Io`, `ResolverUnavailable` (no browser found), and `RetriesExhausted`.

## 5. Functional requirements

### 5.1 Adding links
- **FR-1.** A paste box accepts plain text with one link per line. Leading `- ` bullets and blank lines are tolerated. HTML pasted from a web page is also accepted, with links taken from `href` attributes.
- **FR-2.** Only `https://fuckingfast.co/…` and `https://www.fuckingfast.co/…` links are accepted. Each other line is listed as rejected, with a reason. Duplicates within the batch, or links already in the queue, are flagged.
- **FR-2a. Trusted domains only (must, owner 2026-11-25).** The app never fetches or downloads from an untrusted domain. Two fixed allowlists, in code (downloads and pages), define the trusted domains:
  - Links and downloads: `fuckingfast.co`, `www.fuckingfast.co`, and the download host `dl.fuckingfast.co`.
  - Page import (B2): `fitgirl-repacks.site` and `paste.fitgirl-repacks.site`, a separate page allowlist.
  - Cover picture (FR-54, owner change 2026-11-26): the one narrow exception. The picture named by a FitGirl post may sit on another host, so it is not matched against a list: it must be `https` on a domain name (no IP address, no `localhost`), on the first request and on every redirect hop, at most 5 MiB, and a PNG, JPEG, WebP or GIF by its first bytes. The post itself still comes from the page allowlist.
  - Browsing (FR-56 to FR-58, B8): the post list and post bodies come from `fitgirl-repacks.site` (its REST route under `/wp-json/`), a page host. Pictures named by those posts follow the cover-picture rule above, and the app only fetches an address it read from a post, never one the webview supplies; an `http` address is fetched as `https`.
  - Top lists (FR-56, FR-58, B11): browsing also reads two list pages on the same host, `https://fitgirl-repacks.site/popular-repacks/` and `https://fitgirl-repacks.site/popular-repacks-of-the-year/`. The webview never names a list address; it names a list by an enum value and the backend owns the two addresses. Entry links read from a list page must pass the page trust check and be posts, or they are skipped.
  - Steam lookup (B15): `store.steampowered.com` and `api.steamcmd.net`, a separate Steam allowlist, used only by an explicit **Look up** click in the add-existing-game dialog (FR-67). Nothing is fetched from them in the background, at start-up, on scan or on add; the webview names a game and a folder, never an address. Matching is exact on the host over `https`, on the first request and on every redirect hop, and it is not part of the link, page or picture rules.
  - Matching is exact on the host name after URL parsing, over `https` only. No suffix or substring matching, so `fuckingfast.co.evil.com`, `fitgirl-repacks.site.cc` and `fuckingfast.com` are all untrusted.
  - Every URL is checked at each step where it enters: pasted or imported links, links read from an imported page, and the direct URL from `Hx-Redirect` (including any HTTP redirect the download follows). A URL that fails is never requested.
  - Updates (B16): once per start, a release build fetches the one fixed address `https://github.com/senuka-b/FitGal-DL/releases/latest/download/latest.json`, over `https` only. The update file that document names is downloaded only after the user presses **Update**, and it is installed only if its minisign signature verifies against the public key built into the app. The webview never names an address.
  - A rejected URL shows a visible warning naming the untrusted domain: in the paste or import list for links, and as a non-retryable file error for a direct URL or redirect. It is also logged (path redacted, §3).
- **FR-3.** `file_id` is parsed with a URL parser (the `url` crate): the first path segment, ignoring any query string or trailing slash. The filename is the percent-decoded fragment, with characters illegal on Windows (`<>:"/\|?*` and control characters) replaced by `_`. A link with no fragment is rejected in Phase 1 **(builder call)**.
- **FR-4.** The game name is suggested from the first filename. The app strips `.partNN.rar` / `.rar`, `_--_fitgirl-repacks.site_--_`, and replaces `_` with a space. The user can edit the name and the folder before confirming.
- **FR-5.** Text files of links can also be imported, with the same rules.

### 5.2 Resolving (Cloudflare)
- **FR-6.** Resolution sits behind a `LinkResolver` trait. Phase 1 implements `ChromeResolver`, which drives an installed Chromium-family browser over the Chrome DevTools Protocol (`chromiumoxide`) **(owner)**.
- **FR-7.** Browser discovery:
  - **Windows:** Chrome, then Edge (Edge is always present), then Brave.
  - **Linux:** `chromium`, `chromium-browser`, `google-chrome`, `google-chrome-stable`, `brave`, `brave-browser`, `microsoft-edge`, `microsoft-edge-stable` on PATH (distributions name the same browser differently).
  - A path set by the user in Settings overrides discovery.
  - If no browser is found, files fail with `ResolverUnavailable` and a message saying what to install.
- **FR-8.** The browser uses a **persistent profile** in the app-data folder, so Cloudflare trust survives restarts. It is launched headful and asked to sit off-screen; tiling compositors ignore that (see C4). It is not minimized, because minimized pages stall Turnstile. It is shown only when a human is needed.
- **FR-9.** One browser and one resolution run at a time. Downloads that are already running continue while another file resolves. A file takes its download slot before it resolves (C1), so the number of running downloads plus the file being resolved never exceeds the limit.
- **FR-10.** Steps for each file:
  1. Navigate to the link.
  2. Wait up to N seconds (default 15) while the page shows a Turnstile widget or a Cloudflare challenge (navigation status 403/503) and has no token. A page with neither (today's normal case) needs no wait.
  3. If the page is a challenge and the profile may hold a poisoned clearance (see §3), delete the site's Cloudflare cookies once and reload before involving the user.
  4. If it is still not ready, bring the window to the front, set the file to `WaitingForUser`, and send an OS notification. Wait without a time limit until a token appears, the challenge page is replaced by the download page, or the user pauses or cancels the file.
  5. `POST /f/<id>/go` from inside the page, with **all values passed as JSON-encoded arguments, never string-concatenated into JavaScript**.
  6. Read `Hx-Redirect`.
  7. Read cookies and User-Agent from the browser.
  8. Send the window off-screen again.
- **FR-11.** A "preflight" runs when the user starts a game: the first file resolves immediately, so any needed click happens while the user is present.
- **FR-12.** Direct URLs are resolved just in time, right before each download or resume, and are never persisted.
- **FR-13.** Error classification for `/go`:
  - 200 with `Hx-Redirect` means success.
  - 404, 410, or a body indicating removal, means `FileRemoved`. The exact markers are to be found during the spike (§10).
  - Anything else is retryable.
  - If the browser crashes or disconnects, it is relaunched once per resolution.

### 5.3 Downloading
- **FR-14.** The HTTP client sits behind a trait. Phase 1 uses `reqwest` (rustls TLS, streaming body) **(owner)**. Every request carries the resolver's cookies and User-Agent.
- **FR-15.** Each file uses one connection. At most `max_concurrent` files download at once. The default is 3, with a range of 1–8, adjustable live **(builder call)**.
- **FR-16.** Downloads are written to `<folder>/<filename>.part`. The `.part` file's length is the resume point.
  - On resume, the client sends `Range: bytes=<len>-`.
  - A `206` response whose `Content-Range` start matches appends to the file; the range end is ignored (the host reports it wrong, §3).
  - A `200` response truncates the file and starts over.
  - A `416` response whose total equals the length goes straight to verification.
- **FR-17.** Verification: the `.part` length must equal the total size, taken from `Content-Length` or the `/total` part of `Content-Range`. If it matches, the `.part` file is renamed to the final name. The `.part` file is kept on every failure.
  - A file shorter than the total gives `Incomplete`, which is retried automatically (FR-18).
  - A file longer than the total, or a total that disagrees between responses, gives `SizeMismatch`, which offers a manual retry.
- **FR-18.** Retry: network, timeout, 5xx and `Incomplete` errors retry automatically, up to 5 attempts in total, with exponential backoff of 2, 4, 8 and 16 seconds (capped at 60 seconds), plus jitter. Each retry re-resolves the link. `FileRemoved` is never retried automatically. A manual retry resets `attempts` to 0.
- **FR-19.** Pause and cancel use cancellation tokens (`tokio_util::sync::CancellationToken`), not polled flags, and must take effect within 1 second.
  - **Pause** keeps the `.part` file.
  - **Remove** asks whether to also delete files on disk.
  - **Redownload** deletes the `.part` file and starts again.
- **FR-20.** Speed is a rolling average over 3 seconds. Time remaining is derived from the speed. Progress events go to the UI at most 4 times a second per file.

### 5.4 Queue control and persistence
- **FR-21.**
  - Per-file actions: start, pause, retry, redownload, remove, open folder, copy error.
  - Per-file link actions: copy the file's link and replace a dead link (a new link for the same file, checked by the usual link rules); a game also offers copy all links and add links to an existing game.
  - Multi-select: rows of the file list and games of the sidebar can be checked. Checked files get pause, resume, retry and remove; checked games get pause and resume; each applies in one step. Files and games are never mixed in one selection.
  - **Removing the last file of a game removes the game** (and its library entry). Removing some files keeps the game; the unpacked output is never deleted by a file removal.
  - Specified in `docs/specs/2026-11-26-bulk-actions-design.md`.
  - Per-game actions: the same, applied to all of its files.
  - Per-game move (B17, FR-72): **Move folder** moves the game's whole folder to a new parent.
  - Global actions: pause all and resume all.
  - **New games start with every file `Paused`** until a start is sent, so adding never starts a surprise download **(builder call)**.
- **FR-22.** State is stored in one JSON file (`state.json`) in the OS app-data folder (`directories` crate: `data_local_dir()/FitGal-DL/`). Settings are stored in a separate JSON file there (`settings.json`) **(builder call)**.
  - Active states are never written: a file that is downloading is saved as `paused`, so the restart rule (FR-23) holds even if the app dies right after a save.
  - Files of a scheduled game that were active, queued or waiting are saved as `waiting_for_schedule` instead, and restart by themselves when the window is open. The per-game `scheduled` flag is saved with the game.
  - Writes are atomic: write a temp file, fsync it, then rename it over the old one.
  - Writes are debounced to at most once per second, and flushed on exit.
- **FR-23.** On startup, any file that was in an active state, or `Queued`, becomes `Paused`. Nothing starts downloading without the user asking. **Exception (B4, opt-in):** in a game marked scheduled, those files become `WaitingForSchedule` instead, and start by themselves once the app is up and the download window is open. **Exception (B16):** after an update restart, files that were running or queued at the moment of the update start again; see FR-71.
- **FR-24.** Only one instance of the app may run (Tauri single-instance plugin). A second launch focuses the first.

### 5.5 Settings (Phase 1)
- Download root folder.
- Concurrent downloads.
- Invisible-check wait time in seconds.
- Browser path override.
- Show the solver browser (for debugging).
- Desktop notifications on or off.

### 5.6 Extraction (Phase 2)
Spec: `docs/specs/2026-11-26-extraction.md`. Extraction unpacks a finished game's archives into the game folder. It runs an external tool as a child process and never links an archive library.
- **FR-25. Tool detection.** The app looks for 7-Zip first (`7z`, `7zz`, `7za`, `7zr` on `PATH`; on Windows also `Program Files\7-Zip\7z.exe` and the x86 folder). For `.rar` archives it falls back to `unrar` (`UnRAR.exe` on Windows, also in the WinRAR folder) when no 7-Zip exists. With no tool found, extraction is refused with a message saying what to install. Detection never runs a tool except to read its version.
- **FR-26. When it runs.** A game is extracted automatically once every file it holds is `Done` and at least one of them is an archive (files the user left out in the selective-download screen are not in the game at all). The user can also press Extract at any time on a game whose files are all done, retry a failed extraction, or cancel a running one. A setting turns the automatic start off (default on). Extraction never starts at app start-up (FR-23).
- **FR-27. Extractor behind a trait.** The extractor sits behind an `Extractor` trait whose real implementation spawns the tool with `tokio::process`, so the queue is tested with a fake. Arguments are passed as a list, never through a shell. A password is never put on the command line.
- **FR-28. Progress.** Progress comes from `7z -bsp1`: the percentage printed on its output is read, coalesced to at most 4 events a second, and shown on the game.
- **FR-29. Archives and output.** Archive sets are recognised by name: `.partNN.rar`, `.rar` with `.rNN`, `.7z.NNN`, `.zip` and a lone `.7z`. Several sets in one game are extracted one after another. The target is a setting **(owner)**. Default: output goes to a staging folder inside the game folder and is renamed to `extracted` only when every set succeeded, so a cancel, a crash or a failure never leaves a half-filled `extracted` folder. Alternative: extract straight into the game folder; a cancel or failure then deletes only the entries that run created.
- **FR-30. Failures are typed and shown plainly.** `NoExtractor`, `NeedsPassword`, `WrongPassword`, `MissingParts` (a volume number is absent or a part is missing or short on disk, checked before the tool runs), `NotEnoughSpace` (checked before the tool runs, and also mapped from the tool's own error), `Corrupt` (CRC or data errors, as `7z t`-style detection promised in C5), `Cancelled` and `Io`. Each failure is shown with a human message and offers Retry.
- **FR-31. Passwords.** A password-protected archive stops with `NeedsPassword`. The user types the password in a dialog when retrying. It is passed to the tool on its standard input, kept in memory only for that run, and never saved or logged.
- **FR-32. Disk space.** Before starting, the app requires free space on the target drive for the unpacked size read from the archive listing, plus a margin.
- **FR-33. Cleanup option (owner: per game).** Each game has a switch "Delete archives after extracting", off by default, with a mode **(owner)**: **after all extraction completes** (default) or **after each archive set finishes**. Only the parts of archive sets that extracted successfully are deleted, and never on a failure of that set; with the per-set mode, earlier sets stay deleted when a later set fails. The extracted output (for example `setup.exe`, the `.bin` files and the MD5 folder) is always kept. A cancelled or interrupted run deletes nothing for the set in progress.
- **FR-34. Restart in the middle.** An extraction in progress when the app stops is saved as `interrupted`. At the next start the staging folder is deleted (subfolder mode; in game-folder mode partial files remain and the next run overwrites them) and the game shows "extraction interrupted" with an Extract button; nothing starts by itself. State is part of the game and saved in `state.json` (FR-22).
- **FR-35. Status.** A game's status is still derived from its files (C6). Extraction adds a layer shown only when every file is `Done`: `Extracting n%`, `Extracted`, `Extraction failed`, `Needs password` and `Extraction interrupted`, with a new fixed status colour (rose `#e58fb0`) for extracting. The sidebar, focus panel and notifications follow.
- **FR-36. Settings (Phase 2).** Extract automatically (default on) and where to extract to: a subfolder `extracted` (default) or the game folder itself **(owner)**. Deleting archives afterwards is a per-game switch, not a setting (FR-33).

### 5.7 Library and install (Phase 3)
Spec: `docs/specs/2026-11-26-library-install.md`. A finished, extracted game becomes a library entry: its files are checked, its setup is run, its executable and play time are tracked, and it can have a cover. Each line below is one decision of that spec (D1 to D12).
- **FR-37. Executable choice (D1, B7).** The executable to start is a per-game stored choice, pre-filled by scanning the install folder. Start-menu shortcut detection is not built. The user can overrule the choice at any time, and a user's choice is kept.
- **FR-38. Own file and actor (D2).** Library data lives in its own file `library.json` and its own actor (`fitgal-core::library`), not in `state.json` and not in the queue manager. It is written atomically; an unreadable file is set aside as `library.json.bad`.
- **FR-39. One-way dependency (D3).** The app shell resolves a game's folder from the queue and passes it to the library. The library never calls the queue.
- **FR-40. Checksums checked by the app (D4).** The check reads the lists in the repack's `MD5` folder and hashes the files itself (MD5, streamed, cancellable, with progress). The repack's own `.bat` or `.exe` checkers are never run. A listed path is only read when it stays inside the repack folder.
- **FR-41. When the check runs (D5).** Verification starts by itself after an extraction finishes (setting `verify_after_extract`, default on) and never at app start (FR-23). **Check files** is available by hand until the game is installed.
- **FR-42. Optional files and failures (D6).** A missing `fg-optional-*` file is skipped. Any other missing or differing file fails the check, and a failed check still offers **Install anyway**.
- **FR-43. No checksum list (D7).** A game with no checksum list is **Ready** with `checked: false` and a plain note. Install is never blocked for it.
- **FR-44. Linux runner (D8).** On Linux the runner is a Proton folder from Settings if set, else `wine64` or `wine` on `PATH`, else the plain failure "no Wine". On Windows the program runs directly. The prefix is `wine_prefix` from Settings, default `<app data>/wine-prefix`, and never `~/.wine`. (Extended by FR-49..FR-51.)
- **FR-45. Setup result (D9).** Setup exit code 0 means installed; any other code is `SetupFailed`. On success the app looks for the new install folder and picks an executable; when it finds none the game is `Installed` with no folder and asks the user. The user can also say "installed" and pick the folder by hand at any time.
- **FR-46. Play (D10).** Play is a minimal start-and-time: it spawns the program with the same runner rules, measures wall-clock time until it exits and adds it to the game's play time. There is no stop button. (Extended by FR-49..FR-53.)
- **FR-47. Cover (D11).** A cover is a user-picked image copied into `<app data>/covers/`, or an image named `cover`, `folder`, `poster` or `boxart` found in the install, repack or game folder. It is sent to the webview as a data URL, with a size limit of 8 MiB. The one cover fetched from the web is FR-54's: a game added from a FitGirl page may take that page's main picture when it has no cover (FR-2a still limits the page host).
- **FR-48. Installed games are never deleted (D12).** Removing a game from the queue forgets its library entry (and cancels a running check) but touches no install folder.

### 5.8 Launcher (Phase 4)
Spec: `docs/specs/2026-11-26-launcher.md`. Phase 4 turns the minimal start of Phase 3 into a launcher: detected runners, per-game run settings and a Dashboard.
- **FR-49. Runner detection (D3).** On Linux the app finds Proton installs by scanning Steam's own folders (`~/.steam/steam`, `~/.steam/root`, `~/.local/share/Steam`, the Flatpak Steam folder, and every library in `libraryfolders.vdf`): `steamapps/common/Proton*` and `compatibilitytools.d/*`. A candidate counts only when it holds a file named `proton`. Duplicates are removed by canonical path, newest first. Wine on `PATH` is reported too. The scan runs when Settings or a game's run settings open, never at app start (FR-23), and fetches nothing from the network. The Settings Proton folder is picked from the detected list, with **Browse...** and **None**.
- **FR-50. Run settings per game (D1, D2).** Each library entry may hold its own run settings, stored in `library.json` with defaults so older files load unchanged. The runner pick is `Auto` (follow Settings as in FR-44), `Wine` (force Wine from `PATH`) or `Proton` with one folder (which must hold `proton`). On Windows the program always runs directly. A change is read at the next start; a running game keeps its process. Saving never starts anything.
- **FR-51. Prefix choice (D4).** A game may have its own prefix at `<app data>/prefixes/<game id>` (opt-in, default off). It applies to setup and to play. The shared prefix stays the default, and a game installed in the shared prefix still starts after the switch but sees a fresh prefix; the UI says so.
- **FR-52. Launch options (D5, D6).** Per game: launch arguments (one text, split by a quote-aware splitter, no shell) and environment variables (name/value pairs). The runner's own variables (prefix, Proton client path, `WINEDEBUG`) are set after the user's, so the prefix cannot be overridden. Limits: arguments at most 1024 characters, at most 32 variables, name `[A-Za-z_][A-Za-z0-9_]*`, value at most 1024 characters with no NUL; a violation refuses the save with a plain message. Runner errors show on the game card and in the panel (D10).
- **FR-53. My games, the start view (D7 to D9, B5, B11).** The Dashboard is named **My games** in the UI and is the view the app opens on. It is entered from the top-bar tab **MY GAMES**; the sidebar has no entry for it (the code keeps the name `Dashboard`). Every game is a portrait cover card in a grid; hover or focus lifts the card, zooms the cover and reveals **Play**. Only installed games are playable; a game still downloading, extracting or waiting for setup is shown dimmed with a status badge and no Play button. Cards are ordered: playing, installed by last played (newest first), installed never played (by name), then the rest in queue order. Selecting a card's body selects the game and shows that game's page, which counts as part of My games. There is no stop button: a playing card shows `Playing` and its Play button is disabled until the process exits. With no games, My games shows `No games yet.` with the buttons **Browse FitGirl** and **+ Paste links**. Motion is off under reduced motion.
- **FR-54. Cover from the FitGirl page (owner change, 2026-11-26; B10).** A game with a page origin and no cover (and none removed by the user) takes the post's `og:image`, else the first image of its entry content, as its cover, also while it is still downloading, and the cover shows without restarting the app. The page is fetched through the page importer's trusted-host path (`fitgirl-repacks.site` only). The picture must be `https` on a domain name (no IP address, `localhost` or `.local` name), at most 5 MiB, and a PNG, JPEG, WebP or GIF. It is stored like a picked cover. It is tried at most once per app run, off the library actor, and a failure is logged and not retried. A picked or removed cover is never overridden. Spec: `docs/specs/2026-11-26-launcher.md` §8.
- **FR-55. Collapsible library sidebar (owner change, 2026-11-27, B11).** A toggle on the sidebar (keyboard reachable, `aria-expanded`, labelled) shrinks it to a narrow rail that keeps the cover tiles with their status marks (the game name is the tooltip and accessible label). The sidebar holds no navigation entries: it is only the game list, the brand row and **+ Paste links**, and the two places, **MY GAMES** and **BROWSE FITGIRL**, are tabs in the top bar. Opening My games collapses the sidebar, so the app starts with the rail; selecting a game restores the state from before; a manual expand on My games holds until the user leaves it. The width animates, and not under reduced motion. The choice lasts for the app run. Spec: `docs/specs/2026-11-26-launcher.md` §8.4 and `docs/specs/2026-11-27-ux-feedback.md` §5.1.
- **FR-56. Browse view (B8, owner 2026-11-26; changed by B11).** The entry is the top-bar tab **BROWSE FITGIRL**. The view has five tabs, **Latest**, **Top today**, **Top this week**, **Top 50 this month** and **Top 150 this year**, and a sixth temporary tab **RESULTS FOR "query"** (a long query is cut with an ellipsis) with a close button that appears after a search. Latest is the newest posts; the four top lists are the site's own popular lists. Each tab loads its first page only when it is first opened, keeps its cards, page and scroll position for the app run, and pages in with **Load more**. The view opens on Latest, then on the last tab used. Search runs on Enter or the Search button, never per keystroke, and shows the site's results in the site's relevance order. Results are Dashboard-style cards (cover, title, genres and company, with a solid chip holding the repack size at the bottom-left of the cover, and on top-list cards a rank chip such as `#1`) in a grid, ten per page. Posts that are not repacks (digests and the like) are left out. While a page loads, animated skeleton cards show, and opening a post shows a skeleton of its header. A list that is empty shows `This list is empty right now.` Esc closes an open post; it never switches between My games and Browse. Spec: `docs/specs/2026-11-27-fitgirl-browse.md` and `docs/specs/2026-11-27-ux-feedback.md` §5.5 and §5.6.
- **FR-57. Post page and Download (B8, B11).** A card opens the post as native content: facts, description, repack features, screenshots and the list of file names. The app turns the post's HTML into a typed model (text, lists, collapsible blocks); no HTML, script or remote page is ever rendered, and links in a post are not clickable. Torrent, magnet, other-host and update links are not shown. Pictures are fetched by the app under the FR-2a picture rule and only for addresses it read from a post. The repack size is shown beside **Download** in the display face. **Download** opens a cleared add dialog that holds only that post's URL, with no earlier text, rows, name, folder, choices or schedule choice (the B2 page import and the B3 review screen then run as usual); a post with no `fuckingfast.co` links shows a clear message instead of the button.
- **FR-58. Politeness and caching (B8, B11).** Search, list and post requests run one at a time, results are cached in memory for 10 minutes (so repeating a search, going back, or pressing Download after browsing costs no extra request for the post), at most three pictures load at once, nothing is fetched in the background (the B16 update check is the one start-up request, FR-71), and the cache is not kept across restarts. The two list pages (`/popular-repacks/` and `/popular-repacks-of-the-year/`) are cached for 10 minutes, so Today, This week and This month together cost one page fetch. A top list's cards come from one REST request per ten cards, asked for by slug in list order, so opening a top tab the first time costs two requests (the list page and ten posts), one when its list page is cached, and each **Load more** costs one. Adding the game afterwards fetches its page once more for the cover (FR-54).
- **FR-59. Right-click menu (B11).** Right-clicking shows one app-drawn menu instead of the webview's own, and never the webview menu in a release build (in a development build Shift+right-click still reaches it). The menu offers only actions the app already has, for the thing under the pointer: a game (sidebar row, My games card or the game page), the games ticked in select mode, a file row or ticked files, a Browse card, an open Browse post, an editable text field (Cut, Copy, Paste, Select all), selected text (Copy), or empty space (Paste links, My games, Browse FitGirl, Settings, Pause all, Resume all). An item whose control is hidden or disabled in the current state is left out, and each item runs the same code as the control it mirrors. In a file's menu, Remove… comes last after a separator. Inside an open dialog only the text-field and selected-text menus open, from the dialog's own menu instance. The Menu key and Shift+F10 open the menu for the focused element; the menu has the `menu` role, Up, Down, Home, End, Enter, Space and Esc work, and it closes on an outside press, scroll, resize or window blur. Spec: `docs/specs/2026-11-27-ux-feedback.md` §5.3.
- **FR-60. Select mode and bulk Remove of games (B11).** My games has a toolbar with the game count and a **SELECT** button (**DONE** while the mode is on). In the mode every card shows a check box, clicking a card ticks it (Shift+click ticks a range, Enter or Space ticks the focused card), Play is off, and a bar at the bottom shows how many are selected, **SELECT ALL** or **SELECT NONE**, **PAUSE** and **RESUME** where they apply, **REMOVE…** and **DONE**. The mode ends on DONE, Esc or leaving My games, and clears the selection. The sidebar rows have no check boxes. **REMOVE…** asks `Remove N games?` with the check box **Also delete downloaded files** (unchecked on every open) and, when some of the games have library state, a note that removing forgets their play time and chosen executable; install folders are never touched. Confirming sends one bulk Remove, which the backend already had. A game's file list has the same **SELECT** and **DONE** button; the check boxes and the file bulk bar show only in that mode. Bulk REMOVE of games is no longer a non-goal of the bulk-actions design (`docs/specs/2026-11-26-bulk-actions-design.md`). Spec: `docs/specs/2026-11-27-ux-feedback.md` §5.7.
- **FR-61. Add dialog game blocks and size estimate (B11).** After the links are read, the add dialog shows one block per game: its cover, its title, a facts line (`Repack from 37.3 GB · Original 65.4 GB · 63 files`, with parts that are missing left out, or `Size unknown · 63 files` when there is no repack size), the state of reading its page (`Reading the post…`, or the failure with **Retry**), and a closed list of its files. Rejected and duplicate lines go in a final always-open block, **Not added**. A page still being read shows a placeholder block with a skeleton cover. The same game header is used on the file review screen. The post's own card (cover, title, sizes) comes from the page the importer already reads, or from the cached post when it was browsed; no extra request is made for it. The line above the buttons gives an estimate from the posts' size text: `About 52.1 GB to download`, `At least 52.1 GB to download` when a size is a "from" figure, with `… plus 1 game of unknown size` when some games have no size, and nothing when no size is known. Sizes are read as decimal units and rounded to the byte. On the review screen, when files are unticked the line adds how many files are left out and that the real size is less, because the post only gives the whole repack's size. Exact per-file sizes are not fetched. Spec: `docs/specs/2026-11-27-ux-feedback.md` §5.8.
- **FR-62. Tabbed settings, Wine & Proton on Linux only (B11).** Settings are tabs, with the WAI-ARIA tabs pattern: **DOWNLOADS** (concurrent downloads, download root, notifications), **SCHEDULE**, **BROWSER**, **EXTRACTION** (extract target and **Check files after extracting**) and, on Linux only, **WINE & PROTON**. On Windows there are four tabs and the "Windows games" heading is gone. It stays one form with one Save bar that is always visible, and a tab whose fields differ from the saved values shows a small dot. The view opens on the tab used last in the app run, DOWNLOADS the first time. Closing Settings (Close button or Esc) returns to the view that was open before it. One shared platform test (`src/lib/platform.ts`) decides whether the system is Linux. Spec: `docs/specs/2026-11-27-ux-feedback.md` §5.10.
- **FR-63. Popups close outside, back arrows, tooltips (B11).** A click outside a dialog closes it exactly as Esc does for that dialog (the add dialog keeps its text, "Choose files" goes back to the add dialog, the remove and password dialogs cancel). The click must both start and end outside the dialog's box, so dragging a text selection out of a dialog does not close it. The right-click menu and the tooltip close on an outside press too. **Back to results** and **Back** carry a left-arrow icon. A tooltip appears after 400 ms of hover, or at once on keyboard focus, hides on leave, blur or Esc, and is also given to screen readers through `aria-describedby`. Esc follows one fixed order: menu or tooltip, dialog, select mode, open Browse post, Settings, a game's page, otherwise nothing. Spec: `docs/specs/2026-11-27-ux-feedback.md` §5.2 and §5.4.
- **FR-64. Game panel action zones and switches (B11).** The game panel's actions are in three zones: the main actions (**SHOW BROWSER** while waiting, the primary PAUSE, RESUME or RETRY button, and the extraction button), the everyday actions after a divider (**OPEN FOLDER**, **MOVE FOLDER** (B17, FR-72), **ADD LINKS**, **COPY ALL LINKS**, each with an icon), and **REMOVE** pushed to the far right with a neutral look at rest and the danger style on hover and focus. Under a hairline, two labelled switches hold the settings: **Only download in the schedule window** (with the window text, disabled with a visible explanation when the schedule is off) and **Delete archives after extracting** (when the game has archives to delete), whose explanation is a tooltip and which shows a choice between after all extraction and after each archive set while on. The panel for a game with no files and the install panel are unchanged. Spec: `docs/specs/2026-11-27-ux-feedback.md` §5.9.
- **FR-65. Add an existing game (B15).** Spec: `docs/specs/2026-11-27-local-games.md`. **Add existing game** opens one dialog from the My games toolbar (**ADD EXISTING**), the empty state, the palette (**Add existing game…**) and a drop on the window. **Choose .exe…** picks one program: the game folder is the program's folder (walking up out of a bin-like folder such as `bin` or `x64`), the name comes from that folder, and the program is pre-picked. Each row has a tick box, an editable name, the folder, a program list with **Other…** (a file picked inside the folder) and a Look up button. **Add N games** (disabled at 0) adds the ticked rows with a name; a row that fails (for example, its folder is already in My games) stays with its reason, the rest leave, and the dialog closes when all are added. A local game is a game with no files, plays like an installed download, and its origin reads **Added from disk**.
- **FR-66. Scan a folder (B15).** **Scan a folder…** reads a folder offline: a folder that is itself a game is one candidate, otherwise each visible, non-symlinked sub-folder with a likely program is one (at most 200 read). Names are cleaned of repack tags and version suffixes, the best program is pre-picked and can be changed, and a folder that overlaps one already in My games (FR-70) is listed unticked.
- **FR-67. Steam lookup, on click only (B15).** **Look up** asks Steam (FR-2a) for the game's launch program. While it runs the button is busy and cannot be pressed again; a found program that exists in the folder is selected, the row shows `Steam: <title>`, and a title that differs from the name is offered with **Use name**. No match, a program missing from the folder or no network shows a muted line and keeps the current pick. No request is ever made without this click.
- **FR-68. Drop a program or folder (B15).** Dropping a `.exe` on the window opens the dialog with that program's row; dropping a folder opens it with that folder scanned; other files are ignored, and so is a drop while a dialog is open. A dropped path is classified by the backend (`path_kinds`: folder, file or missing, following symlinks), never by its name, so a folder with dots in its name counts as a folder and a file without an extension does not. While files are dragged over the window, a full-window dashed outline shows **Drop a game's .exe or folder**; it has no fade.
- **FR-69. Remove forgets a local game (B15).** Removing a local game says `Removes <name> from My games. Its folder and files stay on disk.`, has no delete switch, and never deletes or moves anything in its folder. A local game has no downloads: links cannot be added to it, and its menus and page offer no Add links, Copy all links or download-window switch.
- **FR-70. Folder overlap (B15).** A game's folder may not equal, contain or sit inside the folder of another game in My games, or the install folder of a library game (compared as canonical paths), so one game's delete can never reach another's files. The dialog lists such a folder as **Already in My games.**, unticked, whether it came from a scan or from a picked program.
- **FR-71. In-app update (B16, owner 2026-12-03).** Spec: `docs/specs/2026-12-03-in-app-updater-design.md`.
  - **Check.** In a release build, the app checks GitHub once at every start, on its own task, so an offline start looks like a normal start and nothing shows when there is no newer version. A development build checks only when pointed at a test endpoint with `FITGAL_UPDATE_ENDPOINT`.
  - **Offer and download.** A newer version opens one dialog with the version and its notes (plain text) and the buttons **Update** and **Later**. On **Update** the file downloads with visible progress, alongside any running game downloads, which are not paused or slowed. A failed download shows its error with **Retry**. A header mark reopens the dialog after **Later**. The AppImage and the Windows NSIS and MSI builds update in place; a deb or rpm install, or a bare binary, can't, so the dialog offers a link to the release page to download it manually.
  - **Save first, then install.** On **Restart now** the app runs its normal shutdown first: it pauses the queue and saves `state.json`, saves the library and closes the browser. It installs only after that has finished. If the queue could not be saved, or the shutdown did not finish within its time cap, nothing is installed: the app shows an update-skipped message (the update was not installed because the download list could not be confirmed saved; it is offered again at the next start) and exits. If the installer itself fails, the app says so and closes, and the current version stays. The app data folder and every game folder are never touched.
  - **Resume rule.** Before it pauses the queue for an update, the app notes which files were running or queued in an unscheduled game (scheduled games come back through B4), and writes them to a short-lived `update-resume.json` in the app data folder (not part of `state.json`). If that note can't be written, the update goes ahead and the files simply come back paused. At the next start the note is read and deleted whatever it holds; if it is less than 1 hour old, each listed file that still exists and is `Paused` starts again through the normal start path, so `max_concurrent` and a scheduled game's window still apply. An older, unreadable or unknown-id note starts nothing. Files that were paused, done or failed stay as they were. A normal restart keeps FR-23.
  - **Trust.** Updates are signed releases, checked under FR-2a (Updates). A release becomes visible to the updater only when the owner publishes the draft release.
- **FR-72. Move a game's folder (B17, owner 2026-12-03).** Spec: `docs/specs/2026-12-03-move-game-folder-design.md`.
  - **Where.** **MOVE FOLDER** in the game panel after OPEN FOLDER, **Move folder…** in the game's right-click menu and **Move folder of X** in the palette. A game added from disk (FR-65) has none. The action is disabled, with the reason shown, while the game is extracting, being checked, running setup or being played, or is already moving.
  - **Flow.** The user picks a parent folder (the picker opens at the current folder's parent); the game goes into `<picked>/<its current last folder name>`. A dialog asks `Move <name> to <target>?` and says that downloads pause and start again after the move. A refusal shows its message in the dialog, which stays on the confirmation.
  - **Refused before anything moves.** A target that exists and is not empty, one that is, holds or sits inside the folder of another game or a library install folder (FR-70), one inside the game's own folder, the same folder, or not enough free space on another drive. A game whose folder is missing from disk is refused too, unless nothing was downloaded yet (an unplugged drive must not orphan its data).
  - **Downloads.** A downloading game is paused for the move. Afterwards the files that were running or queued start again; paused, failed and done files stay as they were. While it moves, no download writes to either folder.
  - **How.** On the same drive, one rename. Across drives, a copy with sizes checked, the new folder saved (the move is over here), then the old copy deleted in the background; a failure or Cancel removes the partial copy and the game stays where it was. A `move.json` note in the app data folder makes a crash mid-move recoverable, and a start after such a crash rewrites the library paths too. Library paths inside the old folder (also through its real path, if it was a symlink) are rewritten. No stored file changes its schema.
  - **Progress.** A thick bar with bytes and **Cancel move** in the dialog (a same-drive rename shows `Moving…` with no bar; Cancel goes once everything is copied). Esc or a click outside closes the dialog without cancelling; the game panel and the sidebar line show `Moving n%` in the game colour meanwhile; Remove, Resume and Retry are disabled on the panel. A successful move closes the dialog. A move that ends with the dialog closed shows its failure in the error strip, and so does a warning that the old copy could not be deleted (it comes after the move has ended). A failure shows its reason with **Close**. Nothing is moved by the folder picker alone, and no data in the old folder is deleted before the copy is complete, checked and saved.
- **FR-73. Edit a game's files (B3 follow-up, owner 2026-12-04).** Spec: `docs/specs/2026-12-04-editable-downloads-design.md`.
  - **Where.** **CHOOSE FILES** in the game panel's everyday zone after **ADD LINKS** (FR-64), **Choose files…** in the game's right-click menu and **Choose files of X** in the palette. A game added from disk (FR-65) has none. The action is disabled, with the reason as a tooltip, while the game moves (FR-72).
  - **Rows.** The checklist of the add dialog (B3) reopens on the game: the files the game holds are ticked and the files left out when it was added are unticked, grouped by real file (`· N parts`, `optional`). Every game added from links remembers the links the user left out; the per-file **Remove** does not record a left-out link.
  - **Page re-read.** Only a game whose origin is a page (a post URL or a paste URL) is re-read, once, when the checklist opens, with the same parse as the add dialog (FR-58 cache). Any file the page lists that the game neither holds nor has left out appears as an unticked row; a link that another game already holds is not shown, because the queue already refuses it as a duplicate. While it runs the list shows the known rows and a muted `Reading the post…`; a failure keeps the known rows and shows `Could not read the post; showing the files this game knows.` A pasted-links or text-file game with nothing left out shows `Files left out before this version were not recorded.` and makes no request. Rows found only by the re-read do not enable Apply; they are saved as left out together with the next real change.
  - **Apply and confirm.** The footer has `Back` and the primary `Apply`, whose label states the change (`Add 2 files`, `Remove 3 files`, `Add 2 · Remove 3 files`). It is disabled when nothing changed, or when no file would remain, with `At least one file must stay. To remove the game, use Remove.` When the change removes held files, a confirm dialog opens first: `Remove 3 files?`, `They will be deleted from disk permanently.`, the names of the files (at most 8, then `and N more`) and, when known, the size already downloaded in decimal units (for example `1.2 GB already downloaded`). Its buttons are `Cancel` (focused, returns to the checklist unchanged) and `Delete files` (danger style). A change that only adds files needs no confirmation. Nothing is deleted before the confirmation.
  - **One command.** The whole change is one queue command: every check (game exists, not a local game, not moving, removed files belong to the game, at least one file remains, added links are no duplicates) runs before anything changes, so it is refused as a whole or applied as a whole and saved once. Removed files go through the normal removal with deletion: a running file is stopped first, the file leaves the game at once, and the deletion of its `.part` and finished file runs in the background, best effort, a failure being logged. Added files start paused and then start as with **ADD LINKS** (a scheduled game waits for its window); extraction is reset as for any file change. Unpacked game output is never deleted. On success the checklist closes; on refusal its message shows in the checklist, which stays open.
  - **Stored data.** Each game stores its left-out links (`left_out` in `state.json`), written only when not empty, so old files load unchanged and no schema version changes. A stored link that no longer parses, or that is a file of any game, is dropped on load with a warning that does not print the link. Links are matched by their file id, never by filename. A left-out link never counts as a duplicate for another game.

## 6. Non-functional requirements

- **NFR-1 Platforms.** Windows 10/11 x64 and Linux x64 (WebKitGTK 4.1). The code builds on both from day one, and paths use `std::path`.
- **NFR-2 Robustness.** A crash or power loss at any point loses at most about 1 second of state and never corrupts the state file or produces a false "Done".
- **NFR-3 Responsiveness.** The UI stays interactive with 50 games and 1,500 files in the queue. The backend sends small, coalesced events.
- **NFR-4 Code quality.**
  - `cargo fmt` is clean, and `cargo clippy -- -D warnings` passes.
  - No `unwrap()` or `expect()` outside tests and the startup code, where a panic is acceptable.
  - Errors use `thiserror` in library code and are converted to user-facing messages in one place.
  - Logging uses `tracing`, with logs written to the app-data folder.
- **NFR-5 Readability first.** Code is written for a Rust learner:
  - Explicit types where they help.
  - Small functions.
  - Module-level `//!` doc comments that say what the module is for.
  - No clever macros.
  - A crate is not added when a few lines of std would do.
- **NFR-6 Testing.**
  - Pure logic (link parsing, name suggestion, state machine, Range/resume decisions, backoff) has unit tests.
  - The download engine is tested against a local mock HTTP server (`wiremock`) for: resume with 206, server ignoring Range (200), 416, mid-stream disconnect, and size mismatch.
  - The resolver is tested manually against the real site, with the results recorded in the guide.
- **NFR-7 Privacy.** No telemetry. The only network traffic goes to `fuckingfast.co` and its download hosts. The exceptions are the FitGirl pages: page import (B2) contacts `fitgirl-repacks.site` and `paste.fitgirl-repacks.site` only when the user puts such a URL in the add box, and browsing (B8) contacts `fitgirl-repacks.site` (search and posts) and the picture hosts those posts name, only after the user opens the Browse view, searches, opens a post or scrolls to a picture. Every one is checked against the page allowlist or the picture rule (FR-2a). A paste's id and key, a post's path, a search query and a picture address never appear in a log line; logs carry the host only. A further exception is one update check to GitHub at start (B16), and the update download after the user presses **Update**; logs carry the version, never a URL with a query.

## 7. Architecture and stack

**Stack (owner-approved):** Rust (stable), Tauri 2, Svelte 5 + TypeScript (Vite), `tokio`, `chromiumoxide`, `reqwest`, `scraper` (HTML parsing for the FitGirl post view, B8).

```
┌──────────── Svelte UI (src/) ────────────┐
│  stores ← Tauri events   invoke() → cmds │
└───────────────┬──────────────────────────┘
                │ Tauri IPC (commands + events)
┌───────────────▼──── src-tauri/ ──────────┐
│ commands.rs   thin layer: validate, call │
│ queue/        Game, File, state machine, │
│               scheduler (slots, retries) │
│ resolve/      LinkResolver trait,        │
│               ChromeResolver (CDP)       │
│ download/     HttpFetcher trait, reqwest │
│               impl, .part/resume/verify  │
│ store/        JSON persistence, settings │
│ links.rs      parse/validate/name suggest│
│ error.rs      typed errors               │
└──────────────────────────────────────────┘
```

- **Concurrency model.**
  - One `QueueManager` task owns all state, receives commands over an `mpsc` channel, and emits events.
  - Each download runs as its own tokio task.
  - One `ResolverWorker` task serializes resolutions.
  - There are no shared `Mutex`es across the app. This is deliberate: it is the easiest model to reason about and to explain in the guide.
- **Traits** (`LinkResolver`, `HttpFetcher`) exist so that the experiments in §10 can swap implementations without touching the queue.
- **Indicative crates:**
  - `tauri` 2 with plugins `single-instance`, `notification`, `dialog`, `opener`.
  - `tokio`, `tokio-util`, `chromiumoxide`, `reqwest` (`rustls-tls`, `stream`, `cookies`).
  - `serde`, `serde_json`, `url`, `percent-encoding`, `uuid`.
  - `directories`, `thiserror`, `tracing`, `tracing-subscriber`, `tracing-appender`.
  - Dev only: `wiremock`.
  - Each crate is justified in the guide when it is added.

**Repo layout:**
- `src-tauri/` — the Rust code.
- `src/` — the Svelte code.
- `docs/requirements/`, `docs/specs/`, `docs/plans/`.
- `CLAUDE.md`
- `guide.html` — gitignored.

## 8. UI requirements

The visual direction is locked: **"A + B" mockup (owner)**. The mockups are kept in `.superpowers/brainstorm/` (gitignored).

- **Layout.** A left sidebar lists the games. Each entry shows a small cover tile, the name, a one-line status and a 2px progress bar. A dashed "+ Paste links" button sits at the bottom of the sidebar.
- **Main panel, for the selected game:**
  - Cover art fades in behind a large condensed title, in uppercase.
  - A thick progress bar shows `done / total GB`, time left and percentage.
  - Primary buttons: Pause/Resume, Open Folder, Remove.
  - The file list below shows each file's name, a thin bar, and its percentage or status.
- **Header.** The top-right shows global download speed and Settings.
- **Palette** (changed 2026-11-24 by `docs/specs/2026-11-24-ui-library.md`, owner):
  - Background: near-black `#0a0c0d`, with a sidebar of `#07080a`.
  - **Each game has its own colour**, used for its identity on large surfaces (cover, cover fade, glow, selection stripe, primary button). Phase 1 derives it from the game's name; later it comes from the game's cover image.
  - **A fixed set of status colours** marks state on small marks (dots, file bars, status words): teal `#7fd6c2` downloading, violet resolving, blue queued, grey paused, green done, red failed.
  - Amber `#e0a84a` is reserved for "waiting for you", and the muted red for errors only; game colours avoid both hues.
  - No gradients, except the cover-art fade and a single subtle radial glow.
- **Type.**
  - A condensed display face for titles and buttons, for example Rajdhani or Barlow Condensed.
  - A neutral sans for body text, for example Inter.
  - Tabular numbers for all figures.
  - Fonts are bundled locally, with no CDN.
- **Cover art in Phase 1** is a generated pattern based on the game's name. Real art is a later phase.
- **"Waiting for you" state:**
  - The sidebar entry turns amber.
  - The main panel shows one sentence and a "Show browser" button.
  - An OS notification is sent.
- **Motion.** Up to 300 ms, game-feel allowed: panel slide, selection glow, bar smoothing, completion flash and staggered entry. One ambient sheen loop is allowed on active bars only. Everything is off under `prefers-reduced-motion`. Details: `docs/specs/2026-11-26-ui-polish.md`.
- **Keyboard:**
  - `Ctrl+V` opens the paste dialog.
  - `Space` pauses or resumes the selected game.
  - `R` retries, and `Delete` removes.
  - Arrow keys move through the sidebar.
- **Accessibility.** WCAG AA contrast. Visible focus rings.
- **Design skill.** Each UI change is checked with the installed anti-slop design skill (§12) before it is committed.

## 9. The learning guide (mandatory)

- **File.** `guide.html` at the repo root, **gitignored, never committed (owner)**. It is self-contained (inline CSS, no CDN), dark, and readable in any browser.
- **Updated after every change.** Any change to code, config, dependencies or structure updates the guide in the same work step. A change is not "done" until the guide reflects it.
- **Audience.** An experienced programmer who is new to Rust.
- **Contents:**
  1. **Overview.** What the app does, the architecture diagram, and how a link becomes a file on disk (a step-by-step sequence).
  2. **Project map.** Every file and folder: what it is for and what it depends on.
  3. **Code reference.** For each module: every struct, enum, trait, function and method, and every notable field, constant and variable. For each, it covers what it is, why it exists, and its signature explained in plain words, including ownership, borrowing, lifetimes, `Result`/`?`, `async`, traits and generics as they appear.
  4. **Rust concepts.** A glossary that grows as concepts are first used, with each concept linked from the code that uses it.
  5. **Crates.** Every dependency: what it does, why it was chosen, and the alternatives considered.
  6. **Prior art vs FitGal-DL.** How the privately studied reference implementation does each part (resolving, Cloudflare, download, resume, retry, persistence), and what we do and why. This includes the experiments in §10 and their results. Since the guide is gitignored, naming the reference here is allowed.
  7. **Decision log.** Dated entries.
  8. **Changelog.** Dated entries, each linking to the sections it touched.
- **Layout.** A sticky table of contents, collapsible sections, syntax-highlighted code snippets, and cross-links. No code should be needed to read it.

## 10. Experiments (decided by building, not upfront)

These are deliberately left open. Each is a time-boxed spike, and its result goes into the guide and the decision log **(owner)**.

- **E1 — Resolver spike (first task of implementation).**
  - Run `ChromeResolver` against real links.
  - Confirm the `/go` + `Hx-Redirect` flow.
  - Find out how long the direct URL stays valid.
  - Find out whether cookies are needed on the download host, and whether the persistent profile avoids repeat clicks.
  - Find the markers for a removed file.
- **E2 — HTTP client fingerprint.** If `reqwest` downloads get 403 or a Cloudflare challenge, try `wreq` (Chrome TLS impersonation) behind `HttpFetcher`. **Not triggered by E1:** plain `reqwest` got `206` with no cookies and no User-Agent. Re-open it only if downloads start failing.
- **E3 — Embedded webview resolver.** Implement `LinkResolver` with a hidden Tauri window. This removes the need for an external browser on Windows (WebView2). It is unknown whether it works on Linux with WebKitGTK.
- **E4 — Segmented downloads.** Find out whether the download host allows multiple Range connections per file without being throttled. E1 input: one connection gave 0.25–0.55 MiB/s (about 0.3 MiB/s on a 6.5 MB read), and the host's `Content-Range` end is wrong (§3 "Ranges"), so segments are checked by byte count, not by that header. **First result (2026-12-04):** parallel Range requests are allowed, and the total speed grows with their number; see B18.

## 11. Phases (roadmap)

| Phase | Scope |
|---|---|
| **1 — Downloader** (this document) | Everything in §5–§9 |
| 2 — Extraction | 7-Zip/unrar detection, auto-extract a game when all of its parts are done, progress, cleanup option |
| 3 — Library and install (specified and built) | Install folder, executable detection, cover art, play time; checksum check and setup launch (B6, B7). Spec: `docs/specs/2026-11-26-library-install.md` |
| 4 — Launcher (specified and built) | Phase 3 already started games minimally through Wine/Proton. Phase 4 adds runner detection, per-game run settings (runner, own prefix, launch options) and the Dashboard (B5). Spec: `docs/specs/2026-11-26-launcher.md` |

Phase 1 must keep `Game` as the central entity, so later phases add fields and modules rather than migrations of concept. The state file carries a `schema_version`.

### 11.1 Backlog (owner, 2026-11-25; not yet specified)

Each item gets its own spec before any code. Phase placement is decided at spec time.

- **B1 — Where links came from.** Every game, and every file in it, shows a clear origin: the page or paste the links were taken from (for example the FitGirl page URL, a paste URL, a `.txt` file name, or "pasted by hand"). The origin is stored with the game, so the user can always tell which download belongs to what. Specified in `docs/specs/2026-11-25-link-origin.md`.
- **B2 — Import from a FitGirl page.** The user pastes a repack page link and the app collects its `fuckingfast.co` links.
  - The add dialog accepts three kinds of input **(owner, 2026-11-25)**: a FitGirl post URL, a `paste.fitgirl-repacks.site` paste URL, or `fuckingfast.co` links directly (today's behaviour). Inputs given together become one game when they fit together; what "fits" means is decided in the B2 spec.
  - **Only `https://fitgirl-repacks.site/…` is accepted** (with its `paste.fitgirl-repacks.site` link pages). Every other domain is rejected; look-alikes (`fitgirlrepacks.co`, `fitgirl-repacks.cc`, `fitgirl-repacks.website`, …) are fake sites **(owner)**.
  - Flow: open the page (for example `https://fitgirl-repacks.site/the-last-of-us-part-1/`) → under "Download Mirrors (Direct Links)", follow "Filehoster: FuckingFast" → a paste page opens (for example `https://paste.fitgirl-repacks.site/?<id>#<key>`) listing every `fuckingfast.co` link under "Download links" → those links feed the normal batch parser (FR-1–FR-4), with the page as the origin (B1).
  - The paste page decrypts its content in the browser using the key after `#` (the key never reaches the server). How the app reads it, through the CDP browser or by decrypting itself, is an experiment for the spec.
  - B2 widens NFR-7: traffic to `fitgirl-repacks.site` and `paste.fitgirl-repacks.site` is allowed, and only when the user imports a page.
  - **Specified and built.** Spec: `docs/specs/2026-11-25-fitgirl-page-import.md`. As implemented: the add box takes a post URL, a paste URL and `fuckingfast.co` links in any mix. The post's HTML is read for its links, and the paste is decrypted in Rust (not through the CDP browser). Inputs that share one release make one game. Otherwise the add flow groups them per page, and B3 (below) shows one review screen for all the games instead of a separate confirmation. Each game stores the page as its origin (B1). The page allowlist is separate from the download allowlist (FR-2a), so a page host is never accepted as a download link.
- **B3 — Selective download.** Before anything starts, a large, clear screen lists every real file of the batch (a file of several pieces is one row with its piece count; no URL line) with a checkbox (checked by default), showing the file name prominently. Only checked files are added.
  - **Specified and built.** Spec: `docs/specs/2026-11-26-selective-download.md`. As implemented: the review screen replaces the old **Add N games?** confirmation and works for every add path (links, a post URL, a paste URL, a `.txt` import, several games from one input). Every file starts checked. **Select all** and **Select none** are always there, and **Skip optional files** appears only when the batch has optional files. Only checked files are sent to `add_game`; a game with no checked file is not created, and nothing is added when none is checked. No sizes are shown, because none are known without a network call. A single file in a single game skips the screen and is added at once. FR-73 now lets the user change a game's files later, and the files left out are remembered.
- **B4 — Scheduled downloads (owner, 2026-11-25).** The user sets a time window, for example 00:00 to 05:00. Downloads assigned to the schedule start automatically when the window opens and pause automatically when it closes, so the app can be left running unattended.
  - The user chooses which downloads belong to the schedule and which start immediately. Downloads not in the schedule behave as today.
  - A scheduled download outside its window shows its own status, "waiting for schedule", distinct from paused and queued.
  - Decided at spec time: whether the choice is per game or per file, whether there is one window or several, days of the week, windows that cross midnight, what happens when the app starts inside a window, and sleep and wake behaviour.
  - **Specified and built.** Spec: `docs/specs/2026-11-26-scheduled-downloads.md`. As implemented: the choice is **per game** (a switch in the add dialog and in the focus panel). There is **one window** with a set of weekdays, in local wall-clock time; a window belongs to the day it starts on, and one that crosses midnight (22:00 to 05:00) is supported. A window whose start equals its end, or with no day selected, **never opens**, and Settings says so. When the window opens, waiting files start; when it closes, running files stop, keep their `.part` and show **waiting for schedule**. A user pause always wins. If the app starts inside the window, files of scheduled games that were running or waiting start by themselves (the opt-in exception to FR-23); outside it they wait. The queue re-reads the wall clock about four times a second instead of setting timers, so sleep, wake and DST changes correct themselves. Switching the window off globally turns waiting files into `Paused`; switching a game's flag off makes its waiting files start now.
- **Test data limit (owner).** No test session downloads more than 100 MB, and no test download runs without the owner's explicit permission. Import tests (B2) fetch pages only.
- **B5 — Dashboard (owner, 2026-11-26).** A page showing every game as a card in a Steam-like grid, with cover art and hover animations. A card can launch its game. Only installed games are playable; a game that is still downloading or extracting is shown but not launchable.
  - **Specified and built.** Spec: `docs/specs/2026-11-26-launcher.md`. As implemented: the Dashboard is a third view next to the library and Settings, with portrait cover cards, hover and focus animations, and **Play** on the card. Requirements: FR-49–FR-53.
- **B6 — Ready to install (owner, 2026-11-26).** After extraction, the app runs the repack's MD5 check using the files in the repack's MD5 folder. When the check passes, the game shows a **Ready to install** state with a button that starts `setup.exe` (through Wine or Proton on Linux) and then hands over to the user, who runs the installer.
  - **Specified and built.** Spec: `docs/specs/2026-11-26-library-install.md`. As implemented: the app reads the `.md5` lists itself and hashes the files with a progress bar and a cancel button; it never runs the repack's own checkers. The check starts after an extraction finishes (setting, default on) and by **Check files**, never at app start. A missing `fg-optional-*` file is skipped. A failed check still offers **Install anyway**, and a game with no list is **Ready** with a note that the files were not checked. **Launch setup** runs `setup.exe` directly on Windows, and on Linux through a Proton folder from Settings or else `wine64`/`wine`, in an app-owned prefix. Exit code 0 means installed. Requirements: FR-37–FR-48.
- **B7 — Game start detection after install (owner, 2026-11-26).** How the app learns what to start once the game is installed. Two candidates: the user picks the executable per game, or the app detects the Windows Start-menu shortcut the installer created. The choice is made in that item's spec.
  - **Specified and built.** Spec: `docs/specs/2026-11-26-library-install.md`. As implemented: the executable is a **per-game stored choice, pre-filled by scanning the install folder**; Start-menu shortcut detection is not built (a `.lnk` inside a Wine prefix needs a parser and a runner-specific path). After a successful setup the app looks for the new folder in the usual program folders (or the prefix's `drive_c`) and ranks the `.exe` files in it. The user can always change the folder or the executable. **Play** starts the program and counts play time. A game can have a cover image. Library data is in `library.json`, not `state.json`.
- **B8 — FitGirl search and browse (owner, 2026-11-26).** An in-app search of `fitgirl-repacks.site`. Results appear as game-style cards (cover, title, size, genres and companies, repack info), all parsed from the FitGirl page itself. Opening a result shows the whole page content (description, screenshots, repack features, file list) formatted natively in the app. A **Download** button imports the page's `fuckingfast.co` links straight into the queue, reusing the B2 page import. When the page has no `fuckingfast.co` links, the app shows an error instead of the button. It lives in or next to the Dashboard (B5), and is bound by FR-2a (only the page allowlist is fetched).
  - **Specified and built.** Spec: `docs/specs/2026-11-27-fitgirl-browse.md`. As implemented: a **Browse** entry under Dashboard in the sidebar (also in the collapsed rail) opens a view of the site's latest repacks with a search box. The search reads the site's WordPress REST route (the same search as `/?s=`, one request for ten posts with their full body, which carries the cover and facts the HTML results page lacks). Cards show cover, title, repack size, genres and company, with **Load more** paging. A card opens a native post page (facts, description, repack features, screenshots, file list); **Download** opens the add dialog with the post URL, so B2 import and the B3 review screen run unchanged. Requirements: FR-56 to FR-58.
- **B9 — Header pause/resume icons (owner, 2026-11-27).** The top-right **Pause all** and **Resume all** buttons get icons.
  - **Specified and built.** Spec: `docs/specs/2026-11-27-header-icons.md`. As implemented: inline icon plus the visible label on all three header buttons (Settings too, for consistency).
- **B10 — Game covers come from the FitGirl page (owner, 2026-11-27).** A game added from a FitGirl page uses that page's picture as its cover wherever a cover shows (sidebar tile and its collapsed rail, the focus panel, the Dashboard card), and it appears without restarting the app.
  - **Specified and built.** Spec: `docs/specs/2026-11-26-launcher.md` §8 items 1, 4 and 5. Requirements: FR-54.
- **B11 — UX feedback round (owner, 2026-11-27).** Navigation, menus, Browse lists, select mode, the add dialog, the game panel and settings, from the owner's first full use of the app: two named places as top-bar tabs with the app opening on My games; an app-drawn right-click menu; Browse tabs for the site's top lists with skeletons and visible sizes; search in relevance order; a SELECT mode with bulk Remove; an add dialog that starts clean from Browse and shows one block per game with cover and size estimate; popups that close on an outside click, back arrows and tooltips; a game panel in action zones with labelled switches; tabbed settings with Wine & Proton on Linux only.
  - **Specified and built.** Spec: `docs/specs/2026-11-27-ux-feedback.md`. As implemented: the top bar has **MY GAMES** and **BROWSE FITGIRL** tabs and the speed readout sits at its right; Browse has the tabs Latest, Top today, Top this week, Top 50 this month and Top 150 this year, with size and rank chips; the add dialog shows one block per game with its cover and size, and the size text is rounded to whole bytes; Settings has tabs; the right-click menu for a file puts Remove… last after a separator. Requirements: FR-53, FR-55 to FR-64, and FR-2a for the list pages.
- **B12 — Repack files (owner, 2026-11-27).** A game's file list shows the files the FitGirl post is made of, not the raw `.partN.rar` pieces: on the Browse post page, in My games (a file of several pieces is a collapsible group) and in the add dialog's file chooser.
  - **Specified and built.** Spec: `docs/specs/2026-11-27-palette-and-repack-files.md` §4.1 to §4.3 and §4.5. As implemented: the Browse post page lists the post's real files (parts count, kind word, note from its Selective Download list); My games folds a file of several pieces into a collapsible group with combined progress, speed and status; the add dialog's file chooser lists real files, one row per file with its piece count.
- **B13 — Global palette (owner, 2026-11-27).** `Ctrl+K` (`⌘K` on macOS) opens one search box from anywhere to find a game, run an app action, run a per-game action (Play, Open folder, Pause, Resume) or search FitGirl for the typed text; a `Search` control at the right of the top bar opens it too.
  - **Specified and built.** Spec: `docs/specs/2026-11-27-palette-and-repack-files.md` §4.4. As implemented: `Ctrl+K` / `⌘K` opens the palette from anywhere, and a **Search** control at the right of the top bar (icon only with its key cap when the bar is narrow) opens it too.
- **B14 — Cover loading shimmer (owner, 2026-11-27).** A cover or screenshot that is still loading shows a soft light band sweeping across its stripe cover, so it reads differently from a game with no image; reduced motion shows the stripes dimmed instead.
  - **Specified and built.** Spec: `docs/specs/2026-11-27-palette-and-repack-files.md` §4.6. As implemented: a shimmer band sweeps over covers and screenshots that are still loading; with reduced motion the stripes are dimmed instead.
- **B15 — Existing games and folder scan (owner, 2026-11-27).** Games already installed on disk can be added to My games by their `.exe`, by scanning a folder for games, or by dropping either on the window, and play like any installed game; a **Look up** button can ask Steam for the exact launch program.
  - **Specified and built.** Spec: `docs/specs/2026-11-27-local-games.md`. Requirements: FR-2a (Steam hosts, click-only), FR-65 to FR-69. Windows Start-menu `.lnk` discovery is left for later.
- **B16 — In-app updater (owner, 2026-12-03).** The app checks GitHub for a newer signed release at every start, asks the user, downloads it with visible progress and installs it, without losing downloads in progress, the queue or the library.
  - **Specified.** Spec: `docs/specs/2026-12-03-in-app-updater-design.md`. Requirements: FR-2a (Updates), FR-23 (exception), FR-58, NFR-7, FR-71. Windows is verified by the owner on the first signed release after v0.1.2.
- B1–B4 are bound by FR-2a: nothing outside the trusted-domain allowlist is fetched.
- **B17 — Move a game's folder (owner, 2026-12-03).** An existing game's folder can be moved to another place, often another drive, taking everything on disk with it (finished files, `.part` progress, extracted output, anything else in the folder) without loss of data.
  - **Specified.** Spec: `docs/specs/2026-12-03-move-game-folder-design.md`. Requirements: FR-21, FR-64, FR-72.
- **B18 — Faster downloads through parallel streams (owner, 2026-12-04).** The host limits each request, not the line, so the app should run more requests at once. This is the E4 experiment turned into a feature: split one file into several Range requests (segments) and add the resolve look-ahead from C1, so a freed slot no longer sits idle for the seconds a resolve takes.
  - **Why.** The owner saw running downloads speed up for a few seconds each time a slot freed and the next file resolved. The cause: one download fewer was sharing the host's capacity during the resolve. The fix is to use that spare capacity all the time.
  - **Measured (2026-12-04, `dl.fuckingfast.co`, 3 resolved links, 20 s per test, 2 runs in opposite order, ~177 MiB in total).** Every Range request at a non-zero offset answered `206`, also with 6 concurrent requests on the same direct URLs.

    | Streams | HTTP/2, one shared connection | HTTP/1.1, one connection each |
    |---|---|---|
    | 1 | 0.97 / 0.55 MiB/s | 0.24 / 0.18 MiB/s |
    | 3 | 2.00 / 1.06 MiB/s | 1.10 / 1.28 MiB/s |
    | 6 | 1.88 MiB/s | 1.64 MiB/s |

  - **Findings.**
    - The total grows with the number of streams: about 0.3 MiB/s per stream at 6, up to about 2 MiB/s in total. At 6 streams each stream gets a bit less, so part of the limit is shared.
    - HTTP/1.1 is **not** faster. With one stream it was slower in both runs. The app keeps reqwest's default (HTTP/2), and switching protocol is rejected as a remedy.
    - During both runs the running app was downloading too, about 0.35 MiB/s, so these numbers are rough.
  - **Open for the spec.** How many segments per file; the minimum segment size; a total stream cap across files (slots × segments); how each segment is checked by byte count (the host's `Content-Range` end is wrong, §3 "Ranges"); resume state for segmented `.part` files; whether a direct URL can be used for many segments for the whole download, or must be resolved again; and whether the look-ahead can hold a resolved URL until the slot frees up without it expiring.

## 12. Development process and tooling

- **Loop.** Requirements (this doc) → specs (`docs/specs/`, one per feature slice) → plan → implement with TDD → review → update the guide → commit. Repeat.
- **Instruction files (all gitignored, never in the repo) (owner).**
  - `CLAUDE.md` holds the project rules, the guide-update obligation, code-style rules, commands, and the location of the private reference and its notes.
  - `AGENTS.md` is a symlink to `CLAUDE.md`.
  - `.claude/`, plus the per-agent folders and files that graft, graphify and the skills add (for example `.trail/`, `.mcp.json`, `graphify-out/`).
- **Tools to install (after approval):**
  - **graft** (`@trailhq/trail-code`, `trail init`, solo mode): a code map for the agent.
  - **graphify** (`uv tool install graphifyy` + `graphify install`): a knowledge graph of the code and docs.
  - **Token-saving:** the `caveman` skill for terse agent chat. The guide, docs and code comments are exempt and keep full prose.
  - **Anti-slop UI:** `impeccable` (pbakaus), chosen because it targets app UI with critique/audit and a slop detector. `hallmark` is landing-page oriented, so it was not picked **(builder call)**.
- **System prerequisites.**
  - **Linux:** `webkit2gtk-4.1`, `libappindicator-gtk3`, `librsvg`, plus Chrome or Chromium for the resolver.
  - **Windows:** WebView2 (preinstalled), MSVC build tools.
- **Git.** Conventional commit messages. The following are never committed:
  - all agent instruction files and tool folders listed above
  - `guide.html`
  - `.superpowers/`
  - anything from the private reference

  A pre-commit hook rejects any staged change that names the reference.

## 13. Phase 1 acceptance

1. Paste 14 real FitGirl part links, and they become one named game whose folder holds 14 correctly sized files with no `.part` leftovers.
2. After at most one Cloudflare click at the start, the whole game finishes with the user away from the machine.
3. Kill the app mid-download (`kill -9` or Task Manager), restart, and press Resume. Every file continues from its `.part` length, and the final sizes are correct.
4. Pull the network for 30 seconds mid-download. Files go to `Retrying`, recover on their own, and none are marked `Done` early.
5. A removed or invalid link shows `Failed: file removed` and does not block the rest of the game.
6. All of the above works on Windows 11 and on CachyOS.
7. `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test` and `pnpm check` all pass.
8. `guide.html` documents every Rust item in `src-tauri/src`.

## 14. Risks

| Risk | Mitigation |
|---|---|
| fuckingfast changes its flow (endpoint, headers) | The resolver is isolated behind a trait. E1 records the observed protocol in the guide, so a change can be diffed against it. |
| Cloudflare flags the user's IP or VPN, so clicks are needed often | The `WaitingForUser` state shows a clear message and a notification. The guide notes that VPNs make this worse. |
| `chromiumoxide` lags behind Chrome versions | Pin the version. E3 is a fallback. |
| WebKitGTK quirks in the Tauri UI on Linux | Test on CachyOS every milestone. Keep CSS simple. |
| The learning goal slows delivery | Accepted. Readability beats speed in this project. |

## 15. Clarifications from the builder review (all builder calls)

- **C1 — Slot before resolve.** The scheduler reserves a download slot first, then asks the resolver for that file's URL, then downloads immediately. Resolved URLs never sit waiting for a slot. If E1 shows that resolving is slow compared with downloading, a look-ahead of one file may be added as a spec change.
- **C2 — A click blocks all resolving, by design.** Cloudflare challenges the browser session, not a single link, so skipping to the next link would not help. While the resolver is in `WaitingForUser`, other queued files stay `Queued`. Files already downloading continue. The game shows "Waiting for you". Pausing or removing the waiting file releases the resolver.
- **C3 — Download fallback ladder.**
  1. `reqwest` with cookies taken from the browser via CDP `Storage.getCookies` (chromiumoxide `Browser::get_cookies`; all domains, including `cf_clearance`), sent per host, plus the browser's User-Agent.
  2. `wreq` (E2).
  3. **E5:** let the browser download the file itself (CDP `Browser.setDownloadBehavior`). If all three fail, this goes back to the owner.
- **C4 — Window placement on Wayland.** The off-screen position is set with `--window-position` / CDP `Browser.setWindowBounds`. If the compositor ignores it, the solver window stays visible but small and behind the app window. "Show browser" raises it. **E1 result (CachyOS, Hyprland):** the compositor tiles the window on-screen under both native Wayland and XWayland, so off-screen placement does not work there; raising works. On tiling compositors the app should expect the window to be visible and say why it is there.
- **C5 — Size rules.**
  - A known total size is required to mark a file `Done`. The first response that reports a total stores it in `bytes_total`, and later responses must agree with it, otherwise `SizeMismatch`.
  - If no total is ever reported, the file is marked `Done` on a clean end of stream, with a warning in the log. This is not expected for this host.
  - Corruption inside a file with the correct size can't be detected in Phase 1. Phase 2 extraction will surface it (`7z t`).
- **C6 — Game status precedence.** Shown from highest precedence: `WaitingForUser`, then `Downloading`/`Resolving`, then `Retrying`, then `Failed`, then `Paused`, then `Queued`, then `Done` (all files done).
  - Example: if some files have failed and none are active, the game shows "N failed".
  - The game's Resume button queues every `Paused` and `Failed` file, which counts as a retry for the `Failed` ones.
- **C7 — Browser lifecycle.**
  - The profile is a dedicated FitGal-DL profile, never the user's own Chrome profile.
  - The browser runs on a random debugging port. The app saves its PID to `browser.pid` in app-data.
  - On startup, if that PID is still alive and is a Chromium-family process, it is killed before launching. A leftover `SingletonLock` is removed.
  - The browser is closed when the app quits.
- **C8 — Collisions.**
  - Two games may not share a folder: the add dialog rejects a folder that's already in use.
  - If a file's final name already exists on disk at add time, it is adopted when its turn comes: the server is asked for the bytes after it. A matching total means `Done` without downloading, a shorter file resumes, and a longer one fails with `SizeMismatch`. A failed attempt gives the file its own name back.
  - If the app crashes after the `.part` rename but before the state save, startup finds the final file, sees its size equals `bytes_total`, and marks it `Done`.
