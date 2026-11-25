// Small types shared by the library components and App.svelte.

import type { Target } from "./api";

/**
 * Runs a backend command for a component. Resolves to `true` on success; on
 * failure it shows the error strip and resolves to `false`.
 */
export type Run = (action: () => Promise<unknown>) => Promise<boolean>;

/** A request to remove a file or a game, waiting for the user to confirm. */
export interface RemoveRequest {
  target: Target;
  /** Name shown in the confirmation text (a filename or a game name). */
  name: string;
}
