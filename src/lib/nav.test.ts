import { describe, expect, it } from "vitest";
import { activeTab, escapeStep, type View } from "./nav";

describe("activeTab", () => {
  it("maps views to tabs", () => {
    expect(activeTab("dashboard")).toBe("games");
    expect(activeTab("library")).toBe("games");
    expect(activeTab("browse")).toBe("browse");
    expect(activeTab("settings")).toBeNull();
  });
});

describe("escapeStep", () => {
  const state = (view: View, selecting = false, postOpen = false) => ({ view, selecting, postOpen });

  it("ends select mode first, whatever the view", () => {
    for (const view of ["library", "dashboard", "settings", "browse"] as const) {
      expect(escapeStep(state(view, true, true))).toBe("end-select");
    }
  });

  it("closes an open post on Browse", () => {
    expect(escapeStep(state("browse", false, true))).toBe("close-post");
  });

  it("leaves Settings", () => {
    expect(escapeStep(state("settings"))).toBe("leave-settings");
  });

  it("takes a game's page to My games", () => {
    expect(escapeStep(state("library"))).toBe("to-games");
  });

  it("does nothing on My games or on Browse without a post", () => {
    expect(escapeStep(state("dashboard"))).toBeNull();
    expect(escapeStep(state("browse"))).toBeNull();
  });
});
