// Small types shared by the library components and App.svelte.

import type { FileId, GameId, LibraryView, Target } from "./api";

/**
 * Runs a backend command for a component. Resolves to `true` on success; on
 * failure it shows the error strip and resolves to `false`.
 */
export type Run = (action: () => Promise<unknown>) => Promise<boolean>;

/** A request to remove a file, a game, a set of checked files or a set of checked games, waiting for the user to confirm. */
export interface RemoveRequest {
  target: Target | { files: FileId[] } | { games: GameId[] };
  /** Name shown in the confirmation text (a filename, a game name or "3 files"). */
  name: string;
  /** For a `files` target: the game the files belong to, to word the dialog. `fileCount` reads the live count when the dialog renders. */
  game?: { id: GameId; name: string; fileCount: () => number };
}

/** The file ids of a file-set target, else null. */
export function filesOf(target: RemoveRequest["target"]): FileId[] | null {
  return typeof target === "object" && "files" in target ? target.files : null;
}

/** The game ids of a game-set target, else null. */
export function gamesOf(target: RemoveRequest["target"]): GameId[] | null {
  return typeof target === "object" && "games" in target ? target.games : null;
}

/**
 * The wording of the remove dialog for a set of games: `inLibrary` of the `count` have library state
 * to forget, `local` of them were added from disk (their folders are never touched).
 */
export function bulkRemoveText(
  count: number,
  inLibrary: number,
  local = 0,
): { title: string; note: string | null } {
  const title = `Remove ${count} ${count === 1 ? "game" : "games"}?`;
  if (local > 0 && local === count) return { title, note: "Their folders and files stay on disk." };
  if (inLibrary === 0) return { title, note: null };
  const verb = inLibrary === 1 ? "is" : "are";
  return {
    title,
    note: `${inLibrary} of them ${verb} in the library: removing forgets their play time and chosen executable. Install folders are never touched.`,
  };
}

/**
 * The label of the delete switch for a set of games, or null when every game is local and there is
 * nothing to delete. A mixed set says the switch only reaches the downloaded games.
 */
export function bulkDeleteSwitch(count: number, local: number): string | null {
  if (count > 0 && local >= count) return null;
  return local === 0
    ? "Also delete downloaded files"
    : "Also delete downloaded files (applies only to downloaded games)";
}

/** Whether removing `count` files leaves the game with none, so it goes too. */
export function coversWholeGame(count: number, fileCount: number): boolean {
  return count >= fileCount;
}

/** Whether the library holds something about a game that removing it loses: an installed game, a chosen executable or play time. */
export function libraryHasState(view: LibraryView | undefined): boolean {
  if (view === undefined) return false;
  return view.install.state === "installed" || view.executable_chosen || view.play_seconds > 0;
}

/** The wording of the remove dialog for a set of files in one game. */
export interface RemoveText {
  title: string;
  /** Set when the removal covers every file, so the game goes too. */
  warning: string | null;
  /** Set for a local game: what stays on disk. */
  note: string | null;
  /** False for a local game: there is nothing downloaded to delete. */
  deleteSwitch: boolean;
  /** Note shown while the delete switch is off. */
  keeps: string;
  /** Note shown while the delete switch is on. */
  deletes: string;
}

/** `fileName` is the one file's name, used in the title when `count` is 1. */
export function removeText(
  count: number,
  coversWholeGame: boolean,
  gameName: string,
  fileName: string,
  forgetsLibrary = false,
  local = false,
): RemoveText {
  if (local) {
    return {
      title: `Remove ${gameName} from My games?`,
      warning: null,
      note: "Its folder and files stay on disk.",
      deleteSwitch: false,
      keeps: "",
      deletes: "",
    };
  }
  const subject = count === 1 ? fileName : `${count} files`;
  return {
    title: `Remove ${subject} from ${gameName}?`,
    warning: coversWholeGame
      ? forgetsLibrary
        ? "This removes the game too, and forgets it in the library (play time and the chosen executable)."
        : "This removes the game too."
      : null,
    note: null,
    deleteSwitch: true,
    keeps: "Keeps the downloaded bytes on disk.",
    deletes:
      count === 1
        ? "Deletes the downloaded file. The game folder and unpacked files stay."
        : `Deletes the downloaded files of these ${count} files. The game folder and unpacked files stay.`,
  };
}
