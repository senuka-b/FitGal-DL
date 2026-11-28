import { flushSync } from "svelte";
import { describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  libraryCover: vi.fn(),
}));

vi.mock("./api", () => api);

import type { LibraryView } from "./api";
import { coverCache, coverLoading, syncCovers } from "./library.svelte";

function views(...ids: string[]): Record<string, LibraryView> {
  return Object.fromEntries(
    ids.map((id) => [id, { game: id, has_cover: true } as unknown as LibraryView]),
  );
}

// A fetch the test settles by hand.
function deferred(): { promise: Promise<string | null>; resolve: (value: string | null) => void } {
  let resolve!: (value: string | null) => void;
  const promise = new Promise<string | null>((ok) => {
    resolve = ok;
  });
  return { promise, resolve };
}

describe("syncCovers inside an effect", () => {
  it("fetches each cover once while another cover is still loading", async () => {
    const first = deferred();
    const second = deferred();
    api.libraryCover.mockImplementation((id: string) => (id === "c1" ? first.promise : second.promise));
    const current = views("c1", "c2");
    const stop = $effect.root(() => {
      $effect(() => {
        syncCovers(current);
      });
    });
    flushSync();
    await vi.waitFor(() => expect(api.libraryCover).toHaveBeenCalledTimes(2));

    // c1 lands while c2 is in flight: the cache write re-runs the effect.
    first.resolve("data:c1");
    await vi.waitFor(() => expect(coverCache["c1"]).toBe("data:c1"));
    flushSync();
    expect(coverLoading("c2")).toBe(true);

    second.resolve("data:c2");
    await vi.waitFor(() => expect(coverLoading("c2")).toBe(false));
    flushSync();
    stop();
    expect(coverCache["c2"]).toBe("data:c2");
    expect(api.libraryCover).toHaveBeenCalledTimes(2);
  });
});
