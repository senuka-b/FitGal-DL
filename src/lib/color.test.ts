import { describe, it, expect } from "vitest";
import {
  EXCLUDED_BANDS,
  accentHue,
  contrastRatio,
  coverPattern,
  fnv1a,
  gameAccent,
  hexToOklch,
  oklchToHex,
} from "./color";

const names = (count: number) => Array.from({ length: count }, (_, i) => `Game ${i}`);

function hueDistance(a: number, b: number): number {
  const d = Math.abs(a - b) % 360;
  return Math.min(d, 360 - d);
}

describe("fnv1a", () => {
  it("matches the published test vectors", () => {
    expect(fnv1a("")).toBe(0x811c9dc5);
    expect(fnv1a("a")).toBe(0xe40c292c);
  });
});

describe("gameAccent", () => {
  it("gives the same colour for the same name", () => {
    const first = gameAccent({ name: "Elden Ring" });
    expect(gameAccent({ name: "Elden Ring" })).toBe(first);
    expect(first).toMatch(/^#[0-9a-f]{6}$/);
  });

  it("never picks a hue inside a status band", () => {
    for (const name of names(2000)) {
      const h = accentHue(name);
      for (const band of EXCLUDED_BANDS) {
        expect(hueDistance(h, band.center)).toBeGreaterThanOrEqual(band.halfWidth);
      }
    }
  });

  it("keeps the hue through the hex conversion", () => {
    for (const name of names(200)) {
      const back = hexToOklch(gameAccent({ name })).h;
      expect(hueDistance(back, accentHue(name))).toBeLessThanOrEqual(2);
    }
  });

  it("spreads different names around the wheel", () => {
    const buckets = new Set(names(50).map((n) => Math.floor(accentHue(n) / 30)));
    expect(buckets.size).toBeGreaterThanOrEqual(8);
  });

  it("keeps dark button text readable", () => {
    for (const name of names(2000)) {
      expect(contrastRatio(gameAccent({ name }), "#0a0c0d")).toBeGreaterThanOrEqual(4.5);
    }
  });
});

describe("oklchToHex", () => {
  it("round-trips a known colour", () => {
    expect(oklchToHex(hexToOklch("#7fd6c2"))).toBe("#7fd6c2");
  });
});

describe("coverPattern", () => {
  it("seeds the cover pattern from the name", () => {
    for (const name of names(200)) {
      const p = coverPattern(name);
      expect(coverPattern(name)).toEqual(p);
      expect(Math.abs(p.angle)).toBeGreaterThanOrEqual(20);
      expect(Math.abs(p.angle)).toBeLessThanOrEqual(70);
      expect(Number.isInteger(p.angle)).toBe(true);
      expect(p.stripe).toBeGreaterThanOrEqual(6);
      expect(p.stripe).toBeLessThanOrEqual(18);
      expect(Number.isInteger(p.stripe)).toBe(true);
      expect(p.light).toBe(gameAccent({ name }));
    }
  });
});
