import { describe, it, expect } from "vitest";
import type { Settings } from "./api";
import { APPLIES_NOTES, blankToNull, saveState, settingsDirty } from "./settingsForm";

function base(): Settings {
  return {
    max_concurrent: 3,
    download_root: null,
    token_wait_secs: 60,
    browser_path: null,
    show_browser: false,
    notifications: true,
    schedule: {
      enabled: false,
      start_minute: 60,
      end_minute: 480,
      days: [true, true, true, true, true, true, true],
    },
    auto_extract: false,
    extract_target: "subfolder",
    verify_after_extract: true,
    wine_prefix: null,
    proton_path: null,
  };
}

describe("settingsDirty", () => {
  it("is clean for equal snapshots", () => {
    expect(settingsDirty(base(), base())).toBe(false);
  });
  it("is dirty after an edit and clean again after editing back", () => {
    const baseline = base();
    const current = base();
    current.max_concurrent = 5;
    expect(settingsDirty(current, baseline)).toBe(true);
    current.max_concurrent = 3;
    expect(settingsDirty(current, baseline)).toBe(false);
  });
  it("sees a nested schedule.days change", () => {
    const baseline = base();
    const current = base();
    current.schedule.days[2] = false;
    expect(settingsDirty(current, baseline)).toBe(true);
    current.schedule.days[2] = true;
    expect(settingsDirty(current, baseline)).toBe(false);
  });
  it("tells null from a value", () => {
    const current = base();
    current.download_root = "/games";
    expect(settingsDirty(current, base())).toBe(true);
  });
});

describe("the Windows games settings", () => {
  it("treats blank path text as null, otherwise keeps the text", () => {
    expect(blankToNull("")).toBeNull();
    expect(blankToNull("   ")).toBeNull();
    expect(blankToNull("/opt/proton")).toBe("/opt/proton");
  });
  it("round trips the three fields through JSON", () => {
    const form = base();
    form.verify_after_extract = false;
    form.wine_prefix = blankToNull("/home/u/prefix");
    form.proton_path = blankToNull("");
    const back = JSON.parse(JSON.stringify(form)) as Settings;
    expect(back).toEqual(form);
    expect(back.proton_path).toBeNull();
    expect(settingsDirty(back, base())).toBe(true);
  });
  it("sees each new field as a change", () => {
    for (const edit of [
      (s: Settings) => (s.verify_after_extract = false),
      (s: Settings) => (s.wine_prefix = "/w"),
      (s: Settings) => (s.proton_path = "/p"),
    ]) {
      const current = base();
      edit(current);
      expect(settingsDirty(current, base())).toBe(true);
    }
  });
});

describe("saveState", () => {
  const flags = { dirty: false, saving: false, saved: false, failed: false };
  it("is clean with nothing to save", () => {
    expect(saveState(flags)).toEqual({ key: "clean", text: "No changes", canSave: false });
  });
  it("is dirty with edits", () => {
    expect(saveState({ ...flags, dirty: true })).toEqual({
      key: "dirty",
      text: "Unsaved changes",
      canSave: true,
    });
  });
  it("blocks saving while saving", () => {
    expect(saveState({ ...flags, dirty: true, saving: true })).toEqual({
      key: "saving",
      text: "Saving…",
      canSave: false,
    });
  });
  it("says Saved until the next edit", () => {
    expect(saveState({ ...flags, saved: true })).toEqual({ key: "saved", text: "Saved", canSave: false });
    expect(saveState({ ...flags, saved: true, dirty: true }).key).toBe("dirty");
  });
  it("says Not saved after a failure and still allows saving", () => {
    expect(saveState({ ...flags, dirty: true, failed: true })).toEqual({
      key: "failed",
      text: "Not saved",
      canSave: true,
    });
  });
  it("returns to clean when a failed form is edited back to the saved values", () => {
    expect(saveState({ ...flags, failed: true }).key).toBe("clean");
  });
});

describe("APPLIES_NOTES", () => {
  const keys = [
    "max_concurrent",
    "download_root",
    "token_wait_secs",
    "browser_path",
    "show_browser",
    "notifications",
    "auto_extract",
    "extract_target",
    "verify_after_extract",
    "wine_prefix",
    "proton_path",
    "schedule",
  ] as const satisfies readonly (keyof Settings)[];
  it("has a non-empty note for every setting the form shows", () => {
    for (const key of keys) expect(APPLIES_NOTES[key].length).toBeGreaterThan(0);
  });
  it("words the notes as the spec does", () => {
    expect(APPLIES_NOTES.max_concurrent).toBe("Applies now");
    expect(APPLIES_NOTES.download_root).toBe("Next game you add");
    expect(APPLIES_NOTES.show_browser).toBe("Next browser launch");
    expect(APPLIES_NOTES.auto_extract).toBe("Games that finish from now on");
    expect(APPLIES_NOTES.extract_target).toBe("Next extraction");
  });
});
