// The library (install state per game) as reactive state, keyed by game id.
// It listens to `library-event` and `library-resync`, like the queue store.

import * as api from "./api";
import type { GameId, LibraryEvent, LibraryView } from "./api";

/** Applies one event to the map and returns the next map; the input is not changed. */
export function applyLibraryEvent(
  views: Record<GameId, LibraryView>,
  event: LibraryEvent,
): Record<GameId, LibraryView> {
  if ("Changed" in event) {
    return { ...views, [event.Changed.game]: event.Changed };
  }
  if ("Removed" in event) {
    if (!(event.Removed in views)) return views;
    const next = { ...views };
    delete next[event.Removed];
    return next;
  }
  const { game, percent } = event.VerifyProgress;
  const view = views[game];
  if (!view || view.install.state !== "verifying") return views;
  return { ...views, [game]: { ...view, install: { state: "verifying", percent } } };
}

/** The views by game id. Filled by `startLibrary()`. */
export const libraryStore: { views: Record<GameId, LibraryView> } = $state({ views: {} });

let started: Promise<() => void> | null = null;

/**
 * Listens first, then fetches the snapshot, so no event falls between; events
 * that arrive during a fetch are applied after it. Starts once; resolves to a
 * function that stops listening. Failures of the snapshot go to `onError`.
 */
export function startLibrary(onError: (error: unknown) => void = () => {}): Promise<() => void> {
  if (started) return started;
  started = (async () => {
    let held: LibraryEvent[] | null = null;
    let refreshing = false;
    let again = false;

    async function refresh(): Promise<void> {
      if (refreshing) {
        again = true;
        return;
      }
      refreshing = true;
      try {
        do {
          again = false;
          held = [];
          try {
            const list = await api.librarySnapshot();
            libraryStore.views = Object.fromEntries(list.map((view) => [view.game, view]));
          } catch (error) {
            onError(error);
          }
          const pending: LibraryEvent[] = held;
          held = null;
          for (const event of pending) libraryStore.views = applyLibraryEvent(libraryStore.views, event);
        } while (again);
      } finally {
        held = null;
        refreshing = false;
      }
    }

    const offEvent = await api.onLibraryEvent((event) => {
      if (held) held.push(event);
      else libraryStore.views = applyLibraryEvent(libraryStore.views, event);
    });
    const offResync = await api.onLibraryResync(() => void refresh());
    await refresh();
    return () => {
      offEvent();
      offResync();
      started = null;
    };
  })();
  return started;
}
