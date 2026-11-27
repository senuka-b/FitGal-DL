// Tests for the Browse helpers.

import { describe, expect, it } from "vitest";
import type { PostCard, PostDetail } from "./api";
import {
  canDownload,
  cardMeta,
  factRows,
  hasMore,
  ImageQueue,
  mergeHits,
  statusLine,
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
  it("joins repack size and up to two genres", () => {
    const c = card({ repack_size: "37.3 GB", genres: ["RPG", "Open world", "Action"] });
    expect(cardMeta(c)).toBe("37.3 GB · RPG, Open world");
  });
  it("skips missing genres", () => {
    expect(cardMeta(card({ repack_size: "1 GB" }))).toBe("1 GB");
  });
  it("appends Selective", () => {
    expect(cardMeta(card({ repack_size: "1 GB", selective: true }))).toBe("1 GB · Selective");
  });
  it("is empty when there is nothing", () => {
    expect(cardMeta(card())).toBe("");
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
    expect(canDownload(detail({ files: ["a"] }))).toBe(true);
  });
  it("is true with a paste only", () => {
    expect(canDownload(detail({ has_paste: true }))).toBe(true);
  });
  it("is false with neither", () => {
    expect(canDownload(detail())).toBe(false);
  });
});

describe("statusLine", () => {
  it("says Latest repacks for an empty query", () => {
    expect(statusLine({ query: "", total: 10, loading: false, error: "" })).toBe("Latest repacks");
  });
  it("uses the singular for one result", () => {
    expect(statusLine({ query: "doom", total: 1, loading: false, error: "" })).toBe('1 result for "doom"');
  });
  it("counts many results", () => {
    expect(statusLine({ query: "doom", total: 12, loading: false, error: "" })).toBe('12 results for "doom"');
  });
  it("says Searching while a search has no results yet", () => {
    expect(statusLine({ query: "doom", total: 0, loading: true, error: "" })).toBe("Searching…");
  });
  it("keeps Latest repacks while the latest posts load", () => {
    expect(statusLine({ query: "", total: 0, loading: true, error: "" })).toBe("Latest repacks");
  });
  it("shows no count after an error", () => {
    expect(statusLine({ query: "doom", total: 0, loading: false, error: "offline" })).toBe('Results for "doom"');
  });
  it("keeps the count while more pages load", () => {
    expect(statusLine({ query: "doom", total: 12, loading: true, error: "" })).toBe('12 results for "doom"');
  });
});

describe("withoutFailed", () => {
  it("drops null entries and keeps loaded images", () => {
    expect(withoutFailed({ a: "data:a", b: null })).toEqual({ a: "data:a" });
  });
});

describe("mergeHits", () => {
  it("appends new cards in order", () => {
    const a = card({ url: "a" });
    const b = card({ url: "b" });
    const c = card({ url: "c" });
    expect(mergeHits([a], [b, c]).map((x) => x.url)).toEqual(["a", "b", "c"]);
  });
  it("drops URLs already shown, also repeated inside the new page", () => {
    const a = card({ url: "a" });
    const b = card({ url: "b" });
    const merged = mergeHits([a, b], [b, card({ url: "c" }), card({ url: "c" })]);
    expect(merged.map((x) => x.url)).toEqual(["a", "b", "c"]);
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
