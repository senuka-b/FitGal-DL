import { describe, it, expect } from "vitest";
import { becameDone, staggerDelayMs } from "./motion";

describe("staggerDelayMs", () => {
  it("steps 18 ms per index", () => {
    expect(staggerDelayMs(0)).toBe(0);
    expect(staggerDelayMs(1)).toBe(18);
    expect(staggerDelayMs(3)).toBe(54);
  });
  it("caps at index 8", () => {
    expect(staggerDelayMs(8)).toBe(144);
    expect(staggerDelayMs(9)).toBe(144);
    expect(staggerDelayMs(1000)).toBe(144);
    expect(staggerDelayMs(Infinity)).toBe(144);
  });
  it("is never negative or NaN", () => {
    expect(staggerDelayMs(-1)).toBe(0);
    expect(staggerDelayMs(-Infinity)).toBe(0);
    expect(staggerDelayMs(NaN)).toBe(0);
  });
  it("floors fractions", () => {
    expect(staggerDelayMs(2.9)).toBe(36);
    expect(staggerDelayMs(0.5)).toBe(0);
  });
});

describe("becameDone", () => {
  it("is false on first render", () => {
    expect(becameDone(null, "Done")).toBe(false);
  });
  it("is true on a transition into Done", () => {
    expect(becameDone("Queued", "Done")).toBe(true);
    expect(becameDone("Downloading", "Done")).toBe(true);
    expect(becameDone({ Retrying: { attempt: 1 } }, "Done")).toBe(true);
  });
  it("is false from Done to Done", () => {
    expect(becameDone("Done", "Done")).toBe(false);
  });
  it("is false for any other target", () => {
    expect(becameDone("Downloading", { Failed: "network" })).toBe(false);
    expect(becameDone("Queued", "Paused")).toBe(false);
    expect(becameDone("Done", "Queued")).toBe(false);
  });
});
