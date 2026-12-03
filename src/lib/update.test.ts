import { describe, expect, it } from "vitest";
import type { UpdateView } from "./api";
import { updateDialogView, updateMarkText } from "./update";

function view(patch: Partial<UpdateView>): UpdateView {
  return {
    state: "available",
    version: "0.1.3",
    notes: "Fixes.",
    kind: "inPlace",
    received: 0,
    total: null,
    message: null,
    ...patch,
  };
}

describe("updateDialogView", () => {
  it("offers Update and Later for an in-place update", () => {
    const result = updateDialogView(view({}), 0);
    expect(result.title).toBe("Update to v0.1.3");
    expect(result.primary).toBe("Update");
    expect(result.secondary).toBe("Later");
    expect(result.note).toBeUndefined();
  });

  it("says a manual install cannot update itself", () => {
    const result = updateDialogView(view({ kind: "manual" }), 0);
    expect(result.note).toBe("This install can't update itself.");
    expect(result.primary).toBe("Open download page");
    expect(result.secondary).toBe("Later");
  });

  it("warns how many downloads pause when ready", () => {
    const result = updateDialogView(view({ state: "ready" }), 3);
    expect(result.title).toBe("Restart to update");
    expect(result.note).toBe("3 downloads will pause and continue after the restart.");
    expect(result.primary).toBe("Restart now");
    expect(result.secondary).toBe("Later");
  });

  it("gives no note when nothing is downloading", () => {
    expect(updateDialogView(view({ state: "ready" }), 0).note).toBeUndefined();
  });

  it("uses the singular for one download", () => {
    expect(updateDialogView(view({ state: "ready" }), 1).note).toBe(
      "1 download will pause and continue after the restart.",
    );
  });

  it("shows no buttons while installing", () => {
    const result = updateDialogView(view({ state: "installing" }), 2);
    expect(result.body).toBe("Saving and restarting…");
    expect(result.primary).toBeUndefined();
    expect(result.secondary).toBeUndefined();
  });

  it("shows the message and Retry when failed", () => {
    const result = updateDialogView(view({ state: "failed", message: "network down" }), 0);
    expect(result.body).toBe("network down");
    expect(result.primary).toBe("Retry");
    expect(result.secondary).toBe("Later");
    expect(result.progress).toBeUndefined();
  });

  it("shows progress and Hide while downloading", () => {
    const result = updateDialogView(view({ state: "downloading", received: 5_000_000, total: 10_000_000 }), 0);
    expect(result.progress).toEqual({ percent: 50, text: "5.0 MB / 10.0 MB" });
    expect(result.secondary).toBe("Hide");
    expect(result.primary).toBeUndefined();
  });

  it("shows received bytes alone when the total is unknown", () => {
    const result = updateDialogView(view({ state: "downloading", received: 2_000_000, total: null }), 0);
    expect(result.progress).toEqual({ percent: null, text: "2.0 MB" });
  });
});

describe("updateMarkText", () => {
  it("shows the percentage while downloading", () => {
    expect(updateMarkText(view({ state: "downloading", received: 42, total: 100 }))).toBe("UPDATE 42%");
  });

  it("is plain UPDATE otherwise", () => {
    expect(updateMarkText(view({}))).toBe("UPDATE");
    expect(updateMarkText(view({ state: "downloading", received: 1, total: null }))).toBe("UPDATE");
  });
});
