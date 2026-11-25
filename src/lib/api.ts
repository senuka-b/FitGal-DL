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
  | { Failed: FailReason }
  | "Done";

/** `GameStatus`: externally tagged. */
export type GameStatus =
  | "WaitingForUser"
  | "Active"
  | "Retrying"
  | { Failed: { count: number } }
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

/** Where a batch of links came from: pasted text, or a text file (name only). */
export type Origin = { kind: "pasted" } | { kind: "text_file"; name: string };

export interface GameView {
  id: GameId;
  name: string;
  folder: string;
  created_at: number;
  status: GameStatus;
  bytes_done: number;
  bytes_total: number | null;
  files: FileView[];
  origin: Origin | null;
  release: string | null;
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
  | { ResolverWaiting: FileId | null };

export type RejectReason =
  | "invalid_url"
  | "wrong_host"
  | "bad_file_id"
  | "no_filename"
  | "duplicate"
  | "already_in_queue";

/** `BatchRow`: internally tagged by `kind`. */
export type BatchRow =
  | { kind: "accepted"; raw: string; file_id: string; filename: string }
  | { kind: "rejected"; raw: string; reason: RejectReason; message: string };

export interface ParseResult {
  rows: BatchRow[];
  suggested_name: string | null;
  suggested_folder: string | null;
}

export interface Settings {
  max_concurrent: number;
  download_root: string | null;
  token_wait_secs: number;
  browser_path: string | null;
  show_browser: boolean;
  notifications: boolean;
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

/** Asks the user for a folder; `null` when they cancel. */
export async function pickFolder(): Promise<string | null> {
  const chosen = await open({ directory: true });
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
export const parseLinks = (text: string): Promise<ParseResult> => invoke("parse_links", { text });
export const addGame = (
  name: string,
  folder: string,
  links: string[],
  origin: Origin,
): Promise<GameId> => invoke("add_game", { name, folder, links, origin });
export const start = (target: Target): Promise<void> => invoke("start", { target });
export const pause = (target: Target): Promise<void> => invoke("pause", { target });
export const retry = (target: Target): Promise<void> => invoke("retry", { target });
export const redownload = (target: Target): Promise<void> => invoke("redownload", { target });
export const remove = (target: Target, deleteFiles: boolean): Promise<void> =>
  invoke("remove", { target, deleteFiles });
export const getSettings = (): Promise<Settings> => invoke("get_settings");
export const setSettings = (settings: Settings): Promise<Settings> =>
  invoke("set_settings", { settings });
export const openFolder = (gameId: GameId): Promise<void> => invoke("open_folder", { gameId });
export const showBrowser = (): Promise<void> => invoke("show_browser");
