<div align="center">

<img src="src-tauri/icons/128x128@2x.png" width="112" alt="FitGal-DL icon">

# FitGal-DL

**A download manager for FitGirl repacks. It downloads them directly from `fuckingfast.co`, so you need no torrent client.**

Paste a post link and it fetches every part, resumes what breaks, then extracts, checks and installs the game. Windows and Linux.

[![Website](https://img.shields.io/badge/website-fitgal.senuka.dev-7fd6c2?style=flat-square)](https://fitgal.senuka.dev/)
[![Release](https://img.shields.io/github/v/release/senuka-b/FitGal-DL?style=flat-square&color=7fd6c2&label=release)](https://github.com/senuka-b/FitGal-DL/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/senuka-b/FitGal-DL/ci.yml?branch=develop&style=flat-square&label=CI)](https://github.com/senuka-b/FitGal-DL/actions/workflows/ci.yml)
[![Downloads](https://img.shields.io/github/downloads/senuka-b/FitGal-DL/total?style=flat-square&color=e0a84a)](https://github.com/senuka-b/FitGal-DL/releases)
![Platforms](https://img.shields.io/badge/platform-Windows%20%7C%20Linux-0a0c0d?style=flat-square)
<br>
![Rust](https://img.shields.io/badge/Rust-stable-b7410e?style=flat-square&logo=rust&logoColor=white)
![Tauri](https://img.shields.io/badge/Tauri-2-24c8db?style=flat-square&logo=tauri&logoColor=white)
![Svelte](https://img.shields.io/badge/Svelte-5-ff3e00?style=flat-square&logo=svelte&logoColor=white)
![TypeScript](https://img.shields.io/badge/TypeScript-strict-3178c6?style=flat-square&logo=typescript&logoColor=white)

<br>

<img src="docs/screenshots/my-games.webp" alt="My games: the library grid with covers, play time and download status" width="900">

</div>

---

## Why

FitGirl posts usually offer a torrent and a set of direct links on `fuckingfast.co`. The direct links mean no torrent client, no seeding and no port or VPN setup. The catch is the clicking: a repack is 20 to 100 `.partNN.rar` files, each link sits behind its own Cloudflare page, each file comes over one slow connection, and a dropped transfer can mean starting that file again.

FitGal-DL treats the whole batch as one game. It resolves every link, downloads several files at a time, resumes after a crash or restart, then extracts, checks the MD5 lists and installs the result. If you already seed torrents and like it, you don't need this.

## Features

**Downloading**
- **One batch = one game.** Paste links (plain text, bullets or HTML), a FitGirl post URL, or a `paste.fitgirl-repacks.site` link. Inputs that belong together become one game folder.
- **Pick what you need.** A review screen lists the real repack files (a file of several parts is one row), with *Skip optional files* for `fg-optional-*` extras.
- **Cloudflare handled for you.** Links are resolved through your installed Chromium-family browser over the DevTools protocol (on Windows: Chrome, then Edge, then Brave, and Edge ships with Windows); when a check needs a human, the game says *waiting for you*.
- **Robust transfers.** Resume with HTTP ranges, size checks, retries with backoff, crash-safe state (a power cut never produces a false *Done*), 1–8 files at once, adjustable live.
- **Scheduled downloads.** Give a game to a nightly window (for example 01:00–07:00, crossing midnight is fine) and it starts and pauses itself.

**After the download**
- **Extraction** with 7-Zip or unrar/UnRAR (7-Zip on `PATH` or in `Program Files\7-Zip` on Windows, `7z`/`7zz` on Linux), password prompts, and optional archive cleanup.
- **MD5 check** of the repack's own lists with progress and cancel, then **Ready to install** runs `setup.exe`: directly on Windows, through Wine or Proton on Linux.
- **Library and launcher.** Executable detection, Play, play-time tracking, covers taken from the FitGirl page, and per-game run settings (runner, own prefix, launch options). Games start natively on Windows; on Linux, Proton and Wine are detected automatically.
- **Bring your existing games.** Add games already on disk by their `.exe`, by scanning a folder, or by dropping either on the window. *Look up* can ask Steam for the right launch program. Their folders are never written or deleted.

**Finding games**
- **Browse FitGirl** inside the app: Latest, Top today, Top this week, Top 50 this month and Top 150 this year, plus search. Post pages are rendered natively (facts, description, screenshots, file list) with a **Download** button.
- **Ctrl+K palette** to jump to a game, run an action or search FitGirl from anywhere.

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/game-page.webp" alt="A game page: big title over the faded cover, progress, actions and the repack file list"></td>
    <td width="50%"><img src="docs/screenshots/browse.webp" alt="Browse FitGirl: latest repacks as cover cards with sizes"></td>
  </tr>
  <tr>
    <td><b>Game page.</b> Progress, speed, schedule and extraction switches, and the file list grouped by repack file.</td>
    <td><b>Browse FitGirl.</b> Latest and top lists, search, sizes at a glance.</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/post.webp" alt="A FitGirl post rendered natively with a Download button"></td>
    <td><img src="docs/screenshots/palette.webp" alt="The Ctrl+K palette listing actions and games"></td>
  </tr>
  <tr>
    <td><b>Post page.</b> The repack page rendered natively, with one-click Download.</td>
    <td><b>Ctrl+K palette.</b> Games, actions and FitGirl search in one box.</td>
  </tr>
  <tr>
    <td colspan="2" align="center"><img src="docs/screenshots/add-existing.webp" alt="Add existing game: a scanned folder with one row per game" width="70%"></td>
  </tr>
  <tr>
    <td colspan="2" align="center"><b>Add existing games.</b> Scan a folder, pick each game's program, or ask Steam with <i>Look up</i>.</td>
  </tr>
</table>

## Install

Download the latest build from **[Releases](https://github.com/senuka-b/FitGal-DL/releases/latest)**:

| Platform | File |
|---|---|
| Windows 10/11 x64 | `FitGal-DL_<version>_x64-setup.exe` (NSIS installer) or `FitGal-DL_<version>_x64_en-US.msi` |
| Linux x86_64, any distro | `FitGal-DL_<version>_amd64.AppImage` |
| Linux x86_64, Debian/Ubuntu | `FitGal-DL_<version>_amd64.deb` |
| Linux x86_64, Fedora/openSUSE | `FitGal-DL-<version>-1.x86_64.rpm` |

Builds are not code-signed yet. On Windows, SmartScreen may warn on first start: choose **More info**, then **Run anyway**. On Linux, install the `.deb` or `.rpm`, or mark the `.AppImage` executable.

### What it needs on your machine

Windows 10/11 and Linux are both primary targets with the same features.

| Needed for | Windows 10/11 x64 | Linux x86_64 |
|---|---|---|
| Resolving links | Chrome, then Edge, then Brave. Edge ships with Windows, so nothing extra is needed | A Chromium-family browser: Chrome, Chromium, Edge or Brave |
| Extraction | 7-Zip on `PATH` or in `Program Files\7-Zip` (also the x86 folder); for `.rar` only, `UnRAR.exe` or the WinRAR folder also works | 7-Zip (`7z`/`7zz`), or `unrar` for `.rar` only |
| Installing and playing | `setup.exe` and the games run natively | Wine or Proton (Steam's Proton installs are found automatically) |
| Runtime | WebView2 (preinstalled on Windows 10/11) | WebKitGTK 4.1 (preinstalled on most desktops) |

## Privacy

No telemetry, no accounts. The app talks only to `fuckingfast.co` and its download hosts, and to `fitgirl-repacks.site` / `paste.fitgirl-repacks.site` (plus the picture hosts posts name) when you import a page or open Browse. *Look up* contacts Steam only when you press it. Every request is checked against a fixed allowlist, and logs carry host names only.

## Build from source

Prerequisites: Rust (stable), Node.js 22+, pnpm, and the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS: on Windows, the Microsoft C++ Build Tools ("Desktop development with C++") and WebView2 (preinstalled on Windows 10/11); on Linux, the WebKitGTK 4.1 development packages.

```sh
git clone https://github.com/senuka-b/FitGal-DL.git
cd FitGal-DL
pnpm install
pnpm tauri dev      # run with hot reload
pnpm tauri build    # release bundles in target/release/bundle
```

Checks:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pnpm check && pnpm test
```

## How it is built

```mermaid
flowchart LR
  UI["Svelte 5 UI"] -- "Tauri commands / events" --> App["src-tauri<br/>(app shell)"]
  App --> Core["fitgal-core"]
  Core --> QM["QueueManager<br/>(one task owns all state)"]
  QM --> Res["LinkResolver<br/>(Chromium over CDP)"]
  QM --> Http["HttpFetcher<br/>(reqwest + rustls)"]
  QM --> Ext["Extraction<br/>(7-Zip / unrar)"]
  QM --> Lib["Library + launcher<br/>(Wine / Proton)"]
```

| Path | What lives there |
|---|---|
| `crates/fitgal-core` | The engine: link parsing, resolver, download engine, queue, persistence, extraction, library, launcher |
| `src-tauri` | The desktop app: Tauri commands, events, settings, platform glue |
| `src` | The Svelte 5 + TypeScript interface (plain CSS, no UI kit) |
| `docs/requirements`, `docs/specs`, `docs/plans` | Requirements, one spec per feature, and implementation plans |

One `QueueManager` task owns all state behind an `mpsc` channel, so there is no shared `Mutex` across the app. The resolver and HTTP client are traits, which keeps the download engine testable against a local mock server (206, 200-on-range, 416, mid-stream disconnect, size mismatch).

## Disclaimer

FitGal-DL is a download manager. It does not host, index or distribute any content, and it is not affiliated with FitGirl, `fuckingfast.co` or Valve. You are responsible for what you download and for following the laws where you live.

Game titles and cover art shown in the screenshots belong to their respective owners and appear only to illustrate the interface.
