import { describe, it, expect } from "vitest";
import type { FileStatus, FileView, GameStatus, GameView, Install, LibraryView } from "./api";
import { dashboardCards } from "./dashboard";
import { gameSidebarLine } from "./status";
import { defaultLaunch } from "./launch";

const NOW = 1_800_000_000;

function file(id: string, status: FileStatus, done = 0): FileView {
  return {
    id,
    game_id: "x",
    filename: `${id}.bin`,
    link_id: id,
    status,
    bytes_done: done,
    bytes_total: 100,
    attempts: 0,
    last_error: null,
  };
}

function game(id: string, status: GameStatus = "Done", files: FileView[] = [file(`${id}-f`, "Done", 100)]): GameView {
  return {
    id,
    name: id,
    folder: id,
    created_at: 0,
    status,
    bytes_done: 0,
    bytes_total: null,
    files,
    file_groups: [],
    origin: null,
    release: null,
    scheduled: false,
    extraction: { state: "done", archives_removed: false },
    delete_archives: false,
    delete_mode: "after_all",
    moving: null,
    left_out: [],
    left_out_groups: [],
  };
}

function view(id: string, install: Install, patch: Partial<LibraryView> = {}): LibraryView {
  return {
    game: id,
    install,
    install_folder: null,
    executable: null,
    executable_chosen: false,
    has_cover: false,
    play_seconds: 0,
    last_played: null,
    playing: false,
    repack: null,
    candidates: [],
    last_error: null,
    launch: defaultLaunch(),
    ...patch,
  };
}

const installed: Install = { state: "installed" };

describe("dashboardCards order", () => {
  it("puts playing first, then recent, then never played by name, then locked in input order", () => {
    const games = [
      game("locked-b"),
      game("never-z"),
      game("old"),
      game("playing"),
      game("never-a"),
      game("locked-a", "Active", [file("l", "Downloading", 10)]),
      game("recent"),
    ];
    const views = {
      "locked-b": view("locked-b", { state: "ready", checked: true }),
      "never-z": view("never-z", installed),
      old: view("old", installed, { last_played: NOW - 1000, play_seconds: 60 }),
      playing: view("playing", installed, { playing: true, last_played: NOW - 99_999 }),
      "never-a": view("never-a", installed),
      recent: view("recent", installed, { last_played: NOW - 10, play_seconds: 60 }),
    };
    const ids = dashboardCards(games, views, {}, NOW).map((c) => c.id);
    expect(ids).toEqual(["playing", "recent", "old", "never-a", "never-z", "locked-b", "locked-a"]);
  });
});

describe("dashboardCards kinds", () => {
  it("is playing, playable or locked", () => {
    const games = [game("p"), game("i"), game("r"), game("s"), game("d", "Active", [file("d1", "Downloading", 40)])];
    const views = {
      p: view("p", installed, { playing: true }),
      i: view("i", installed),
      r: view("r", { state: "ready", checked: true }),
      s: view("s", { state: "setting_up", checked: true }),
    };
    const kinds = Object.fromEntries(dashboardCards(games, views, {}, NOW).map((c) => [c.id, c.kind]));
    expect(kinds).toEqual({ p: "playing", i: "playable", r: "locked", s: "locked", d: "locked" });
  });
  it("an installed game is playable even without an executable", () => {
    const cards = dashboardCards([game("i")], { i: view("i", installed, { executable: null }) }, {}, NOW);
    expect(cards[0].kind).toBe("playable");
  });
  it("a game without a view is locked, even when the executable is known", () => {
    expect(dashboardCards([game("n")], {}, {}, NOW)[0].kind).toBe("locked");
    const withExe = view("n", { state: "not_checked" }, { executable: "/g/a.exe" });
    expect(dashboardCards([game("n")], { n: withExe }, {}, NOW)[0].kind).toBe("locked");
  });
  it("does not reorder or drop games when nothing is installed", () => {
    const cards = dashboardCards([game("b"), game("a")], {}, {}, NOW);
    expect(cards.map((c) => c.id)).toEqual(["b", "a"]);
  });
});

describe("dashboardCards badges", () => {
  const one = (g: GameView, v: LibraryView | undefined) =>
    dashboardCards([g], v ? { [g.id]: v } : {}, {}, NOW)[0];

  it("playing", () => {
    expect(one(game("g"), view("g", installed, { playing: true }))).toMatchObject({
      badge: "Playing",
      tone: "neutral",
    });
  });
  it("installed shows play time or Installed", () => {
    expect(one(game("g"), view("g", installed, { play_seconds: 3 * 3600 })).badge).toBe("Played 3 h");
    expect(one(game("g"), view("g", installed)).badge).toBe("Installed");
  });
  it("ready is amber", () => {
    expect(one(game("g"), view("g", { state: "ready", checked: true }))).toMatchObject({
      badge: "Ready to install",
      tone: "amber",
    });
  });
  it("setup states", () => {
    expect(one(game("g"), view("g", { state: "setting_up", checked: true }))).toMatchObject({
      badge: "Setting up",
      tone: "neutral",
    });
    expect(one(game("g"), view("g", { state: "verifying", percent: 42 })).badge).toBe("Checking files 42%");
    expect(one(game("g"), view("g", { state: "setup_failed", message: "m" }))).toMatchObject({
      badge: "Setup failed",
      tone: "error",
    });
  });
  it("downloading uses the sidebar line and the download percent", () => {
    const g = game("g", "Active", [file("a", "Downloading", 25), file("b", "Queued", 25)]);
    const card = one(g, undefined);
    expect(card.percent).toBe(25);
    expect(card.badge).toBe(gameSidebarLine(g, {}).text);
    expect(card.kind).toBe("locked");
  });
  it("percent is null when not downloading", () => {
    expect(one(game("g"), view("g", installed)).percent).toBeNull();
    const paused = game("g", "Paused", [file("a", "Paused", 25)]);
    expect(one(paused, undefined).percent).toBeNull();
  });
  it("a failed download is an error tone", () => {
    const g = game("g", { Failed: { count: 1 } }, [file("a", { Failed: "network" }, 10)]);
    expect(one(g, undefined).tone).toBe("error");
  });
});

describe("dashboardCards error", () => {
  it("passes last_error through, else null", () => {
    const g = game("g");
    expect(dashboardCards([g], { g: view("g", installed, { last_error: "no wine" }) }, {}, NOW)[0].error).toBe(
      "no wine",
    );
    expect(dashboardCards([g], { g: view("g", installed) }, {}, NOW)[0].error).toBeNull();
    expect(dashboardCards([g], {}, {}, NOW)[0].error).toBeNull();
  });
});
