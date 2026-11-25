# B1: Where links came from (link origin)

Status: draft for approval · Date: 2026-11-25 · Requirements: §11.1 B1 (bound by FR-2a, leaves room for B2 and B3)

## 1. Intent

Every game shows where its links came from, so the user can always tell which download belongs to what. Two facts are shown together:

- **Origin**: how the batch entered the app. In B1 it is either *pasted by hand* or *a `.txt` file* (with its name). B2 adds *a FitGirl page* (with its URL).
- **Release**: the FitGirl release name read from the links themselves, for example `The Last of Us - Part I` from `The_Last_of_Us_-_Part_I_--_fitgirl-repacks.site_--_.part01.rar`. It is how a hand-pasted batch can still be identified (owner: "obtain the name using the link itself").

Files belong to exactly one game and share its origin and release. The file list shows them once, for all its files.

## 2. Goals, non-goals, anti-goals

**Goals**
- G1. A new game stores its origin. The focus panel shows the origin and the release.
- G2. Games saved before B1 (no origin) still load, keep every other field, and show "origin not recorded".
- G3. The suggested game name comes from the first **tagged** file, not the first file (fixes the Last of Us batch, whose first link is `setup-FIXED.exe`).
- G4. The origin type has a clear place for B2's page variant. B3 can drop files before adding without touching the origin.

**Non-goals**
- Guessing the FitGirl page URL from the links. It can't be done: `RE4_Gold` lives at `/resident-evil-4-2023/`, and `Stellaris` lives at `/stellaris-galaxy-edition/`.
- A field where the user types a source URL.
- Page import, the page variant itself, and selective download (B2, B3). No unused code now.
- Clickable origins. B1 stores no URLs at all.

**Anti-goals**
- A saved file that an older build refuses, or a raised `schema_version` for an optional field.
- Any network request made because of an origin (FR-2a).
- Storing anything that can be worked out again from the files (the release).

## 3. Evidence: FitGirl filenames (sampled 2026-11-25)

About 100 posts from `fitgirl-repacks.site` (the newest 60, plus pages 60, 150, 300 and 450). Pages only were fetched; nothing was downloaded.

- The main archives are named `<Name>_--_fitgirl-repacks.site_--_` + `.rar` or `.partN.rar`, where N is written as `1`, `01` or `001`.
- In `<Name>`, spaces are `_`, a spaced dash is `_-_`, and most punctuation is dropped (`Ranger’s Path` → `Rangers_Path`, `BrokenLore: DON’T LIE` → `BrokenLore_DONT_LIE`). The name is often shorter than the page title (`Stellaris` for "Stellaris: Ultimate Bundle").
- Untagged files sit in the same batch: `fg-optional-*.bin`, `fg-optional-videos.partN.rar`, `setup-FIXED.exe`, `steam_api64.dll`. They can come first.
- Rarely, one post has two tagged names (`Phantom_Blade_Zero_CHANGED_SETUP_FILES_ONLY` next to 57 parts of `Phantom_Blade_Zero`). The first tagged file in paste order wins.
- Small repacks link one `fuckingfast.co` file straight from the post, with no paste page. This is recorded here for B2.

## 4. Approaches

| | Storage | Trade-off |
|---|---|---|
| **A (chosen by the owner)** | One optional `origin` on the game. The release is worked out from the filenames whenever it is shown | Nothing derived is saved; old files load unchanged; B3 needs nothing |
| B | An origin on every file | Allows mixed sources in one game, which nothing creates today. Repeats the same value up to 1,500 times |
| C | Like A, plus the release saved | Freezes the label at add time; saves data that can always be worked out again |

## 5. Design

### 5.1 Release name (`links.rs`, pure)

- `release_name(filename: &str) -> Option<String>`: `Some(name)` only when the filename contains the site tag (`_--_fitgirl-repacks.site_--_`, or the tag at the start). The name is cleaned exactly the way `suggest_name` does today: it strips `.rar`, `.partN` and the tag, then turns `_` into spaces and trims.
- `suggest_name` keeps its current behaviour for any single filename, so untagged names still give a suggestion.
- `parse_batch` suggests the release name of the first **accepted, tagged** row. If no accepted row is tagged, it falls back to `suggest_name` of the first accepted row (today's behaviour).
- `batch_release(filenames) -> Option<String>`: the release name of the first tagged filename in order. The view uses it (5.4).

### 5.2 Origin type (`queue/mod.rs`)

```rust
/// How a game's links entered the app.
pub enum Origin {
    /// Typed or pasted into the add dialog (including Ctrl V and pasted HTML).
    Pasted,
    /// Read from a `.txt` file; `name` is the file's name, not its path.
    TextFile { name: String },
    // B2 adds: Page { url: Url }, checked with trust::check_trusted before it is stored.
}
```

- Serialized with `#[serde(tag = "kind", rename_all = "snake_case")]`, which gives `{"kind":"pasted"}` and `{"kind":"text_file","name":"tlou.txt"}`. The same shape goes to the UI and to `state.json`.
- `Game` gets `origin: Option<Origin>`. `None` means "not recorded" (a game saved before B1). It is never created for a new game.
- The `TextFile` name is checked at the command boundary. It is trimmed, must not be empty, and keeps at most 255 characters. Any path part is dropped: only the final component is kept, with both `/` and `\` treated as separators.

### 5.3 Persistence (`store/state_file.rs`)

- `StoredGame` gets `#[serde(default, skip_serializing_if = "Option::is_none")] origin: Option<StoredOrigin>`. `StoredOrigin` mirrors `Origin`, like the other `Stored*` types, so the file format stays apart from the in-memory types.
- `SCHEMA_VERSION` stays `1`. The field is optional and additive.
  - An old file loads with `origin: None`.
  - A new file read by an older build loads too, because unknown fields are ignored. That older build drops the origin on its next save. This is accepted: there are no released older builds in use.
- An unknown `kind` in a saved origin must not lose the game. It loads as `origin: None` with a `warn!` log. This protects a newer file's B2 variant from wiping the game when an older build reads it. It is done by deserializing the field leniently, not by refusing the file.

### 5.4 Queue and commands

- `Command::AddGame` and `QueueHandle::add_game` take `origin: Origin`. The manager stores it on the new `Game`.
- `GameView` gets:
  - `origin: Option<Origin>`
  - `release: Option<String>`: `batch_release` over the game's filenames, worked out every time the view is built.
- The Tauri `add_game` command takes `origin` (JS: `origin`) and validates it (5.2) next to the name and folder. `api.ts` gets the `Origin` type, plus the new `GameView` fields and `addGame` argument.

### 5.5 UI

- **PasteDialog** tracks the source of the current text:
  - It starts as `pasted`.
  - Importing a `.txt` sets `text_file` with `file.name`. That replaces the text box, so the whole text came from the file.
  - A later paste event or Ctrl V that appends text sets it back to `pasted`. Typing edits keep the current source.
  - `reset()` sets it back to `pasted`.
  - `add()` sends the source.
- **FocusPanel**: one origin line next to the folder line in the hero, in the same muted small text.
  - `Pasted by hand · FitGirl release: The Last of Us - Part I`
  - `From tlou-links.txt · FitGirl release: …`
  - `Origin not recorded · FitGirl release: …` for old games
  - With no tagged file, the release part is left out.
  - The full text is also in a `title` tooltip.
- **FileList**: no per-row repetition. The panel's origin line covers all files of the game (one game = one batch).
- **Sidebar**: unchanged.
- The UI wording is owned by one small pure function in `src/lib/` (`originLine(game)`), with unit tests.
- Impeccable critique runs before the UI commit (AGENTS.md).

### 5.6 FR-2a

B1 stores no URL and requests nothing new. The comment on `Origin` records that B2's `Page` variant must pass `check_trusted` (with the B2 page hosts added to the allowlist then) before it is stored. It is displayed as text, never fetched again.

## 6. Tests

- `links.rs`: `release_name` for tagged `.rar`, `.part1`/`.part01`/`.part001`, the tag at the start, `_-_`, and untagged (`setup-FIXED.exe`, `fg-optional-bonus-content.bin` → `None`). `parse_batch` suggests from the first tagged row when an untagged row comes first.
- `state_file.rs`: an old JSON game without `origin` loads as `None`. `Pasted` and `TextFile` round-trip. An unknown origin `kind` loads the game with `None`. A game with `origin: None` saves without the key.
- Queue manager test: `add_game` with an origin shows it in `GameView`, and `release` is worked out from the files.
- `commands.rs`: a text-file name with a path or blank is cleaned or refused.
- `src/lib`: `originLine` covers each origin, an unknown origin, and with and without a release.
- No network in any test.

## 7. Left to the builder

The exact type names of the stored mirror, the order of the new struct fields, and the CSS of the origin line, within the existing tokens.
