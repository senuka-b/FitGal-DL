// Which file groups are expanded, per game. Held while the app runs and never
// saved, so leaving a game and coming back finds its groups as they were.

import type { GameId } from "./api";

class ExpandedGroups {
  /** The expanded group keys (`groupKey`) of each game. A set is replaced, never changed, so readers update. */
  private byGame = $state<Record<GameId, Set<string>>>({});

  /** The expanded group keys of a game. */
  of(game: GameId): ReadonlySet<string> {
    return this.byGame[game] ?? new Set();
  }

  /** Flips one group of a game. */
  toggle(game: GameId, key: string): void {
    const next = new Set(this.of(game));
    if (!next.delete(key)) next.add(key);
    this.byGame[game] = next;
  }
}

/** The one expansion store. */
export const expandedGroups = new ExpandedGroups();
