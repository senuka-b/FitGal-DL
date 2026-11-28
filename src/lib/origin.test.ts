import { describe, expect, it } from "vitest";
import type { Origin } from "./api";
import { nextSource, originLine, originTooltip } from "./origin";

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

  it("shows a post as host and path with the release", () => {
    const origin: Origin = {
      kind: "page",
      url: "https://fitgirl-repacks.site/the-last-of-us-part-1/",
    };
    expect(originLine(origin, "The Last of Us - Part I")).toBe(
      "From fitgirl-repacks.site/the-last-of-us-part-1 · FitGirl release: The Last of Us - Part I",
    );
  });

  it("shows a paste without its address", () => {
    const origin: Origin = {
      kind: "page",
      url: "https://paste.fitgirl-repacks.site/?0123456789abcdef#secretkey",
    };
    const line = originLine(origin, null);
    expect(line).toBe("From a FitGirl paste");
    expect(line).not.toContain("secretkey");
  });

  it("shows a game added from disk", () => {
    expect(originLine({ kind: "local" }, null)).toBe("Added from disk");
  });
});

describe("originTooltip", () => {
  it("never_contains_a_fragment", () => {
    const origin: Origin = {
      kind: "page",
      url: "https://paste.fitgirl-repacks.site/?0123456789abcdef#secretkey",
    };
    const tip = originTooltip(origin, null);
    expect(tip).not.toContain("#");
    expect(tip).not.toContain("secretkey");
    expect(tip).toContain("From a FitGirl paste");
  });

  it("adds the full post address", () => {
    const origin: Origin = { kind: "page", url: "https://fitgirl-repacks.site/x/?a=1#frag" };
    expect(originTooltip(origin, "X")).toBe(
      "From fitgirl-repacks.site/x · FitGirl release: X\nhttps://fitgirl-repacks.site/x/?a=1",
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
