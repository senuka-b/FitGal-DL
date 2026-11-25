import { describe, expect, it } from "vitest";
import { originLine, sourceAfterImport, sourceAfterPaste } from "./origin";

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

describe("batch source rules", () => {
  it("records a text file import with the file name", () => {
    expect(sourceAfterImport("tlou.txt")).toEqual({ kind: "text_file", name: "tlou.txt" });
  });

  it("records a paste as pasted", () => {
    expect(sourceAfterPaste()).toEqual({ kind: "pasted" });
  });
});
