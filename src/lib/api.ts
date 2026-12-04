// Typed wrappers over the Tauri commands, and TypeScript types that mirror
// the JSON the Rust side sends. Keep both in step with `src-tauri/src/commands.rs`
// and the serde attributes in `crates/fitgal-core`.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { readText, writeText } from "@tauri-apps/plugin-clipboard-manager";

/** A UUID string. */
export type GameId = string;
export type FileId = string;

/** What a command applies to (`Target`, snake_case, externally tagged). */
export type Target = { file: FileId } | { game: GameId } | "all";

/** `BulkAction` (snake_case, externally tagged): `remove` carries the delete switch. */
export type BulkAction = "start" | "pause" | "retry" | { remove: { delete_files: boolean } };

/** `Selection`: files or games, never a mix. */
export type Selection = { files: FileId[] } | { games: GameId[] };

/** What `add_links` did: the new files and how many links the game already had. */
export interface AddedLinks {
  added: FileId[];
  skipped: number;
}

/** What `edit_files` did: the new files and how many files were removed. */
export interface EditedFiles {
  added: FileId[];
  removed: number;
}

/** `FailReason`: snake_case text, except `http_status` which carries the code. */
export type FailReason =
  | "file_removed"
  | { http_status: number }
  | "size_mismatch"
  | "incomplete"
  | "network"
  | "unexpected_body"
  | "destination_exists"
  | "io"
  | "resolver_unavailable"
  | "retries_exhausted"
  | "untrusted_domain";

/** `FileStatus`: externally tagged, variant names as written in Rust. */
export type FileStatus =
  | "Queued"
  | "Resolving"
  | "WaitingForUser"
  | "Downloading"
  | "Verifying"
  | { Retrying: { attempt: number } }
  | "Paused"
  | "WaitingForSchedule"
  | { Failed: FailReason }
  | "Done";

/** `GameStatus`: externally tagged. */
export type GameStatus =
  | "WaitingForUser"
  | "Active"
  | "Retrying"
  | { Failed: { count: number } }
  | "WaitingForSchedule"
  | "Paused"
  | "Queued"
  | "Done";

export interface FileView {
  id: FileId;
  game_id: GameId;
  filename: string;
  link_id: string;
  status: FileStatus;
  bytes_done: number;
  bytes_total: number | null;
  attempts: number;
  last_error: string | null;
}

/** `ExtractFailure`: snake_case text. */
export type ExtractFailure =
  | "no_extractor"
  | "needs_password"
  | "wrong_password"
  | "missing_parts"
  | "not_enough_space"
  | "corrupt"
  | "io"
  | "other";

/** `Extraction`: internally tagged by `state`. */
export type Extraction =
  | { state: "not_started" }
  | { state: "extracting"; percent: number }
  | { state: "interrupted" }
  | { state: "done"; archives_removed: boolean }
  | { state: "failed"; reason: ExtractFailure; message: string };

/** Where extracted files go: a subfolder of the game folder, or the folder itself. */
export type ExtractTarget = "subfolder" | "in_place";

/** Where a batch of links came from: pasted text, a text file (name only), or a FitGirl page. */
export type Origin =
  | { kind: "pasted" }
  | { kind: "text_file"; name: string }
  | { kind: "page"; url: string }
  | { kind: "local" };

/** When a game's archives are deleted after a successful extraction. */
export type DeleteMode = "after_all" | "after_each_set";

/** What role a real file plays in a repack. */
export type FileKind = "main" | "optional" | "selective" | "other";

/** One real file of a game: the archive pieces that belong together. */
export interface FileGroupView {
  name: string;
  kind: FileKind;
  /** The pieces, in piece order. */
  file_ids: FileId[];
}

/** `LeftOutView`: one link the user left out of a game. */
export interface LeftOutView {
  link: string;
  link_id: string;
  filename: string;
}

/** `LeftOutGroupView`: left-out links folded into one real file; `links` are `LeftOutView.link` values. */
export interface LeftOutGroupView {
  name: string;
  kind: FileKind;
  links: string[];
}

/** `MoveView`: a folder move in progress; `bytes_total` is 0 for a same-drive rename. */
export interface MoveView {
  to: string;
  bytes_done: number;
  bytes_total: number;
}

export interface GameView {
  id: GameId;
  name: string;
  folder: string;
  created_at: number;
  status: GameStatus;
  bytes_done: number;
  bytes_total: number | null;
  files: FileView[];
  /** The files folded into the real files they are pieces of; every file id is in exactly one group. */
  file_groups: FileGroupView[];
  origin: Origin | null;
  release: string | null;
  /** Whether the game only downloads inside the schedule window. */
  scheduled: boolean;
  extraction: Extraction;
  /** Whether the archives are deleted after a successful extraction. */
  delete_archives: boolean;
  /** When the archives are deleted; only used while `delete_archives` is on. */
  delete_mode: DeleteMode;
  /** The folder move in progress, or null. View only: never stored. */
  moving: MoveView | null;
  /** Links the user unticked at paste time; not downloaded, can be added later. */
  left_out: LeftOutView[];
  /** The left-out links folded into the real files they are pieces of. */
  left_out_groups: LeftOutGroupView[];
}

export interface FileProgress {
  id: FileId;
  bytes_done: number;
  bytes_total: number | null;
  bytes_per_second: number;
  seconds_left: number | null;
}

export interface QueueSnapshot {
  games: GameView[];
  max_concurrent: number;
  resolver_waiting: FileId | null;
}

/** `QueueEvent`: externally tagged (one key per event). */
export type QueueEvent =
  | { GameAdded: GameView }
  | { GameChanged: GameView }
  | { GameRemoved: GameId }
  | { FileRemoved: FileId }
  | { FileChanged: FileView }
  | { Progress: FileProgress[] }
  | { ResolverWaiting: FileId | null }
  | { ExtractProgress: { game: GameId; percent: number } }
  | { MoveProgress: { game: GameId; bytes_done: number; bytes_total: number } }
  | { MoveFinished: { game: GameId; from: string; from_real: string | null; to: string } }
  | { MoveOldCopyLeft: { game: GameId; from: string; to: string; warning: string } }
  | { MoveFailed: { game: GameId; from: string; left_at_target: boolean; reason: string } };

export type RejectReason =
  | "invalid_url"
  | "wrong_host"
  | "bad_file_id"
  | "no_filename"
  | "duplicate"
  | "already_in_queue";

/** `PageKind`: whether a page URL is a FitGirl post or a paste. */
export type PageKind = "post" | "paste";

/**
 * `PageState`: internally tagged by `state`. `count` is the number of links
 * the page gave BEFORE the usual checks, so the UI's "N links" must count the
 * page's accepted rows, not `count`.
 */
export type PageState =
  | { state: "fetching" }
  | { state: "failed"; message: string }
  | { state: "done"; count: number };

/** A page row. The page kind is `page_kind` on the wire, because `kind` is the row's tag. */
export interface PageRow {
  kind: "page";
  raw: string;
  page_kind: PageKind;
  state: PageState;
}

/** `BatchRow`: internally tagged by `kind`. */
export type BatchRow =
  | {
      kind: "accepted";
      raw: string;
      file_id: string;
      filename: string;
      /** The page URL that supplied this link; null for a link pasted by hand. */
      from_page: string | null;
    }
  | { kind: "rejected"; raw: string; reason: RejectReason; message: string }
  | PageRow;

/** What fetching one page gave: exactly one of `links` and `error` is present. */
export interface FetchedPage {
  url: string;
  links?: string[];
  error?: string;
}

/** What `fetch_page` returns: the page's links and, for a post page, its card. */
export interface PageReply {
  page: FetchedPage;
  card: PostCard | null;
}

/** One real file of a group: all of its archive pieces. */
export interface BatchFile {
  name: string;
  kind: FileKind;
  links: string[];
}

/** One game's worth of accepted links. */
export interface BatchGroup {
  release: string | null;
  origin_url: string | null;
  links: string[];
  files: BatchFile[];
  suggested_name: string | null;
}

export interface ParseResult {
  rows: BatchRow[];
  suggested_name: string | null;
  groups: BatchGroup[];
  suggested_folder: string | null;
}

/** The daily download window: minutes since local midnight, `days[0]` is Monday. */
export interface Schedule {
  enabled: boolean;
  start_minute: number;
  end_minute: number;
  days: boolean[];
}

export interface Settings {
  max_concurrent: number;
  download_root: string | null;
  token_wait_secs: number;
  browser_path: string | null;
  show_browser: boolean;
  notifications: boolean;
  schedule: Schedule;
  auto_extract: boolean;
  extract_target: ExtractTarget;
  /** Check the repack's checksums by itself after an extraction finishes. */
  verify_after_extract: boolean;
  /** Wine prefix folder (Linux); null: an app-owned prefix. */
  wine_prefix: string | null;
  /** Proton folder (Linux); null: Wine from the system. */
  proton_path: string | null;
}

/** A run of text inside a FitGirl post; `bold` marks emphasis. */
export interface Run {
  text: string;
  bold: boolean;
}

/** A block of post content: a paragraph, a list, or a collapsible spoiler. */
export type Block =
  | { kind: "paragraph"; runs: Run[] }
  | { kind: "list"; ordered: boolean; items: Run[][] }
  | { kind: "spoiler"; title: string; blocks: Block[] };

/** A heading (or none) with the blocks under it. */
export interface Section {
  heading: string | null;
  blocks: Block[];
}

/** The summary of a FitGirl post, as shown on a search card. */
export interface PostCard {
  url: string;
  title: string;
  date: string;
  cover: string | null;
  genres: string[];
  company: string | null;
  languages: string | null;
  original_size: string | null;
  repack_size: string | null;
  selective: boolean;
}

/** One real file of a post: its archive pieces folded together. */
export interface PostFile {
  name: string;
  kind: FileKind;
  parts: number;
  note: string | null;
}

/** A whole FitGirl post opened for reading. */
export interface PostDetail {
  card: PostCard;
  sections: Section[];
  screenshots: string[];
  files: PostFile[];
  has_paste: boolean;
}

/** One page of search (or latest) results. */
export interface SearchPage {
  hits: PostCard[];
  page: number;
  total_pages: number;
  total: number;
}

/** One of the site's ranked lists. */
export type TopList = "today" | "week" | "month" | "year";

/** A game of a top list with its place in the ranking. */
export interface ListHit {
  rank: number;
  card: PostCard;
}

/** One page of a top list. */
export interface ListPage {
  hits: ListHit[];
  page: number;
  total_pages: number;
  total: number;
}

/** What every failing command rejects with. */
export interface AppError {
  kind: string;
  message: string;
}

/** Shows any thrown value as `kind: message`. */
export function describeError(error: unknown): string {
  if (typeof error === "object" && error !== null && "kind" in error && "message" in error) {
    const { kind, message } = error as AppError;
    return `${kind}: ${message}`;
  }
  return `unknown: ${String(error)}`;
}

/** Shows only the message of an `AppError`; anything else as plain text. */
export function errorMessage(error: unknown): string {
  if (typeof error === "object" && error !== null && "kind" in error && "message" in error) {
    return String((error as AppError).message);
  }
  return String(error);
}

/** Listens to `queue-event`; resolves to a function that stops listening. */
export function onQueueEvent(handler: (event: QueueEvent) => void): Promise<() => void> {
  return listen<QueueEvent>("queue-event", (message) => handler(message.payload));
}

/** Listens to `queue-resync` (the backend lost events; fetch a fresh snapshot). */
export function onQueueResync(handler: () => void): Promise<() => void> {
  return listen("queue-resync", () => handler());
}

/** Asks the user for a folder, starting in `defaultPath` when given; `null` when they cancel. */
export async function pickFolder(defaultPath?: string): Promise<string | null> {
  const chosen = await open({ directory: true, defaultPath });
  return typeof chosen === "string" ? chosen : null;
}

/** Puts text on the clipboard (the webview's own clipboard API is blocked). */
export function copyText(text: string): Promise<void> {
  return writeText(text);
}

/** Reads plain text from the clipboard. */
export function readClipboard(): Promise<string> {
  return readText();
}

export const snapshot = (): Promise<QueueSnapshot> => invoke("snapshot");
export const parseLinks = (text: string, pages: FetchedPage[]): Promise<ParseResult> =>
  invoke("parse_links", { text, pages });
export const fetchPage = (url: string): Promise<PageReply> => invoke("fetch_page", { url });
export const browseSearch = (query: string, page: number): Promise<SearchPage> =>
  invoke("browse_search", { query, page });
export const browseList = (list: TopList, page: number): Promise<ListPage> =>
  invoke("browse_list", { list, page });
export const browsePost = (url: string): Promise<PostDetail> => invoke("browse_post", { url });
export const browseImage = (url: string): Promise<string> => invoke("browse_image", { url });
export const addGame = (
  name: string,
  folder: string,
  links: string[],
  origin: Origin,
  scheduled: boolean,
  leftOut: string[],
): Promise<GameId> =>
  invoke("add_game", { name, folder, links, origin, scheduled, left_out: leftOut });
export const setGameScheduled = (gameId: GameId, scheduled: boolean): Promise<void> =>
  invoke("set_game_scheduled", { gameId, scheduled });
export const extract = (gameId: GameId, password: string | null): Promise<void> =>
  invoke("extract", { gameId, password });
export const cancelExtract = (gameId: GameId): Promise<void> => invoke("cancel_extract", { gameId });
export const setGameDeleteArchives = (gameId: GameId, deleteArchives: boolean): Promise<void> =>
  invoke("set_game_delete_archives", { gameId, deleteArchives });
export const setGameDeleteMode = (gameId: GameId, mode: DeleteMode): Promise<void> =>
  invoke("set_game_delete_mode", { gameId, mode });
export const start = (target: Target): Promise<void> => invoke("start", { target });
export const pause = (target: Target): Promise<void> => invoke("pause", { target });
export const retry = (target: Target): Promise<void> => invoke("retry", { target });
export const redownload = (target: Target): Promise<void> => invoke("redownload", { target });
export const remove = (target: Target, deleteFiles: boolean): Promise<void> =>
  invoke("remove", { target, deleteFiles });
export const bulkAction = (action: BulkAction, selection: Selection): Promise<void> =>
  invoke("bulk_action", { action, selection });
export const replaceLink = (fileId: FileId, link: string): Promise<void> =>
  invoke("replace_link", { fileId, link });
export const addLinks = (gameId: GameId, links: string[]): Promise<AddedLinks> =>
  invoke("add_links", { gameId, links });
export const editFiles = (
  gameId: GameId,
  add: string[],
  remove: FileId[],
  leftOut: string[],
): Promise<EditedFiles> => invoke("edit_files", { gameId, add, remove, leftOut });
export const getSettings = (): Promise<Settings> => invoke("get_settings");
export const setSettings = (settings: Settings): Promise<Settings> =>
  invoke("set_settings", { settings });
export const openFolder = (gameId: GameId): Promise<void> => invoke("open_folder", { gameId });
export const moveGameFolder = (gameId: GameId, parent: string): Promise<void> =>
  invoke("move_game_folder", { gameId, parent });
export const cancelMove = (gameId: GameId): Promise<void> => invoke("cancel_move", { gameId });
export const showBrowser = (): Promise<void> => invoke("show_browser");

/** `UpdatePhase`, camelCase. */
export type UpdateState = "none" | "available" | "downloading" | "ready" | "failed" | "installing";

/** `UpdateView` (camelCase): where the update is. `notes` comes from the network; show it as plain text. */
export interface UpdateView {
  state: UpdateState;
  version: string | null;
  notes: string | null;
  /** `inPlace`: the app installs it itself; `manual`: the user installs it by hand. */
  kind: "inPlace" | "manual";
  received: number;
  total: number | null;
  message: string | null;
}

/** Listens to `update-event`; resolves to a function that stops listening. */
export function onUpdateEvent(handler: (view: UpdateView) => void): Promise<() => void> {
  return listen<UpdateView>("update-event", (message) => handler(message.payload));
}

export const updateStatus = (): Promise<UpdateView> => invoke("update_status");
export const downloadUpdate = (): Promise<void> => invoke("download_update");
export const installUpdate = (): Promise<void> => invoke("install_update");
/** Opens the fixed releases page in the browser; the backend owns the address. */
export const openReleasePage = (): Promise<void> => invoke("open_release_page");

/** `Install`: internally tagged by `state`, snake_case. */
export type Install =
  | { state: "not_checked" }
  | { state: "verifying"; percent: number }
  | { state: "verify_failed"; bad: number; message: string }
  | { state: "ready"; checked: boolean }
  | { state: "setting_up"; checked: boolean }
  | { state: "setup_failed"; message: string }
  | { state: "installed" };

/** `RepackView`: the setup program and checksum lists found in a game's files. */
export interface RepackView {
  setup_name: string;
  checksum_files: number;
}

/** `RunnerPick`: internally tagged by `kind`, snake_case. `auto` follows Settings. */
export type RunnerPick = { kind: "auto" } | { kind: "wine" } | { kind: "proton"; folder: string };

export interface EnvVar {
  name: string;
  value: string;
}

/** `LaunchSettings`: how one game is started. */
export interface LaunchSettings {
  runner: RunnerPick;
  own_prefix: boolean;
  /** Launch arguments as one text, split by the backend (quotes group words). */
  args: string;
  env: EnvVar[];
}

/** `ProtonInstall`: one detected Proton folder. */
export interface ProtonInstall {
  name: string;
  folder: string;
  source: "steam" | "custom";
}

/** `RunnerReport`: what the runner scan found. `wine` is the path of Wine on `PATH`. */
export interface RunnerReport {
  wine: string | null;
  protons: ProtonInstall[];
}

/** `LibraryView`: one game's install state as the UI sees it. Paths are plain strings. */
export interface LibraryView {
  game: GameId;
  install: Install;
  install_folder: string | null;
  executable: string | null;
  /** false: detected by the app; true: picked by the user. */
  executable_chosen: boolean;
  has_cover: boolean;
  play_seconds: number;
  /** Unix seconds. */
  last_played: number | null;
  playing: boolean;
  repack: RepackView | null;
  /** Ranked executables found in the install folder. */
  candidates: string[];
  /** Why the last attempt to start the game failed; `null` when none did. */
  last_error: string | null;
  /** Per-game run settings; the defaults for a game never configured. */
  launch: LaunchSettings;
}

/** `LibraryEvent`: externally tagged (one key per event). */
export type LibraryEvent =
  | { Changed: LibraryView }
  | { Removed: GameId }
  | { VerifyProgress: { game: GameId; percent: number } };

/** Listens to `library-event`; resolves to a function that stops listening. */
export function onLibraryEvent(handler: (event: LibraryEvent) => void): Promise<() => void> {
  return listen<LibraryEvent>("library-event", (message) => handler(message.payload));
}

/** Listens to `library-resync` (the backend lost events; fetch a fresh snapshot). */
export function onLibraryResync(handler: () => void): Promise<() => void> {
  return listen("library-resync", () => handler());
}

/** Asks the user for one file; `null` when they cancel. */
export async function pickFile(
  filters?: { name: string; extensions: string[] }[],
  defaultPath?: string,
): Promise<string | null> {
  const chosen = await open({ directory: false, multiple: false, filters, defaultPath });
  return typeof chosen === "string" ? chosen : null;
}

export const librarySnapshot = (): Promise<LibraryView[]> => invoke("library_snapshot");
export const libraryProbe = (gameId: GameId): Promise<void> => invoke("library_probe", { gameId });
export const libraryVerify = (gameId: GameId): Promise<void> => invoke("library_verify", { gameId });
export const libraryCancelVerify = (gameId: GameId): Promise<void> =>
  invoke("library_cancel_verify", { gameId });
export const libraryInstallAnyway = (gameId: GameId): Promise<void> =>
  invoke("library_install_anyway", { gameId });
export const libraryLaunchSetup = (gameId: GameId): Promise<void> =>
  invoke("library_launch_setup", { gameId });
export const libraryMarkInstalled = (gameId: GameId): Promise<void> =>
  invoke("library_mark_installed", { gameId });
export const librarySetInstallFolder = (gameId: GameId, folder: string): Promise<void> =>
  invoke("library_set_install_folder", { gameId, folder });
export const librarySetExecutable = (gameId: GameId, path: string): Promise<void> =>
  invoke("library_set_executable", { gameId, path });
export const libraryClearExecutable = (gameId: GameId): Promise<void> =>
  invoke("library_clear_executable", { gameId });
export const libraryPlay = (gameId: GameId): Promise<void> => invoke("library_play", { gameId });
export const librarySetCover = (gameId: GameId, path: string): Promise<void> =>
  invoke("library_set_cover", { gameId, path });
export const libraryClearCover = (gameId: GameId): Promise<void> =>
  invoke("library_clear_cover", { gameId });
/** The cover as a data URL, or `null` when the game has none. */
export const libraryCover = (gameId: GameId): Promise<string | null> =>
  invoke("library_cover", { gameId });
export const librarySetLaunch = (gameId: GameId, launch: LaunchSettings): Promise<void> =>
  invoke("library_set_launch", { gameId, launch });
/** Scans for Wine and Proton installs; run when a settings panel opens. */
export const libraryRunners = (): Promise<RunnerReport> => invoke("library_runners");

/** One game already on disk that the user wants in My games. */
export interface LocalGameInput {
  name: string;
  folder: string;
  exe: string;
}

/** The outcome of adding one `LocalGameInput`: the new game, or why not. */
export interface AddLocalResult {
  name: string;
  game_id: GameId | null;
  error: string | null;
}

/** A game found in a folder; `exes` is best first; `known`: a game in My games uses the folder. */
export interface ScanCandidate {
  name: string;
  folder: string;
  exes: string[];
  known: boolean;
}

/** What a Steam lookup found; `exe` is set only when Steam's launch program exists in the folder. */
export interface SteamResult {
  app_id: number;
  title: string;
  exe: string | null;
}

/** The game folder of a picked `.exe`, with that folder's ranked programs (the picked one first). */
export interface FolderForExe {
  name: string;
  folder: string;
  exes: string[];
  /** A game in My games already uses this folder, or one next to it. */
  known: boolean;
}

/** Adds games that are already installed. One failing item never stops the others. */
export const addLocalGames = (games: LocalGameInput[]): Promise<AddLocalResult[]> =>
  invoke("add_local_games", { games });
/** Finds the games in a folder (offline). */
export const scanFolder = (path: string): Promise<ScanCandidate[]> =>
  invoke("scan_folder", { path });
/** What a path is on disk; the backend follows symlinks. */
export type PathKind = "dir" | "file" | "missing";
/** What each path is, in order; a dropped folder may have dots in its name and a file none. */
export const pathKinds = (paths: string[]): Promise<PathKind[]> => invoke("path_kinds", { paths });
/** The game folder and ranked programs for one picked `.exe`. */
export const gameFolderForExe = (exe: string): Promise<FolderForExe> =>
  invoke("game_folder_for_exe", { exe });
/** Asks Steam for a game's launch program; call only from an explicit Look up click. */
export const steamLookup = (name: string, folder: string): Promise<SteamResult | null> =>
  invoke("steam_lookup", { name, folder });
