// Moving a game's folder: when it is allowed, where the folder lands, and the
// words of the move dialog. Pure: no DOM and no backend calls.

import type { GameId, GameView, LibraryView } from "./api";
import { formatBytes } from "./format";
import type { MoveResult } from "./queue.svelte";

/** Whether the folder can be moved now; when not, `reason` says why in plain words. */
export type CanMove = { ok: true } | { ok: false; reason: string };

/** Downloading is allowed: the backend pauses the game and starts it again after the move. */
export function canMoveFolder(game: GameView, view: LibraryView | undefined): CanMove {
  if (game.origin?.kind === "local") return { ok: false, reason: "A game added from disk stays where it is" };
  if (game.moving) return { ok: false, reason: "The folder is already being moved" };
  if (game.extraction.state === "extracting") return { ok: false, reason: "Wait for the extraction to finish" };
  const install = view?.install.state;
  if (install === "verifying") return { ok: false, reason: "Wait for the file check to finish" };
  if (install === "setting_up") return { ok: false, reason: "Wait for the setup to finish" };
  if (view?.playing) return { ok: false, reason: "Close the game first" };
  return { ok: true };
}

/** The folder the game would land in: `parent` plus the last name of `folder`, with the separator `folder` uses. */
export function moveTarget(folder: string, parent: string): string {
  const separator = folder.includes("\\") && !folder.includes("/") ? "\\" : "/";
  const name = folder.split(/[\\/]/).filter((part) => part !== "").pop() ?? "";
  const base = parent.replace(/[\\/]+$/, "");
  return `${base}${separator}${name}`;
}

/** The folder that holds `folder`, with `folder`'s own separator; `folder` itself when it has no parent. */
export function parentOf(folder: string): string {
  const trimmed = folder.replace(/[\\/]+$/, "");
  const cut = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"));
  if (cut < 0) return folder;
  const parent = cut === 0 ? trimmed.slice(0, 1) : trimmed.slice(0, cut);
  return /^[A-Za-z]:$/.test(parent) ? `${parent}${trimmed[cut]}` : parent;
}

/** Whole percent of a move, or null when the size is unknown (a same-drive rename). */
export function movePercent(bytesDone: number, bytesTotal: number): number | null {
  return bytesTotal > 0 ? Math.min(100, Math.floor((bytesDone / bytesTotal) * 100)) : null;
}

/** A move waiting in the dialog: the game and the folder the user picked to move it into. */
export interface MoveRequest {
  game: GameId;
  /** The folder the game folder lands in (the picked folder). */
  parent: string;
}

/** Where the dialog is in the move. */
export type MoveDialogState =
  | { step: "confirm"; target: string; downloading: boolean }
  | { step: "moving"; bytesDone: number; bytesTotal: number }
  | { step: "ended"; moved: boolean }
  | { step: "failed"; reason: string }
  | { step: "done"; warning: string | null };

/** Progress bar content: whole percent (null when the size is unknown or a rename gives none) and a text. */
export interface MoveProgress {
  percent: number | null;
  text: string;
}

/** What the dialog shows. */
export interface MoveDialogView {
  title: string;
  body?: string;
  note?: string;
  primary?: string;
  secondary?: string;
  progress?: MoveProgress;
}

const TITLE = "MOVE FOLDER";

/** The title, text, buttons and progress for one step of the move dialog. */
export function moveDialogView(name: string, s: MoveDialogState): MoveDialogView {
  switch (s.step) {
    case "confirm":
      return {
        title: TITLE,
        body: `Move ${name} to ${s.target}?`,
        ...(s.downloading ? { note: "Downloads pause for the move and start again after it." } : {}),
        primary: "Move",
        secondary: "Cancel",
      };
    case "moving":
      return {
        title: TITLE,
        progress:
          s.bytesTotal > 0
            ? {
                percent: movePercent(s.bytesDone, s.bytesTotal),
                text: `${formatBytes(s.bytesDone)} / ${formatBytes(s.bytesTotal)}`,
              }
            : { percent: null, text: "Moving…" },
        // Once everything is copied (or after a rename) cancelling no longer does anything.
        ...(s.bytesTotal > 0 && s.bytesDone >= s.bytesTotal ? {} : { secondary: "Cancel move" }),
      };
    case "ended":
      return {
        title: TITLE,
        body: s.moved
          ? "The folder was moved."
          : "The move ended without a result. The game is still in its old folder.",
        primary: "Close",
      };
    case "failed":
      return { title: TITLE, body: s.reason, primary: "Close" };
    case "done":
      return { title: TITLE, ...(s.warning === null ? {} : { note: s.warning }), primary: "Close" };
  }
}

/**
 * Where the dialog is: how the game's last move ended wins, then a move in
 * progress. `downloading` says whether a download runs (the confirm text).
 */
export function moveDialogStep(
  game: GameView,
  parent: string,
  result: MoveResult | undefined,
  started: boolean,
  downloading: boolean,
): MoveDialogState {
  const target = moveTarget(game.folder, parent);
  if (result) {
    return result.ok ? { step: "done", warning: result.warning } : { step: "failed", reason: result.reason };
  }
  if (game.moving) {
    return { step: "moving", bytesDone: game.moving.bytes_done, bytesTotal: game.moving.bytes_total };
  }
  if (started) {
    // The backend accepted the move but its end never reached the page (a resync dropped it): the stored folder tells.
    return { step: "ended", moved: game.folder === target };
  }
  return { step: "confirm", target, downloading };
}

/** A move that ended well and has nothing to tell closes its dialog by itself. */
export function closesItself(result: MoveResult | undefined): boolean {
  return result?.ok === true && result.warning === null;
}
