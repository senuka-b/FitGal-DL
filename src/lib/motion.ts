// Pure helpers for the game-feel motion. The motion itself is CSS; these only
// carry the numbers and rules that are worth testing.

import type { FileStatus, GameView } from "./api";
import { hasArchive } from "./status";

/** Highest index that still adds delay: the whole list settles within about 330 ms. */
const STAGGER_CAP = 8;
/** Delay added per index, in milliseconds. */
const STAGGER_STEP_MS = 18;

/**
 * Entry delay of the `index`-th element of a list, in whole milliseconds:
 * 18 ms per index, capped at index 8 (144 ms). Negative, NaN or fractional
 * input is floored and never goes below 0.
 */
export function staggerDelayMs(index: number): number {
  if (Number.isNaN(index) || index <= 0) return 0;
  return Math.min(Math.floor(index), STAGGER_CAP) * STAGGER_STEP_MS;
}

/**
 * Whether a file just finished: true only on a transition into `Done`.
 * `previous === null` is the first render (or a snapshot load) and never flashes.
 */
export function becameDone(previous: FileStatus | null, next: FileStatus): boolean {
  return previous !== null && previous !== "Done" && next === "Done";
}

/**
 * How far a game has finished: 0 not done, 1 all files downloaded, 2 downloaded
 * and extracted. Extraction only counts for a game that has an archive.
 */
export function completionStage(game: GameView): 0 | 1 | 2 {
  if (game.status !== "Done") return 0;
  return game.extraction.state === "done" && hasArchive(game.files) ? 2 : 1;
}

/**
 * Whether a game just finished a stage (status turned Done, or extraction turned
 * done): true only when the stage went up. `previous === null` is the first
 * render (or a snapshot load) and never flashes.
 */
export function gameCompleted(previous: number | null, next: number): boolean {
  return previous !== null && next > previous;
}

/** True when the user asked for reduced motion; the CSS block already stops the animations, this keeps the flash state from sticking. */
export function prefersReducedMotion(): boolean {
  return typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
}
