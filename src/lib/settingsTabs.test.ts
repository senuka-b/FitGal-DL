import { describe, expect, it } from "vitest";
import type { Settings } from "./api";
import { TAB_LABELS, dirtyTabs, tabsFor } from "./settingsTabs";

function base(): Settings {
  return {
    max_concurrent: 2,
    download_root: null,
    token_wait_secs: 20,
    browser_path: null,
    show_browser: false,
    notifications: true,
    schedule: { enabled: false, start_minute: 60, end_minute: 420, days: [true, true, true, true, true, true, true] },
    auto_extract: false,
    extract_target: "subfolder",
    verify_after_extract: false,
    wine_prefix: null,
    proton_path: null,
  };
}

describe("tabsFor", () => {
  it("adds the wine tab last on Linux only", () => {
    const linux = tabsFor(true);
    expect(linux).toHaveLength(5);
    expect(linux[4]).toBe("wine");
    expect(tabsFor(false)).toHaveLength(4);
    expect(tabsFor(false)).not.toContain("wine");
  });

  it("labels every tab", () => {
    expect(TAB_LABELS.wine).toBe("WINE & PROTON");
    expect(TAB_LABELS.downloads).toBe("DOWNLOADS");
  });
});

describe("dirtyTabs", () => {
  const cases: [string, (s: Settings) => void, string][] = [
    ["max_concurrent", (s) => (s.max_concurrent = 4), "downloads"],
    ["notifications", (s) => (s.notifications = false), "downloads"],
    ["schedule.start_minute", (s) => (s.schedule.start_minute = 90), "schedule"],
    ["token_wait_secs", (s) => (s.token_wait_secs = 30), "browser"],
    ["verify_after_extract", (s) => (s.verify_after_extract = true), "extraction"],
    ["proton_path", (s) => (s.proton_path = "/p"), "wine"],
  ];

  for (const [name, change, tab] of cases) {
    it(`marks only ${tab} for ${name}`, () => {
      const current = base();
      change(current);
      expect([...dirtyTabs(current, base())]).toEqual([tab]);
    });
  }

  it("is empty when a field is changed back", () => {
    const current = base();
    current.max_concurrent = 5;
    current.max_concurrent = 2;
    expect(dirtyTabs(current, base()).size).toBe(0);
  });
});
