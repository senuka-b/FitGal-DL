// Tests for the Browse helpers.

import { describe, expect, it } from "vitest";
import type { PostCard, PostDetail } from "./api";
import {
  canDownload,
  cardMeta,
  factRows,
  hasMore,
  ImageQueue,
  mergeRankedHits,
  nextTab,
  statusLine,
  type BrowseTab,
  withoutFailed,
} from "./browse";

function card(over: Partial<PostCard> = {}): PostCard {
  return {
    url: "https://fitgirl-repacks.site/x/",
    title: "X",
    date: "2026-01-01",
    cover: null,
    genres: [],
    company: null,
    languages: null,
    original_size: null,
    repack_size: null,
    selective: false,
    ...over,
  };
}

function detail(over: Partial<PostDetail> = {}): PostDetail {
  return { card: card(), sections: [], screenshots: [], files: [], has_paste: false, ...over };
}

describe("cardMeta", () => {
  it("joins up to two genres, without the size", () => {
    const c = card({ repack_size: "37.3 GB", genres: ["RPG", "Open world", "Action"] });
    expect(cardMeta(c)).toBe("RPG, Open world");
  });
  it("appends Selective", () => {
    expect(cardMeta(card({ genres: ["RPG", "Open world"], selective: true }))).toBe(
      "RPG, Open world · Selective",
    );
  });
  it("is empty with no genres", () => {
    expect(cardMeta(card({ repack_size: "1 GB" }))).toBe("");
  });
});

describe("factRows", () => {
  it("lists every present fact in order", () => {
    const c = card({
      genres: ["RPG", "Action"],
      company: "Studio",
      languages: "ENG",
      original_size: "50 GB",
      repack_size: "30 GB",
    });
    expect(factRows(c)).toEqual([
      { label: "Genres", value: "RPG, Action" },
      { label: "Company", value: "Studio" },
      { label: "Languages", value: "ENG" },
      { label: "Original size", value: "50 GB" },
      { label: "Repack size", value: "30 GB" },
    ]);
  });
  it("omits absent facts", () => {
    expect(factRows(card({ company: "Studio" }))).toEqual([{ label: "Company", value: "Studio" }]);
  });
});

describe("canDownload", () => {
  it("is true with links", () => {
    expect(canDownload(detail({ files: [{ name: "a", kind: "main", parts: 1, note: null }] }))).toBe(true);
  });
  it("is true with a paste only", () => {
    expect(canDownload(detail({ has_paste: true }))).toBe(true);
  });
  it("is false with neither", () => {
    expect(canDownload(detail())).toBe(false);
  });
});

describe("statusLine", () => {
  const base = { query: "", total: 0, loading: false, error: "" };
  it("names each list", () => {
    expect(statusLine({ ...base, tab: "latest", total: 10 })).toBe("Latest repacks");
    expect(statusLine({ ...base, tab: "today" })).toBe("Top repacks today");
    expect(statusLine({ ...base, tab: "week" })).toBe("Top repacks this week");
    expect(statusLine({ ...base, tab: "month" })).toBe("Top 50 repacks this month");
    expect(statusLine({ ...base, tab: "year" })).toBe("Top 150 repacks this year");
  });
  it("keeps the list name while loading or after an error", () => {
    expect(statusLine({ ...base, tab: "latest", loading: true })).toBe("Latest repacks");
    expect(statusLine({ ...base, tab: "week", error: "offline" })).toBe("Top repacks this week");
  });
  it("uses the singular for one result", () => {
    expect(statusLine({ ...base, tab: "results", query: "doom", total: 1 })).toBe('1 result for "doom"');
  });
  it("counts many results", () => {
    expect(statusLine({ ...base, tab: "results", query: "witcher", total: 12 })).toBe(
      '12 results for "witcher"',
    );
  });
  it("says Searching while a search has no results yet", () => {
    expect(statusLine({ ...base, tab: "results", query: "doom", loading: true })).toBe("Searching…");
  });
  it("shows no count after an error", () => {
    expect(statusLine({ ...base, tab: "results", query: "doom", error: "offline" })).toBe(
      'Results for "doom"',
    );
  });
  it("keeps the count while more pages load", () => {
    expect(statusLine({ ...base, tab: "results", query: "doom", total: 12, loading: true })).toBe(
      '12 results for "doom"',
    );
  });
});

describe("nextTab", () => {
  const tabs: BrowseTab[] = ["latest", "today", "week"];
  it("moves right and left, wrapping", () => {
    expect(nextTab(tabs, "latest", "ArrowRight")).toBe("today");
    expect(nextTab(tabs, "week", "ArrowRight")).toBe("latest");
    expect(nextTab(tabs, "latest", "ArrowLeft")).toBe("week");
  });
  it("jumps to the ends", () => {
    expect(nextTab(tabs, "today", "Home")).toBe("latest");
    expect(nextTab(tabs, "today", "End")).toBe("week");
  });
  it("ignores other keys", () => {
    expect(nextTab(tabs, "today", "a")).toBeNull();
  });
});

describe("withoutFailed", () => {
  it("drops null entries and keeps loaded images", () => {
    expect(withoutFailed({ a: "data:a", b: null })).toEqual({ a: "data:a" });
  });
});

describe("mergeRankedHits", () => {
  it("keeps rank order and drops duplicate URLs", () => {
    const a = { rank: 1, card: card({ url: "a" }) };
    const b = { rank: 2, card: card({ url: "b" }) };
    const merged = mergeRankedHits(
      [a, b],
      [
        { rank: 2, card: card({ url: "b" }) },
        { rank: 3, card: card({ url: "c" }) },
        { rank: 4, card: card({ url: "c" }) },
      ],
    );
    expect(merged.map((x) => x.rank)).toEqual([1, 2, 3]);
    expect(merged[1]).toBe(b);
  });
});

describe("hasMore", () => {
  it("is true while the page is below the total", () => {
    expect(hasMore(1, 3)).toBe(true);
    expect(hasMore(3, 3)).toBe(false);
    expect(hasMore(1, 0)).toBe(false);
  });
});

describe("ImageQueue", () => {
  /** Lets queued promise callbacks run. */
  async function tick() {
    for (let i = 0; i < 10; i += 1) await Promise.resolve();
  }
  /** A load function whose calls stay pending until the test settles them. */
  function controlled() {
    const pending: { url: string; ok: (v: string) => void; fail: () => void }[] = [];
    let inFlight = 0;
    let peak = 0;
    const load = (url: string) =>
      new Promise<string>((ok, reject) => {
        inFlight += 1;
        peak = Math.max(peak, inFlight);
        pending.push({
          url,
          ok: (v) => {
            inFlight -= 1;
            ok(v);
          },
          fail: () => {
            inFlight -= 1;
            reject(new Error("boom"));
          },
        });
      });
    return { load, pending, peak: () => peak };
  }

  it("never exceeds the limit", async () => {
    const c = controlled();
    const q = new ImageQueue(c.load, 3);
    const results = ["a", "b", "c", "d", "e"].map((u) => q.request(u));
    await tick();
    expect(c.pending.length).toBe(3);
    while (c.pending.length > 0) {
      c.pending.shift()!.ok("data");
      await tick();
    }
    expect(await Promise.all(results)).toEqual(Array(5).fill("data"));
    expect(c.peak()).toBe(3);
  });
  it("loads the same URL once", async () => {
    const c = controlled();
    const q = new ImageQueue(c.load);
    const first = q.request("a");
    const second = q.request("a");
    await tick();
    expect(c.pending.length).toBe(1);
    c.pending[0].ok("data");
    expect(await first).toBe("data");
    expect(await second).toBe("data");
  });
  it("frees the slot and resolves null on failure", async () => {
    const c = controlled();
    const q = new ImageQueue(c.load, 1);
    const bad = q.request("a");
    const next = q.request("b");
    await tick();
    c.pending[0].fail();
    expect(await bad).toBeNull();
    await tick();
    expect(c.pending[1].url).toBe("b");
    c.pending[1].ok("data");
    expect(await next).toBe("data");
  });
  it("allows a retry after reset", async () => {
    let calls = 0;
    const q = new ImageQueue(async () => {
      calls += 1;
      return "data";
    });
    await q.request("a");
    await q.request("a");
    expect(calls).toBe(1);
    q.reset();
    await q.request("a");
    expect(calls).toBe(2);
  });
});
