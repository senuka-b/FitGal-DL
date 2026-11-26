import { describe, expect, it } from "vitest";
import { INITIAL_SIDEBAR, isCollapsed, leftDashboard, railLabel, toggled } from "./sidebar";

describe("sidebar collapse state", () => {
  it("starts expanded in the library", () => {
    expect(isCollapsed(INITIAL_SIDEBAR, false)).toBe(false);
  });

  it("collapses when the Dashboard opens", () => {
    expect(isCollapsed(INITIAL_SIDEBAR, true)).toBe(true);
  });

  it("restores the earlier expanded state after leaving the Dashboard", () => {
    const state = leftDashboard(INITIAL_SIDEBAR);
    expect(isCollapsed(state, false)).toBe(false);
  });

  it("restores the earlier collapsed state after leaving the Dashboard", () => {
    const collapsed = toggled(INITIAL_SIDEBAR, false);
    const state = leftDashboard(toggled(collapsed, true));
    expect(isCollapsed(state, true)).toBe(true);
    expect(isCollapsed(state, false)).toBe(true);
  });

  it("keeps a manual expand on the Dashboard until the user leaves", () => {
    const expanded = toggled(INITIAL_SIDEBAR, true);
    expect(isCollapsed(expanded, true)).toBe(false);
    expect(isCollapsed(leftDashboard(expanded), true)).toBe(true);
  });

  it("does not change the library choice when toggled on the Dashboard", () => {
    const state = toggled(INITIAL_SIDEBAR, true);
    expect(isCollapsed(state, false)).toBe(false);
  });

  it("changes the library choice when toggled in the library", () => {
    const state = toggled(INITIAL_SIDEBAR, false);
    expect(isCollapsed(state, false)).toBe(true);
    expect(isCollapsed(toggled(state, false), false)).toBe(false);
  });

  it("returns the same object when there is no override to drop", () => {
    expect(leftDashboard(INITIAL_SIDEBAR)).toBe(INITIAL_SIDEBAR);
  });
});

describe("rail label", () => {
  it("names the game and its status", () => {
    expect(railLabel("Doom", "downloading")).toBe("Doom, downloading");
  });

  it("adds the failed note when there is one", () => {
    expect(railLabel("Doom", "downloading", "2 failed")).toBe("Doom, downloading, 2 failed");
    expect(railLabel("Doom", "downloading", null)).toBe("Doom, downloading");
  });
});
