// Pure helpers for the settings tabs: which tabs exist and which hold edits.

import type { Settings } from "./api";

export type SettingsTab = "downloads" | "schedule" | "browser" | "extraction" | "wine";

/** The tab text, in the display face's capitals. */
export const TAB_LABELS: Record<SettingsTab, string> = {
  downloads: "DOWNLOADS",
  schedule: "SCHEDULE",
  browser: "BROWSER",
  extraction: "EXTRACTION",
  wine: "WINE & PROTON",
};

/** The tabs in order; Wine and Proton exist on Linux only. */
export function tabsFor(linux: boolean): SettingsTab[] {
  const tabs: SettingsTab[] = ["downloads", "schedule", "browser", "extraction"];
  if (linux) tabs.push("wine");
  return tabs;
}

/** The tab each setting lives in; the type makes a new `Settings` field a compile error here. */
const TAB_OF: Record<keyof Settings, SettingsTab> = {
  max_concurrent: "downloads",
  download_root: "downloads",
  notifications: "downloads",
  schedule: "schedule",
  token_wait_secs: "browser",
  browser_path: "browser",
  show_browser: "browser",
  auto_extract: "extraction",
  extract_target: "extraction",
  verify_after_extract: "extraction",
  wine_prefix: "wine",
  proton_path: "wine",
};

/** The tabs holding a setting that differs from the baseline (a deep compare, as `settingsDirty`). */
export function dirtyTabs(current: Settings, baseline: Settings): Set<SettingsTab> {
  const dirty = new Set<SettingsTab>();
  for (const key of Object.keys(TAB_OF) as (keyof Settings)[]) {
    if (JSON.stringify(current[key]) !== JSON.stringify(baseline[key])) dirty.add(TAB_OF[key]);
  }
  return dirty;
}
