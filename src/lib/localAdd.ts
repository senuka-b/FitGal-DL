// The add-existing-game dialog's row model and the classification of dropped paths.

import type { FolderForExe, LocalGameInput, ScanCandidate } from "./api";

/** The state of a row's Steam lookup; it only leaves `idle` when the user presses Look up. */
export type SteamState =
  | { state: "idle" }
  | { state: "busy" }
  /** Steam knows the game; `exeFound` tells whether its launch program was inside the folder. */
  | { state: "found"; title: string; exeFound: boolean }
  /** Steam has no match for the name. */
  | { state: "none" }
  /** The lookup failed (offline, refused). */
  | { state: "failed" };

/** One game the dialog may add. */
export interface Row {
  /** Stable identity for keyed rendering (the folder). */
  key: string;
  name: string;
  folder: string;
  /** The programs to choose from, best first (an "Other…" pick is appended). */
  exes: string[];
  /** The chosen program; empty when the folder has none. */
  exe: string;
  ticked: boolean;
  /** A game in My games already uses the folder. */
  known: boolean;
  steam: SteamState;
}

/** One row per scanned game, ticked unless its folder is already in My games. */
export function rowsFromScan(candidates: ScanCandidate[]): Row[] {
  return candidates.map((c) => ({
    key: c.folder,
    name: c.name,
    folder: c.folder,
    exes: c.exes,
    exe: c.exes[0] ?? "",
    ticked: !c.known,
    known: c.known,
    steam: { state: "idle" },
  }));
}

/** The single row for one picked `.exe`; the backend lists the picked program first. */
export function rowFromExe(found: FolderForExe): Row {
  return {
    key: found.folder,
    name: found.name,
    folder: found.folder,
    exes: found.exes,
    exe: found.exes[0] ?? "",
    ticked: true,
    known: false,
    steam: { state: "idle" },
  };
}

/** The row with another program chosen; a pick outside the list joins it. The tick is kept. */
export function withExe(row: Row, exe: string): Row {
  return { ...row, exe, exes: row.exes.includes(exe) ? row.exes : [...row.exes, exe] };
}

/** Whether a row is sent by Add: ticked, with a name and a program. */
export function isAddable(row: Row): boolean {
  return row.ticked && row.name.trim() !== "" && row.exe !== "";
}

/** What to send to `addLocalGames`, in row order: names trimmed. */
export function addable(rows: Row[]): LocalGameInput[] {
  return rows.filter(isAddable).map((row) => ({ name: row.name.trim(), folder: row.folder, exe: row.exe }));
}

/** A program's path as shown in the list: relative to the game folder when it sits inside it. */
export function exeLabel(folder: string, exe: string): string {
  const root = folder.replace(/[\\/]+$/, "");
  if (exe.length > root.length + 1 && exe.startsWith(root) && /[\\/]/.test(exe[root.length])) {
    return exe.slice(root.length + 1);
  }
  return exe;
}

/** Whether two game names are the same apart from case and spacing. */
export function sameName(a: string, b: string): boolean {
  const norm = (text: string) => text.trim().replace(/\s+/g, " ").toLowerCase();
  return norm(a) === norm(b);
}

/** The last path segment's extension, lower case, without the dot; `""` when it has none. */
function extensionOf(path: string): string {
  const segment = path.split(/[\\/]/).filter((part) => part !== "").pop() ?? "";
  const dot = segment.lastIndexOf(".");
  return dot > 0 ? segment.slice(dot + 1).toLowerCase() : "";
}

/**
 * What a drop opens: the first `.exe` or folder among `paths`; other files are
 * ignored. `isDir` is the caller's stat when it has one, else a path with no
 * extension counts as a folder.
 */
export function dropTarget(
  paths: string[],
  isDir: (path: string) => boolean = (path) => extensionOf(path) === "",
): { kind: "exe" | "folder"; path: string } | null {
  for (const path of paths) {
    if (extensionOf(path) === "exe") return { kind: "exe", path };
    if (isDir(path)) return { kind: "folder", path };
  }
  return null;
}
