// The library (install state per game) as reactive state, keyed by game id.
// It listens to `library-event` and `library-resync`, like the queue store.

import * as api from "./api";
import { SvelteSet } from "svelte/reactivity";
import { untrack } from "svelte";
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

/** Cover data URLs by game id, fetched once per cover; absent while a game has none. */
export const coverCache: Record<GameId, string> = $state({});
/** Games whose cover is being fetched right now; reactive so a cover can shimmer. */
const loadingCovers = new SvelteSet<GameId>();

/** True while the game's cover is being fetched. */
export function coverLoading(id: GameId): boolean {
  return loadingCovers.has(id);
}

const staleCovers = new Set<GameId>();
/** Games whose cover fetch came back empty; not asked again until `has_cover` flips. */
const emptyCovers = new Set<GameId>();

/** The games whose cover should be fetched: has one, not cached, not known empty. */
export function coversToLoad(
  views: Record<GameId, LibraryView>,
  cached: Record<GameId, string>,
  empty: ReadonlySet<GameId>,
): GameId[] {
  return Object.entries(views)
    .filter(([id, view]) => view.has_cover && !(id in cached) && !empty.has(id))
    .map(([id]) => id);
}

/**
 * Fetches a game's cover into the cache. A failed fetch leaves the cache as it
 * was. A request that arrives during a fetch (the cover was replaced) runs again after it.
 */
export async function loadCover(id: GameId): Promise<void> {
  // Read untracked: the caller may be an effect, which must not depend on the guard.
  if (untrack(() => loadingCovers.has(id))) {
    staleCovers.add(id);
    return;
  }
  loadingCovers.add(id);
  try {
    do {
      staleCovers.delete(id);
      try {
        const url = await api.libraryCover(id);
        if (url === null) {
          delete coverCache[id];
          emptyCovers.add(id);
        } else {
          coverCache[id] = url;
          emptyCovers.delete(id);
        }
      } catch {
        // The tile falls back to the generated cover.
      }
    } while (staleCovers.has(id));
  } finally {
    loadingCovers.delete(id);
  }
}

/**
 * Brings the cache in line with the views: fetches the cover of a game that
 * has one and no cached copy, and drops the copy of a game that lost it.
 */
export function syncCovers(views: Record<GameId, LibraryView>): void {
  for (const id of emptyCovers) {
    if (!views[id]?.has_cover) emptyCovers.delete(id);
  }
  // A cover already being fetched is not asked for again: the effect that calls
  // this re-runs whenever the cache changes, and a repeat request would mark the
  // running fetch stale and fetch the same cover a second time.
  for (const id of coversToLoad(views, coverCache, emptyCovers)) {
    if (!untrack(() => loadingCovers.has(id))) void loadCover(id);
  }
  for (const id of Object.keys(coverCache)) {
    if (!views[id]?.has_cover) delete coverCache[id];
  }
}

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
