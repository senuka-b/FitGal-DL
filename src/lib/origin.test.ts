import { describe, expect, it } from "vitest";
import type { Origin } from "./api";
import { nextSource, originLine } from "./origin";

describe("originLine", () => {
  it("shows a pasted batch with its release", () => {
    expect(originLine({ kind: "pasted" }, "The Last of Us - Part I")).toBe(
      "Pasted by hand · FitGirl release: The Last of Us - Part I",
    );
  });

  it("shows a text file import without a release part when there is none", () => {
    expect(originLine({ kind: "text_file", name: "tlou.txt" }, null)).toBe("From tlou.txt");
  });

  it("says the origin is not recorded when it is unknown", () => {
    expect(originLine(null, "Stellaris")).toBe(
      "Origin not recorded · FitGirl release: Stellaris",
    );
  });
});

describe("nextSource", () => {
  const imported: Origin = { kind: "text_file", name: "tlou.txt" };
  const pasted: Origin = { kind: "pasted" };

  it("records an import with the file name", () => {
    expect(nextSource(pasted, { kind: "import", name: "tlou.txt" })).toEqual(imported);
  });

  it("goes back to pasted when links are pasted after an import", () => {
    expect(nextSource(imported, { kind: "paste" })).toEqual(pasted);
  });

  it("keeps the import while the user types", () => {
    expect(nextSource(imported, { kind: "type" })).toEqual(imported);
  });

  it("records an import after a paste", () => {
    expect(nextSource(pasted, { kind: "import", name: "tlou.txt" })).toEqual(imported);
  });

  it("goes back to pasted on reset from any source", () => {
    expect(nextSource(imported, { kind: "reset" })).toEqual(pasted);
    expect(nextSource(pasted, { kind: "reset" })).toEqual(pasted);
  });
});
