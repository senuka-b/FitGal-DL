// Moving a game's folder: when it is allowed, where the folder lands, and the
// words of the move dialog. Pure: no DOM and no backend calls.

import type { GameView, LibraryView } from "./api";
import { formatBytes } from "./format";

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

/** Where the dialog is in the move. */
export type MoveDialogState =
  | { step: "confirm"; target: string; downloading: boolean }
  | { step: "moving"; bytesDone: number; bytesTotal: number }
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
                percent: Math.min(100, Math.floor((s.bytesDone / s.bytesTotal) * 100)),
                text: `${formatBytes(s.bytesDone)} / ${formatBytes(s.bytesTotal)}`,
              }
            : { percent: null, text: "Moving…" },
        secondary: "Cancel move",
      };
    case "failed":
      return { title: TITLE, body: s.reason, primary: "Close" };
    case "done":
      return { title: TITLE, ...(s.warning === null ? {} : { note: s.warning }), primary: "Close" };
  }
}
