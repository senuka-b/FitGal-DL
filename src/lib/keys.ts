// Keyboard shortcuts: maps a key press plus where focus sits to an action name.
import type { View } from "./nav";

/** What a key press asks the library window to do. */
export type Shortcut =
  | "paste"
  | "toggle"
  | "retry"
  | "remove"
  | "up"
  | "down"
  | "escape"
  | "palette";

/** Where keyboard focus sits: a text field, the page body, a sidebar game, or another control. */
export type FocusPlace = "text" | "body" | "sidebar" | "other";

/** A key press together with the context needed to interpret it. */
export interface KeyPress {
  key: string;
  ctrl: boolean;
  meta: boolean;
  alt: boolean;
  place: FocusPlace;
  dialogOpen: boolean;
  view: View;
}

/** Returns the shortcut a key press triggers, or `null` when it is not ours. */
export function shortcutFor(press: KeyPress): Shortcut | null {
  if (press.dialogOpen) return null;
  const command = press.ctrl || press.meta;
  if (command && !press.alt && press.key.toLowerCase() === "k") return "palette";
  if (press.key === "Escape") return "escape";
  if (press.place === "text") return null;
  if (command && !press.alt && press.key.toLowerCase() === "v") return "paste";
  if (command || press.alt) return null;
  if (press.view === "settings" || press.view === "browse") return null;

  switch (press.key) {
    case " ":
      return press.place === "body" || press.place === "sidebar" ? "toggle" : null;
    case "r":
    case "R":
      return "retry";
    case "Delete":
      return "remove";
    case "ArrowUp":
      return "up";
    case "ArrowDown":
      return "down";
    default:
      return null;
  }
}

const NOT_TEXT_INPUT: Record<string, true> = {
  checkbox: true,
  radio: true,
  button: true,
  submit: true,
  reset: true,
};

/** Classifies the element that has focus. */
export function focusPlace(target: EventTarget | null): FocusPlace {
  if (!(target instanceof HTMLElement)) return "body";
  if (target === document.body || target === document.documentElement) return "body";
  if (target instanceof HTMLInputElement) {
    if (!(target.type in NOT_TEXT_INPUT)) return "text";
  } else if (target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement) {
    return "text";
  }
  if (target.isContentEditable) return "text";
  if (target.closest("[data-game-id]")) return "sidebar";
  return "other";
}
