// Tests for the display formatters in format.ts.
import { describe, expect, it } from "vitest";
import { formatBytes, formatDuration, formatPercent, formatSpeed } from "./format";

describe("formatBytes", () => {
  it.each([
    [0, "0 B"],
    [999, "999 B"],
    [1000, "1.0 KB"],
    [1536, "1.5 KB"],
    [7_200_000, "7.2 MB"],
    [512_000_000, "512 MB"],
    [18_400_000_000, "18.4 GB"],
    [999_999, "1.0 MB"],
    [2.5e12, "2.5 TB"],
    [1e16, "10000 TB"],
    [NaN, "—"],
    [-1, "—"],
  ])("%d -> %s", (input, expected) => {
    expect(formatBytes(input)).toBe(expected);
  });
});

describe("formatSpeed", () => {
  it.each([
    [0, "0 B/s"],
    [3_200_000, "3.2 MB/s"],
  ])("%d -> %s", (input, expected) => {
    expect(formatSpeed(input)).toBe(expected);
  });
});

describe("formatDuration", () => {
  it.each([
    [null, "—"],
    [Infinity, "—"],
    [0, "<1 s"],
    [0.4, "<1 s"],
    [45, "45 s"],
    [60, "1 min"],
    [1620, "27 min"],
    [3900, "1 h 5 min"],
    [7200, "2 h"],
    [90000, "1 d 1 h"],
  ])("%s -> %s", (input, expected) => {
    expect(formatDuration(input)).toBe(expected);
  });
});

describe("formatPercent", () => {
  it.each([
    [0, "0%"],
    [0.623, "62%"],
    [0.999, "99%"],
    [1, "100%"],
    [1.2, "100%"],
    [NaN, "—"],
  ])("%d -> %s", (input, expected) => {
    expect(formatPercent(input)).toBe(expected);
  });
});
