// Tests for the keyboard shortcut mapping.

import { describe, expect, it } from "vitest";
import { shortcutFor } from "./keys";
import type { KeyPress } from "./keys";

function press(key: string, over: Partial<KeyPress> = {}): KeyPress {
  return {
    key,
    ctrl: false,
    meta: false,
    alt: false,
    place: "body",
    dialogOpen: false,
    view: "library",
    ...over,
  };
}

describe("shortcutFor", () => {
  it("pastes on Ctrl V in the body", () => {
    expect(shortcutFor(press("v", { ctrl: true }))).toBe("paste");
  });
  it("leaves Ctrl V alone inside a text field", () => {
    expect(shortcutFor(press("v", { ctrl: true, place: "text" }))).toBeNull();
  });
  it("pastes on Meta V", () => {
    expect(shortcutFor(press("V", { meta: true }))).toBe("paste");
  });
  it("ignores Ctrl Alt V", () => {
    expect(shortcutFor(press("v", { ctrl: true, alt: true }))).toBeNull();
  });
  it("toggles on Space in the body and the sidebar", () => {
    expect(shortcutFor(press(" "))).toBe("toggle");
    expect(shortcutFor(press(" ", { place: "sidebar" }))).toBe("toggle");
  });
  it("leaves Space alone on another focused control", () => {
    expect(shortcutFor(press(" ", { place: "other" }))).toBeNull();
  });
  it("retries on R outside text fields only", () => {
    expect(shortcutFor(press("r", { place: "text" }))).toBeNull();
    expect(shortcutFor(press("R"))).toBe("retry");
  });
  it("ignores Ctrl R", () => {
    expect(shortcutFor(press("r", { ctrl: true }))).toBeNull();
  });
  it("removes on Delete in the sidebar", () => {
    expect(shortcutFor(press("Delete", { place: "sidebar" }))).toBe("remove");
  });
  it("moves with the arrow keys", () => {
    expect(shortcutFor(press("ArrowDown"))).toBe("down");
    expect(shortcutFor(press("ArrowUp"))).toBe("up");
  });
  it("escapes even from a text field", () => {
    expect(shortcutFor(press("Escape", { place: "text" }))).toBe("escape");
  });
  it("does nothing while a dialog is open", () => {
    expect(shortcutFor(press("v", { ctrl: true, dialogOpen: true }))).toBeNull();
    expect(shortcutFor(press("Escape", { dialogOpen: true }))).toBeNull();
    expect(shortcutFor(press(" ", { dialogOpen: true }))).toBeNull();
  });
  it("ignores game shortcuts in the settings view", () => {
    expect(shortcutFor(press(" ", { view: "settings" }))).toBeNull();
    expect(shortcutFor(press("ArrowDown", { view: "settings" }))).toBeNull();
  });
  it("escapes in the settings view", () => {
    expect(shortcutFor(press("Escape", { view: "settings" }))).toBe("escape");
  });
  it("ignores game shortcuts in the browse view", () => {
    expect(shortcutFor(press("r", { view: "browse" }))).toBeNull();
    expect(shortcutFor(press(" ", { view: "browse" }))).toBeNull();
    expect(shortcutFor(press("ArrowDown", { view: "browse" }))).toBeNull();
    expect(shortcutFor(press("Delete", { view: "browse" }))).toBeNull();
  });
  it("escapes and pastes in the browse view", () => {
    expect(shortcutFor(press("Escape", { view: "browse" }))).toBe("escape");
    expect(shortcutFor(press("v", { ctrl: true, view: "browse" }))).toBe("paste");
  });
  it("escapes in the dashboard view", () => {
    expect(shortcutFor(press("Escape", { view: "dashboard" }))).toBe("escape");
  });
  it("keeps the arrow shortcuts in the dashboard view", () => {
    expect(shortcutFor(press("ArrowUp", { view: "dashboard" }))).toBe("up");
    expect(shortcutFor(press("ArrowDown", { view: "dashboard" }))).toBe("down");
  });
  it("opens the palette on Ctrl K everywhere", () => {
    for (const place of ["text", "body", "other"] as const) {
      expect(shortcutFor(press("k", { ctrl: true, place }))).toBe("palette");
    }
    expect(shortcutFor(press("k", { ctrl: true, view: "browse" }))).toBe("palette");
    expect(shortcutFor(press("k", { ctrl: true, view: "settings" }))).toBe("palette");
  });
  it("opens the palette on Meta K and uppercase K", () => {
    expect(shortcutFor(press("k", { meta: true }))).toBe("palette");
    expect(shortcutFor(press("K", { ctrl: true }))).toBe("palette");
  });
  it("ignores Ctrl K while a dialog is open and Ctrl Alt K", () => {
    expect(shortcutFor(press("k", { ctrl: true, dialogOpen: true }))).toBeNull();
    expect(shortcutFor(press("k", { ctrl: true, alt: true }))).toBeNull();
  });
});
