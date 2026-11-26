// Small types shared by the library components and App.svelte.

import type { FileId, Target } from "./api";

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
  /** For a `files` target: the game the files belong to, to word the dialog. */
  game?: { name: string; fileCount: number };
}

/** The file ids of a file-set target, else null. */
export function filesOf(target: RemoveRequest["target"]): FileId[] | null {
  return typeof target === "object" && "files" in target ? target.files : null;
}

/** Whether removing `count` files leaves the game with none, so it goes too. */
export function coversWholeGame(count: number, fileCount: number): boolean {
  return count >= fileCount;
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

export function removeText(count: number, coversWholeGame: boolean, gameName: string): RemoveText {
  const files = count === 1 ? "1 file" : `${count} files`;
  return {
    title: `Remove ${files} from ${gameName}?`,
    warning: coversWholeGame ? "This removes the game too." : null,
    keeps: "Keeps the downloaded bytes on disk.",
    deletes:
      count === 1
        ? "Deletes the downloaded file. The game folder and unpacked files stay."
        : `Deletes the downloaded files of these ${count} files. The game folder and unpacked files stay.`,
  };
}
