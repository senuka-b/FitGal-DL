// Which game the library shows as selected after the list of games changes.

import type { GameId } from "./api";

/** What the app remembers about the selection between list changes. */
export interface WantedSelection {
  /** The game selected now, if any. */
  selected: GameId | null;
  /** A game that was just added and should be selected once it shows up in the list. */
  pending: GameId | null;
  /** Position of the selected game in the list the last time it was present. */
  lastIndex: number;
}

/**
 * Picks the game to select: the pending one if it is in the list, else the
 * current one if it is still there, else the game now at the old position
 * (or the last game when the list got shorter). An empty list selects nothing.
 */
export function pickSelection(ids: readonly GameId[], wanted: WantedSelection): GameId | null {
  if (wanted.pending !== null && ids.includes(wanted.pending)) return wanted.pending;
  if (wanted.selected !== null && ids.includes(wanted.selected)) return wanted.selected;
  if (ids.length === 0) return null;
  return ids[Math.min(wanted.lastIndex, ids.length - 1)];
}
