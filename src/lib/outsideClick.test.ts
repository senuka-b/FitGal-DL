import { describe, expect, it } from "vitest";
import { closesOnRelease, isOutside } from "./outsideClick";

const rect = { left: 10, top: 20, right: 110, bottom: 220 };

describe("isOutside", () => {
  it("is false inside, on the edges and at the corners", () => {
    expect(isOutside(rect, 50, 100)).toBe(false);
    expect(isOutside(rect, 10, 100)).toBe(false);
    expect(isOutside(rect, 110, 100)).toBe(false);
    expect(isOutside(rect, 50, 20)).toBe(false);
    expect(isOutside(rect, 50, 220)).toBe(false);
    expect(isOutside(rect, 10, 20)).toBe(false);
    expect(isOutside(rect, 110, 220)).toBe(false);
  });

  it("is true 1 px beyond each side", () => {
    expect(isOutside(rect, 9, 100)).toBe(true);
    expect(isOutside(rect, 111, 100)).toBe(true);
    expect(isOutside(rect, 50, 19)).toBe(true);
    expect(isOutside(rect, 50, 221)).toBe(true);
  });
});

describe("closesOnRelease", () => {
  it("closes when pressed and released outside", () => {
    expect(closesOnRelease(true, true)).toBe(true);
  });

  it("press inside, release outside does not close", () => {
    expect(closesOnRelease(false, true)).toBe(false);
  });

  it("press outside, release inside does not close", () => {
    expect(closesOnRelease(true, false)).toBe(false);
  });
});
