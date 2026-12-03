// Status rules for the UI: colour keys, display words, progress bars, derived
// game values and the actions each file or game offers. The game-level rules
// mirror `game_status` in `crates/fitgal-core/src/queue/state.rs`.

import type { ExtractFailure, FailReason, FileId, FileStatus, FileView, GameStatus, GameView } from "./api";
import { formatBytes, formatDuration, formatPercent, formatSpeed } from "./format";
import { movePercent } from "./move";

/** Colour family of a status; CSS reads it as `var(--st-${key})`. */
export type StatusKey =
  | "downloading"
  | "resolving"
  | "queued"
  | "paused"
  | "done"
  | "waiting"
  | "scheduled"
  | "failed"
  | "extracting";

/** Current download speed per file, in bytes per second. */
export type Speeds = Record<FileId, number>;

/** Name of a status variant: a plain string is its own name, an object has one key. */
function statusName(status: FileStatus): string {
  return typeof status === "string" ? status : Object.keys(status)[0];
}

/** Colour key of a file status. */
export function fileStatusKey(status: FileStatus): StatusKey {
  switch (statusName(status)) {
    case "Downloading":
    case "Verifying":
      return "downloading";
    case "Resolving":
    case "Retrying":
      return "resolving";
    case "WaitingForUser":
      return "waiting";
    case "Failed":
      return "failed";
    case "Paused":
      return "paused";
    case "WaitingForSchedule":
      return "scheduled";
    case "Done":
      return "done";
    default:
      return "queued";
  }
}

/** Whether a file is doing something right now (not queued, paused, failed or done). */
export function isActive(status: FileStatus): boolean {
  switch (statusName(status)) {
    case "Resolving":
    case "WaitingForUser":
    case "Downloading":
    case "Verifying":
    case "Retrying":
      return true;
    default:
      return false;
  }
}

/** Game status from its files, with the core's precedence; no files means `Done`. */
export function gameStatus(files: FileView[]): GameStatus {
  const names = files.map((file) => statusName(file.status));
  const has = (...wanted: string[]) => names.some((name) => wanted.includes(name));

  if (has("WaitingForUser")) return "WaitingForUser";
  if (has("Resolving", "Downloading", "Verifying")) return "Active";
  if (has("Retrying")) return "Retrying";
  const failedCount = names.filter((name) => name === "Failed").length;
  if (failedCount > 0) return { Failed: { count: failedCount } };
  if (has("WaitingForSchedule")) return "WaitingForSchedule";
  if (has("Paused")) return "Paused";
  if (has("Queued")) return "Queued";
  return "Done";
}

/** Colour key of a game status. */
export function gameStatusKey(status: GameStatus): StatusKey {
  if (typeof status === "object") return "failed";
  switch (status) {
    case "Active":
      return "downloading";
    case "Retrying":
      return "resolving";
    case "WaitingForUser":
      return "waiting";
    case "WaitingForSchedule":
      return "scheduled";
    case "Paused":
      return "paused";
    case "Queued":
      return "queued";
    case "Done":
      return "done";
  }
}

/** Short human reason for a failure. */
export function failReasonWord(reason: FailReason): string {
  if (typeof reason === "object") return `HTTP ${reason.http_status}`;
  switch (reason) {
    case "file_removed":
      return "removed by host";
    case "size_mismatch":
      return "size mismatch";
    case "incomplete":
      return "incomplete";
    case "network":
      return "network";
    case "unexpected_body":
      return "unexpected page";
    case "destination_exists":
      return "file already exists";
    case "io":
      return "disk error";
    case "resolver_unavailable":
      return "browser unavailable";
    case "retries_exhausted":
      return "retries exhausted";
    case "untrusted_domain":
      return "untrusted domain";
  }
}

/** "waiting for schedule", with the next opening: `· opens 05:00` today, `· Fri 05:00` on another day (it must fit a narrow column). */
function waitingText(opensAt: string | null): string {
  if (opensAt === null) return "waiting for schedule";
  const opening = /^\d/.test(opensAt) ? `opens ${opensAt}` : opensAt;
  return `waiting for schedule · ${opening}`;
}

/** Percent text for a file, or `null` when it has no bytes yet or the total is unknown. */
function filePercentText(file: FileView): string | null {
  if (file.bytes_total === null || file.bytes_total <= 0 || file.bytes_done <= 0) return null;
  return formatPercent(file.bytes_done / file.bytes_total);
}

/** One-line status of a file, e.g. `downloading · 45% · 3.2 MB/s`. `speed` is null when unknown; `opensAt` is the window's opening time, or null. */
export function fileStatusText(file: FileView, speed: number | null, opensAt: string | null = null): string {
  const status = file.status;
  if (typeof status === "object") {
    if ("Retrying" in status) return `retrying, attempt ${status.Retrying.attempt}`;
    return `failed · ${failReasonWord(status.Failed)}`;
  }

  switch (status) {
    case "Queued":
      return "queued";
    case "Resolving":
      return "resolving";
    case "WaitingForUser":
      return "waiting for you";
    case "Verifying":
      return "verifying";
    case "Done":
      return "done";
    case "WaitingForSchedule":
      return waitingText(opensAt);
    case "Paused":
      return ["paused", filePercentText(file)].filter(Boolean).join(" · ");
    case "Downloading": {
      const parts = ["downloading", filePercentText(file)];
      if (speed !== null) parts.push(formatSpeed(speed));
      return parts.filter(Boolean).join(" · ");
    }
  }
}

/** One group in the per-game status count, e.g. "3 active". */
export interface CountItem {
  key: StatusKey;
  count: number;
  word: string;
}

/** Counts of files per group, in the order done, active, waiting, waiting for schedule, queued, paused, failed; empty groups left out. */
export function countSummary(files: FileView[]): CountItem[] {
  const groups: { key: StatusKey; word: string; names: string[] }[] = [
    { key: "done", word: "done", names: ["Done"] },
    { key: "downloading", word: "active", names: ["Resolving", "Downloading", "Verifying", "Retrying"] },
    { key: "waiting", word: "waiting", names: ["WaitingForUser"] },
    { key: "scheduled", word: "waiting for schedule", names: ["WaitingForSchedule"] },
    { key: "queued", word: "queued", names: ["Queued"] },
    { key: "paused", word: "paused", names: ["Paused"] },
    { key: "failed", word: "failed", names: ["Failed"] },
  ];

  const items: CountItem[] = [];
  for (const { key, word, names } of groups) {
    const count = files.filter((file) => names.includes(statusName(file.status))).length;
    if (count > 0) items.push({ key, count, word });
  }
  return items;
}

/** A coloured part of a game's progress bar. */
export interface BarSegment {
  key: StatusKey;
  /** Share of the whole bar, 0–1. */
  fraction: number;
  /** True for a failed group with no bytes: draw a 2px mark so the failure stays visible. */
  minMark: boolean;
}

/** How much of a file counts as filled, 0–1: whole when done, else its byte share (0 if the total is unknown). */
function fileFill(file: FileView): number {
  if (file.status === "Done") return 1;
  if (file.bytes_total === null || file.bytes_total <= 0) return 0;
  return Math.min(1, file.bytes_done / file.bytes_total);
}

/** Bar segments for a game: every file is 1/N of the bar, grouped by status in a fixed order. */
export function barSegments(files: FileView[]): BarSegment[] {
  const order: StatusKey[] = ["done", "downloading", "resolving", "waiting", "scheduled", "paused", "failed"];
  const segments: BarSegment[] = [];

  for (const key of order) {
    const group = files.filter((file) => fileStatusKey(file.status) === key);
    const fraction = group.reduce((sum, file) => sum + fileFill(file), 0) / files.length;
    if (fraction > 0) {
      segments.push({ key, fraction, minMark: false });
    } else if (key === "failed" && group.length > 0) {
      segments.push({ key, fraction: 0, minMark: true });
    }
  }
  return segments;
}

/** Bytes done and total for a game; `total` is null while any file's total is unknown. */
export function gameBytes(files: FileView[]): { done: number; total: number | null } {
  let done = 0;
  let total: number | null = 0;
  for (const file of files) {
    done += file.bytes_done;
    total = total === null || file.bytes_total === null ? null : total + file.bytes_total;
  }
  return { done, total };
}

/** Game progress, 0–1: by bytes when every total is known, else by file share. */
export function gamePercent(files: FileView[]): number {
  if (files.length === 0) return 0;
  const { done, total } = gameBytes(files);
  if (total !== null && total > 0) return Math.min(1, done / total);
  return barSegments(files).reduce((sum, segment) => sum + segment.fraction, 0);
}

/** Status of a group of pieces, which is a small game. A failed piece wins over every other state, so a collapsed group never hides it. */
export function groupStatus(files: FileView[]): GameStatus {
  const failedCount = files.filter((file) => statusName(file.status) === "Failed").length;
  if (failedCount > 0) return { Failed: { count: failedCount } };
  return gameStatus(files);
}

/** Whole percent of a group's summed bytes, or `null` while any piece's total is unknown. */
export function groupPercent(files: FileView[]): number | null {
  const { done, total } = gameBytes(files);
  if (total === null || total <= 0) return null;
  return Math.min(100, Math.floor((done / total) * 100));
}

/** One-line status of a group, e.g. `downloading · 45% · 3.2 MB/s`; `speed` is the pieces' summed speed. */
export function groupStatusText(files: FileView[], speed: number, opensAt: string | null = null): string {
  const status = groupStatus(files);
  if (typeof status === "object") return `${status.Failed.count} failed`;

  const percent = groupPercent(files);
  const percentText = percent === null || percent === 0 ? null : `${percent}%`;
  switch (status) {
    case "Active":
      return ["downloading", percentText, speed > 0 ? formatSpeed(speed) : null].filter(Boolean).join(" · ");
    case "Retrying":
      return "retrying";
    case "WaitingForUser":
      return "waiting for you";
    case "WaitingForSchedule":
      return waitingText(opensAt);
    case "Paused":
      return ["paused", percentText].filter(Boolean).join(" · ");
    case "Queued":
      return "queued";
    case "Done":
      return "done";
  }
}

/** Sum of the current speeds of a game's files, in bytes per second. */
export function gameSpeed(files: FileView[], speeds: Speeds): number {
  return files.reduce((sum, file) => sum + (speeds[file.id] ?? 0), 0);
}

/** Seconds left for a game, or null when a total is unknown or nothing is moving. */
export function gameSecondsLeft(files: FileView[], speeds: Speeds): number | null {
  const { done, total } = gameBytes(files);
  const speed = gameSpeed(files, speeds);
  if (total === null || speed <= 0) return null;
  return Math.max(0, total - done) / speed;
}

/** Number of files in an active state across all games. */
export function activeFileCount(games: GameView[]): number {
  return games.reduce((sum, game) => sum + game.files.filter((file) => isActive(file.status)).length, 0);
}

/** Number of files an update restart interrupts and resumes: active, queued or waiting for the schedule (the backend's resume rule). */
export function resumableFileCount(games: GameView[]): number {
  return games.reduce(
    (sum, game) =>
      sum +
      game.files.filter(
        (file) => isActive(file.status) || file.status === "Queued" || file.status === "WaitingForSchedule",
      ).length,
    0,
  );
}

/** Sum of all file speeds, in bytes per second. */
export function totalSpeed(speeds: Speeds): number {
  return Object.values(speeds).reduce((sum, speed) => sum + speed, 0);
}

/** Something the user can do to a single file. */
export type FileAction =
  | "start"
  | "pause"
  | "retry"
  | "redownload"
  | "remove"
  | "copyLink"
  | "replaceLink"
  | "copyError";

/** Actions offered for a file, in display order: the state's actions, `copyLink`, `replaceLink` for failed and paused files, then `copyError` when there is an error. */
export function fileActions(file: FileView): FileAction[] {
  const actions: FileAction[] = [];
  if (isActive(file.status) || file.status === "Queued") {
    actions.push("pause", "remove");
  } else if (file.status === "WaitingForSchedule") {
    actions.push("pause");
  } else if (file.status === "Paused") {
    actions.push("start", "redownload", "remove");
  } else if (file.status === "Done") {
    actions.push("redownload", "remove");
  } else {
    actions.push("retry", "redownload", "remove");
  }
  actions.push("copyLink");
  if (file.status === "Paused" || fileStatusKey(file.status) === "failed") actions.push("replaceLink");
  if (file.last_error !== null) actions.push("copyError");
  return actions;
}

/** The main button of a game: pause, resume or retry. */
export type PrimaryAction = "pause" | "resume" | "retry";

/** The main action for a game's files, or null when there is nothing to do. */
export function primaryAction(files: FileView[]): PrimaryAction | null {
  const names = files.map((file) => statusName(file.status));
  if (files.some((file) => isActive(file.status)) || names.includes("Queued")) return "pause";
  if (names.includes("WaitingForSchedule")) return "pause";
  if (names.includes("Paused")) return "resume";
  if (names.includes("Failed")) return "retry";
  return null;
}

/** The text under a game's name in the sidebar. */
export interface SidebarLine {
  text: string;
  key: StatusKey;
  /** Extra "n failed" note for a game that is still running, drawn in the failed colour. */
  failedNote: string | null;
}

/** Sidebar line for a game: its status word with progress, time left or size. `opensAt` is the window's opening time, or null. */
export function sidebarLine(files: FileView[], speeds: Speeds, opensAt: string | null = null): SidebarLine {
  const status = gameStatus(files);
  const key = gameStatusKey(status);
  const percent = formatPercent(gamePercent(files));

  if (typeof status === "object") {
    return { text: `${status.Failed.count} failed`, key, failedNote: null };
  }

  const failedCount = files.filter((file) => statusName(file.status) === "Failed").length;
  const failedNote = failedCount > 0 ? `${failedCount} failed` : null;

  switch (status) {
    case "Active": {
      const secondsLeft = gameSecondsLeft(files, speeds);
      const text = secondsLeft === null ? percent : `${percent} · ${formatDuration(secondsLeft)}`;
      return { text, key, failedNote };
    }
    case "WaitingForUser":
      return { text: "waiting for you", key, failedNote };
    case "Retrying":
      return { text: `retrying · ${percent}`, key, failedNote };
    case "WaitingForSchedule": {
      const text = waitingText(opensAt);
      return { text, key, failedNote: null };
    }
    case "Paused":
      return { text: `paused · ${percent}`, key, failedNote: null };
    case "Queued":
      return { text: "queued", key, failedNote: null };
    case "Done": {
      const text = files.length === 0 ? "done" : `done · ${formatBytes(gameBytes(files).done)}`;
      return { text, key, failedNote: null };
    }
  }
}

/** Whether a file name belongs to an archive set. Mirrors `classify` in `crates/fitgal-core/src/extract/sets.rs`: case-insensitive, names with a path separator or starting `..` never count. */
function isArchiveName(filename: string): boolean {
  if (filename.includes("/") || filename.includes("\\") || filename.startsWith("..")) return false;
  const name = filename.toLowerCase();
  if (name.endsWith(".zip") || name.endsWith(".7z")) return true;
  const dot = name.lastIndexOf(".");
  if (dot < 0) return false;
  const stem = name.slice(0, dot);
  const ext = name.slice(dot + 1);
  if (ext === "rar") {
    const part = stem.lastIndexOf(".part");
    if (part < 0) return true;
    return /^\d+$/.test(stem.slice(part + 5)) && Number(stem.slice(part + 5)) >= 1;
  }
  if (/^r\d{2,}$/.test(ext)) return true;
  return stem.endsWith(".7z") && /^\d+$/.test(ext) && Number(ext) >= 1;
}

/** Whether any of a game's files is part of an archive set (so Extract makes sense). */
export function hasArchive(files: FileView[]): boolean {
  return files.some((file) => isArchiveName(file.filename));
}

/** Whether the delete-archives switch matters: the game has archives and they are not already deleted. */
export function showDeleteSwitch(game: GameView): boolean {
  return hasArchive(game.files) && !(game.extraction.state === "done" && game.extraction.archives_removed);
}

/** What the user can do about a game's extraction. */
export type ExtractAction = "extract" | "cancel" | "retry" | "password";

/** The second status layer of a finished game: shown only when every file is `Done` and an archive exists. */
export interface GameExtraction {
  key: StatusKey;
  word: string;
  /** Percent 0–100 while extracting, else null. */
  percent: number | null;
  action: ExtractAction | null;
}

/** Short human reason for a failed extraction (the full message is in `Extraction.message`). */
function extractFailureWord(reason: ExtractFailure): string {
  switch (reason) {
    case "no_extractor":
      return "no extractor found";
    case "needs_password":
    case "wrong_password":
      return "needs password";
    case "missing_parts":
      return "extraction failed: missing parts";
    case "not_enough_space":
      return "extraction failed: not enough space";
    case "corrupt":
      return "extraction failed: corrupt archive";
    case "io":
      return "extraction failed: disk error";
    case "other":
      return "extraction failed";
  }
}

/** Extraction layer of a game, or null while it is not `Done` or when it has no archive. */
export function gameExtraction(game: GameView): GameExtraction | null {
  if (game.status !== "Done" || !hasArchive(game.files)) return null;
  const extraction = game.extraction;
  switch (extraction.state) {
    case "not_started":
      return { key: "done", word: "done", percent: null, action: "extract" };
    case "extracting":
      return {
        key: "extracting",
        word: `extracting · ${extraction.percent}%`,
        percent: extraction.percent,
        action: "cancel",
      };
    case "interrupted":
      return { key: "failed", word: "extraction interrupted", percent: null, action: "extract" };
    case "done":
      return { key: "done", word: "extracted", percent: null, action: null };
    case "failed": {
      const word = extractFailureWord(extraction.reason);
      if (extraction.reason === "needs_password" || extraction.reason === "wrong_password") {
        return { key: "waiting", word, percent: null, action: "password" };
      }
      return { key: "failed", word, percent: null, action: "retry" };
    }
  }
}

/** The extraction button a game offers, or null. */
export function extractAction(game: GameView): ExtractAction | null {
  return gameExtraction(game)?.action ?? null;
}

/** Sidebar line of a game: a move in progress shows `Moving n%`; else the extraction word replaces `done` once a finished game has an extraction state worth showing. */
export function gameSidebarLine(game: GameView, speeds: Speeds, opensAt: string | null = null): SidebarLine {
  if (game.moving) {
    const percent = movePercent(game.moving.bytes_done, game.moving.bytes_total);
    return { text: percent === null ? "Moving…" : `Moving ${percent}%`, key: "extracting", failedNote: null };
  }
  const line = sidebarLine(game.files, speeds, opensAt);
  const extraction = gameExtraction(game);
  if (extraction === null || extraction.word === "done") return line;
  return { text: extraction.word, key: extraction.key, failedNote: null };
}
