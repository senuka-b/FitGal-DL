// Small types shared by the library components and App.svelte.

import type { FileId, GameId, LibraryView, Target } from "./api";

/**
 * Runs a backend command for a component. Resolves to `true` on success; on
 * failure it shows the error strip and resolves to `false`.
 */
export type Run = (action: () => Promise<unknown>) => Promise<boolean>;

/** A request to remove a file, a game or a set of checked files, waiting for the user to confirm. */
export interface RemoveRequest {
  target: Target | { files: FileId[] };
  /** Name shown in the confirmation text (a filename, a game name or "3 files"). */
  name: string;
  /** For a `files` target: the game the files belong to, to word the dialog. `fileCount` reads the live count when the dialog renders. */
  game?: { id: GameId; name: string; fileCount: () => number };
}

/** The file ids of a file-set target, else null. */
export function filesOf(target: RemoveRequest["target"]): FileId[] | null {
  return typeof target === "object" && "files" in target ? target.files : null;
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
): RemoveText {
  const subject = count === 1 ? fileName : `${count} files`;
  return {
    title: `Remove ${subject} from ${gameName}?`,
    warning: coversWholeGame
      ? forgetsLibrary
        ? "This removes the game too, and forgets it in the library (play time and the chosen executable)."
        : "This removes the game too."
      : null,
    keeps: "Keeps the downloaded bytes on disk.",
    deletes:
      count === 1
        ? "Deletes the downloaded file. The game folder and unpacked files stay."
        : `Deletes the downloaded files of these ${count} files. The game folder and unpacked files stay.`,
  };
}
