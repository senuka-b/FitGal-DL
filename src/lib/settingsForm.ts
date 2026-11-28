// Pure helpers for the settings view: when each setting applies, whether the
// form differs from what was last loaded or saved, and the save-state line.

import type { Settings } from "./api";

/** One short "applies when" note per setting the form shows. */
export const APPLIES_NOTES: Record<keyof Settings, string> = {
  max_concurrent: "Applies now",
  download_root: "Next game you add",
  token_wait_secs: "Next browser launch",
  browser_path: "Next browser launch",
  show_browser: "Next browser launch",
  notifications: "Applies now",
  schedule: "Applies now",
  auto_extract: "Games that finish from now on",
  extract_target: "Next extraction",
  verify_after_extract: "Games that finish from now on",
  wine_prefix: "Next setup or game start",
  proton_path: "Next setup or game start",
};

/** A path text field: blank text means "not set" (`null`). */
export function blankToNull(text: string): string | null {
  return text.trim() === "" ? null : text;
}

/**
 * Whether the form differs from the last loaded or saved settings. Both are
 * plain data (numbers, strings, booleans, null, arrays), so a JSON compare is a
 * deep compare; key order is fixed by the `Settings` shape the form clones.
 */
export function settingsDirty(current: Settings, baseline: Settings): boolean {
  return JSON.stringify(current) !== JSON.stringify(baseline);
}

/** Inputs of the save-state line. */
export interface SaveFlags {
  /** The form differs from the baseline. */
  dirty: boolean;
  /** A save is in flight. */
  saving: boolean;
  /** The last save succeeded and nothing was edited since. */
  saved: boolean;
  /** The last save was rejected. */
  failed: boolean;
}

export type SaveStateKey = "clean" | "dirty" | "saving" | "saved" | "failed";

/** What the save line says and whether the Save button is enabled. */
export interface SaveState {
  key: SaveStateKey;
  text: string;
  canSave: boolean;
}

/** Save state by priority: saving, failed, dirty, saved, clean. */
export function saveState(flags: SaveFlags): SaveState {
  if (flags.saving) return { key: "saving", text: "Saving…", canSave: false };
  if (flags.failed && flags.dirty) return { key: "failed", text: "Not saved", canSave: true };
  if (flags.dirty) return { key: "dirty", text: "Unsaved changes", canSave: true };
  if (flags.saved) return { key: "saved", text: "Saved", canSave: false };
  return { key: "clean", text: "No changes", canSave: false };
}
