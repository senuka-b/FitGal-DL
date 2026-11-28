import { describe, it, expect } from "vitest";
import type { Install, LibraryView } from "./api";
import { defaultLaunch } from "./launch";
import type { GameView } from "./api";
import {
  formatLastPlayed,
  formatPlayTime,
  gameFolder,
  installActions,
  isLocal,
  libraryLine,
  libraryReady,
} from "./library";
import { applyLibraryEvent, coversToLoad } from "./library.svelte";

function view(install: Install, patch: Partial<LibraryView> = {}): LibraryView {
  return {
    game: "g1",
    install,
    install_folder: null,
    executable: null,
    executable_chosen: false,
    has_cover: false,
    play_seconds: 0,
    last_played: null,
    playing: false,
    repack: { setup_name: "setup.exe", checksum_files: 2 },
    candidates: [],
    last_error: null,
    launch: defaultLaunch(),
    ...patch,
  };
}

const noRepack = { repack: null };

describe("installActions", () => {
  it("is hidden before extraction finished while not checked", () => {
    expect(installActions(undefined, false).stage).toBe("hidden");
    expect(installActions(view({ state: "not_checked" }), false)).toEqual({
      stage: "hidden",
      primary: null,
      secondary: [],
    });
  });
  it("shows a game with an entry past not_checked even when extraction is not done", () => {
    expect(installActions(view({ state: "installed" }), false).stage).toBe("installed");
  });
  it("not_checked with a repack checks files; without one only I installed it", () => {
    expect(installActions(view({ state: "not_checked" }), true)).toEqual({
      stage: "not_checked",
      primary: "check",
      secondary: ["i_installed"],
    });
    expect(installActions(undefined, true)).toEqual({
      stage: "not_checked",
      primary: "i_installed",
      secondary: [],
    });
    expect(installActions(view({ state: "not_checked" }, noRepack), true)).toEqual({
      stage: "not_checked",
      primary: "i_installed",
      secondary: [],
    });
  });
  it("verifying can be cancelled", () => {
    expect(installActions(view({ state: "verifying", percent: 4 }), true)).toEqual({
      stage: "verifying",
      primary: "cancel_check",
      secondary: [],
    });
  });
  it("verify_failed offers check again and install anyway", () => {
    const set = installActions(view({ state: "verify_failed", bad: 1, message: "x" }), true);
    expect(set.stage).toBe("verify_failed");
    expect(set.primary).toBe("check_again");
    expect(set.secondary).toContain("install_anyway");
  });
  it("ready launches setup", () => {
    expect(installActions(view({ state: "ready", checked: true }), true)).toEqual({
      stage: "ready",
      primary: "launch_setup",
      secondary: ["i_installed"],
    });
  });
  it("setting_up offers I finished installing", () => {
    expect(installActions(view({ state: "setting_up", checked: true }), true)).toEqual({
      stage: "setting_up",
      primary: "i_finished",
      secondary: [],
    });
  });
  it("setup_failed launches again or I installed it", () => {
    expect(installActions(view({ state: "setup_failed", message: "x" }), true)).toEqual({
      stage: "setup_failed",
      primary: "launch_setup",
      secondary: ["i_installed"],
    });
  });
  it("without a repack no state offers check or launch_setup, only i_installed", () => {
    const states: Install[] = [
      { state: "not_checked" },
      { state: "verify_failed", bad: 1, message: "x" },
      { state: "ready", checked: false },
      { state: "setup_failed", message: "x" },
    ];
    for (const install of states) {
      const set = installActions(view(install, noRepack), true);
      const all = [set.primary, ...set.secondary];
      expect(all).toEqual(["i_installed"]);
    }
  });
  it("installed without a folder asks for the folder first", () => {
    const set = installActions(view({ state: "installed" }), true);
    expect(set.primary).toBe("choose_folder");
    expect(set.secondary).not.toContain("play");
    expect(set.secondary).toEqual(["set_cover"]);
  });
  it("installed with a folder but no executable has no play", () => {
    const set = installActions(view({ state: "installed" }, { install_folder: "/g" }), true);
    expect([set.primary, ...set.secondary]).not.toContain("play");
    expect(set.primary).toBe("change_exe");
  });
  it("installed with an executable plays, and offers remove cover only with a cover", () => {
    const plain = installActions(
      view({ state: "installed" }, { install_folder: "/g", executable: "/g/a.exe" }),
      true,
    );
    expect(plain.primary).toBe("play");
    expect(plain.secondary).toEqual(["change_exe", "choose_folder", "set_cover"]);
    const covered = installActions(
      view({ state: "installed" }, { install_folder: "/g", executable: "/g/a.exe", has_cover: true }),
      true,
    );
    expect(covered.secondary).toEqual(["change_exe", "choose_folder", "set_cover", "clear_cover"]);
  });
});

describe("local games", () => {
  const game = (origin: GameView["origin"], extraction: GameView["extraction"]) =>
    ({ origin, extraction, files: [] }) as unknown as GameView;
  const installed = view({ state: "installed" }, { install_folder: "/g", executable: "/g/a.exe" });

  it("isLocal is true only for an origin of kind local", () => {
    expect(isLocal(game({ kind: "local" }, { state: "not_started" }))).toBe(true);
    expect(isLocal(game({ kind: "pasted" }, { state: "not_started" }))).toBe(false);
    expect(isLocal(game(null, { state: "not_started" }))).toBe(false);
  });
  it("libraryReady is true for an extracted game and for a local game", () => {
    expect(libraryReady(game({ kind: "local" }, { state: "not_started" }))).toBe(true);
    expect(libraryReady(game({ kind: "pasted" }, { state: "done", archives_removed: false }))).toBe(true);
    expect(libraryReady(game({ kind: "pasted" }, { state: "not_started" }))).toBe(false);
  });
  it("a local installed game plays and shows the installed line like an extracted one", () => {
    const local = game({ kind: "local" }, { state: "not_started" });
    expect(installActions(installed, libraryReady(local)).primary).toBe("play");
    expect(libraryLine(installed, libraryReady(local))).toEqual({ text: "installed", tone: "neutral" });
  });
  it("gameFolder follows the library's install folder for a local game only", () => {
    const local = { ...game({ kind: "local" }, { state: "not_started" }), folder: "/old" } as GameView;
    const pasted = { ...game({ kind: "pasted" }, { state: "done", archives_removed: false }), folder: "/dl" } as GameView;
    expect(gameFolder(local, installed)).toBe("/g");
    expect(gameFolder(local, undefined)).toBe("/old");
    expect(gameFolder(local, view({ state: "installed" }))).toBe("/old");
    expect(gameFolder(pasted, installed)).toBe("/dl");
  });
});

describe("libraryLine", () => {
  it("is amber for ready", () => {
    expect(libraryLine(view({ state: "ready", checked: true }), true)).toEqual({
      text: "ready to install",
      tone: "amber",
    });
  });
  it("says installing during setup", () => {
    expect(libraryLine(view({ state: "setting_up", checked: true }), true)?.text).toBe("installing");
  });
  it("says installed, with play time when played", () => {
    expect(libraryLine(view({ state: "installed" }), true)).toEqual({ text: "installed", tone: "neutral" });
    expect(libraryLine(view({ state: "installed" }, { play_seconds: 3 * 3600 }), true)?.text).toBe(
      "installed · 3 h played",
    );
  });
  it("says playing", () => {
    expect(libraryLine(view({ state: "installed" }, { playing: true }), true)?.text).toBe("playing");
  });
  it("is hidden when extraction is not done, or there is no view or nothing to say", () => {
    expect(libraryLine(view({ state: "ready", checked: true }), false)).toBeNull();
    expect(libraryLine(undefined, true)).toBeNull();
    expect(libraryLine(view({ state: "not_checked" }), true)).toBeNull();
  });
});

describe("formatPlayTime", () => {
  it("formats the ranges", () => {
    expect(formatPlayTime(0)).toBe("not played");
    expect(formatPlayTime(59)).toBe("<1 min");
    expect(formatPlayTime(60)).toBe("1 min");
    expect(formatPlayTime(3720)).toBe("1 h 2 min");
    expect(formatPlayTime(3 * 3600)).toBe("3 h");
    expect(formatPlayTime(100 * 3600)).toBe("100 h");
  });
});

describe("formatLastPlayed", () => {
  const now = 1_800_000_000;
  it("formats relative times", () => {
    expect(formatLastPlayed(now - 5, now)).toBe("just now");
    expect(formatLastPlayed(now + 30, now)).toBe("just now");
    expect(formatLastPlayed(now - 5 * 60, now)).toBe("5 min ago");
    expect(formatLastPlayed(now - 3 * 3600, now)).toBe("3 h ago");
    expect(formatLastPlayed(now - 86_400, now)).toBe("1 day ago");
    expect(formatLastPlayed(now - 2 * 86_400, now)).toBe("2 days ago");
  });
  it("gives a date after 30 days", () => {
    expect(formatLastPlayed(now - 30 * 86_400, now)).toBe("30 days ago");
    expect(formatLastPlayed(now - 31 * 86_400, now)).toBe(
      new Date((now - 31 * 86_400) * 1000).toISOString().slice(0, 10),
    );
  });
});

describe("applyLibraryEvent", () => {
  it("Changed adds or replaces a view without mutating the input", () => {
    const before = { g1: view({ state: "not_checked" }) };
    const next = applyLibraryEvent(before, { Changed: view({ state: "installed" }) });
    expect(next.g1.install.state).toBe("installed");
    expect(before.g1.install.state).toBe("not_checked");
    const added = applyLibraryEvent({}, { Changed: view({ state: "installed" }, { game: "g2" }) });
    expect(Object.keys(added)).toEqual(["g2"]);
  });
  it("Removed drops the view and ignores an unknown id", () => {
    const before = { g1: view({ state: "installed" }) };
    expect(applyLibraryEvent(before, { Removed: "g1" })).toEqual({});
    expect(applyLibraryEvent(before, { Removed: "nope" })).toBe(before);
  });
  it("VerifyProgress updates a verifying view", () => {
    const before = { g1: view({ state: "verifying", percent: 1 }) };
    const next = applyLibraryEvent(before, { VerifyProgress: { game: "g1", percent: 42 } });
    expect(next.g1.install).toEqual({ state: "verifying", percent: 42 });
  });
  it("VerifyProgress is ignored for an unknown game or a game not verifying", () => {
    const before = { g1: view({ state: "installed" }) };
    expect(applyLibraryEvent({}, { VerifyProgress: { game: "x", percent: 5 } })).toEqual({});
    expect(applyLibraryEvent(before, { VerifyProgress: { game: "g1", percent: 5 } })).toBe(before);
  });
});

describe("coversToLoad", () => {
  it("asks only for covers that exist, are not cached and did not come back empty", () => {
    const views = {
      a: view({ state: "installed" }, { game: "a", has_cover: true }),
      b: view({ state: "installed" }, { game: "b", has_cover: true }),
      c: view({ state: "installed" }, { game: "c", has_cover: true }),
      d: view({ state: "installed" }, { game: "d", has_cover: false }),
    };
    expect(coversToLoad(views, { b: "data:x" }, new Set(["c"]))).toEqual(["a"]);
  });
});
