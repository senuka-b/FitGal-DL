import { describe, expect, it } from "vitest";
import type { FileStatus, FileView, GameView, LibraryView, PostDetail } from "./api";
import { gameBulk } from "./checks";
import { menuItems } from "./menus";
import type { MenuItem, MenuTarget } from "./menus";
import { fileActions } from "./status";

let counter = 0;

function file(status: FileStatus, extra: Partial<FileView> = {}): FileView {
  counter += 1;
  return {
    id: `f${counter}`,
    game_id: "g",
    link_id: `l${counter}`,
    filename: `part${counter}.rar`,
    status,
    bytes_done: 0,
    bytes_total: 100,
    last_error: null,
    ...extra,
  } as unknown as FileView;
}

function game(files: FileView[], extra: Partial<GameView> = {}): GameView {
  counter += 1;
  return {
    id: `g${counter}`,
    name: "Game",
    files,
    status: "Queued",
    extraction: { state: "not_started" },
    scheduled: false,
    delete_archives: false,
    moving: null,
    ...extra,
  } as unknown as GameView;
}

function view(install: LibraryView["install"], playing = false): LibraryView {
  return { install, playing } as unknown as LibraryView;
}

function gameTarget(g: GameView, extra: Partial<Extract<MenuTarget, { kind: "game" }>> = {}): MenuTarget {
  return {
    kind: "game",
    game: g,
    view: undefined,
    onOwnPage: false,
    scheduleLocked: false,
    canDeleteSwitch: true,
    selectable: true,
    ...extra,
  };
}

function labels(items: MenuItem[]): string[] {
  return items.map((item) => (item.kind === "separator" ? "-" : item.label));
}

function find(items: MenuItem[], label: string): MenuItem | undefined {
  return items.find((item) => item.kind !== "separator" && item.label === label);
}

describe("game menu", () => {
  it("offers Pause, not Resume, for a downloading game", () => {
    const items = labels(menuItems(gameTarget(game([file("Downloading")])), false));
    expect(items).toContain("Pause");
    expect(items).not.toContain("Resume");
  });

  it("offers Resume for a paused game", () => {
    expect(labels(menuItems(gameTarget(game([file("Paused")])), false))).toContain("Resume");
  });

  it("offers Play for an installed game that is not running", () => {
    const target = gameTarget(game([file("Done")]), { view: view({ state: "installed" }) });
    expect(labels(menuItems(target, false))).toContain("Play");
  });

  it("leaves Play out while the game is playing, or not installed", () => {
    const playing = gameTarget(game([file("Done")]), { view: view({ state: "installed" }, true) });
    expect(labels(menuItems(playing, false))).not.toContain("Play");
    const notInstalled = gameTarget(game([file("Done")]), { view: view({ state: "not_checked" }) });
    expect(labels(menuItems(notInstalled, false))).not.toContain("Play");
  });

  it("leaves out the window switch when the schedule is locked", () => {
    const g = game([file("Queued")]);
    expect(labels(menuItems(gameTarget(g), false))).toContain("Only download in the window");
    expect(labels(menuItems(gameTarget(g, { scheduleLocked: true }), false))).not.toContain(
      "Only download in the window",
    );
  });

  it("offers no downloads for a game added from disk", () => {
    const g = game([], { origin: { kind: "local" } });
    const items = labels(menuItems(gameTarget(g), false));
    expect(items).not.toContain("Add links…");
    expect(items).not.toContain("Copy all links");
    expect(items).not.toContain("Only download in the window");
    expect(items).toContain("Open folder");
    expect(items).toContain("Remove…");
  });

  it("offers Move folder… after Open folder, greyed while not allowed", () => {
    const g = game([file("Queued")]);
    const items = labels(menuItems(gameTarget(g), false));
    expect(items.indexOf("Move folder…")).toBe(items.indexOf("Open folder") + 1);
    expect(find(menuItems(gameTarget(g), false), "Move folder…")).toMatchObject({ disabled: false });
    const playing = gameTarget(g, { view: view({ state: "installed" }, true) });
    expect(find(menuItems(playing, false), "Move folder…")).toMatchObject({ disabled: true });
  });

  it("leaves Move folder… out for a game added from disk", () => {
    const g = game([], { origin: { kind: "local" } });
    expect(labels(menuItems(gameTarget(g), false))).not.toContain("Move folder…");
  });

  it("choose_files_follows_add_links_for_a_downloaded_game", () => {
    const items = labels(menuItems(gameTarget(game([file("Queued")])), false));
    expect(items.indexOf("Choose files…")).toBe(items.indexOf("Add links…") + 1);
    expect(find(menuItems(gameTarget(game([file("Queued")])), false), "Choose files…")).toMatchObject({
      id: "choose-files",
      disabled: false,
    });
  });

  it("choose_files_is_hidden_for_a_local_game", () => {
    const g = game([], { origin: { kind: "local" } });
    expect(labels(menuItems(gameTarget(g), false))).not.toContain("Choose files…");
  });

  it("choose_files_is_disabled_while_the_game_moves", () => {
    const g = game([file("Queued")], { moving: { to: "/b", bytes_done: 0, bytes_total: 0 } });
    expect(find(menuItems(gameTarget(g), false), "Choose files…")).toMatchObject({ disabled: true });
  });

  it("shows the switches as check items with the game's state", () => {
    const g = game([file("Queued")], { scheduled: true, delete_archives: true });
    const items = menuItems(gameTarget(g), false);
    expect(find(items, "Only download in the window")).toMatchObject({ kind: "check", checked: true });
    expect(find(items, "Delete archives after extracting")).toMatchObject({ kind: "check", checked: true });
    const hidden = menuItems(gameTarget(g, { canDeleteSwitch: false }), false);
    expect(find(hidden, "Delete archives after extracting")).toBeUndefined();
  });

  it("leaves Open out on the game's own page", () => {
    const g = game([file("Queued")]);
    expect(labels(menuItems(gameTarget(g), false))).toContain("Open");
    expect(labels(menuItems(gameTarget(g, { onOwnPage: true }), false))).not.toContain("Open");
  });

  it("leaves Select out when the game is not selectable", () => {
    const g = game([file("Queued")]);
    expect(labels(menuItems(gameTarget(g), false))).toContain("Select");
    expect(labels(menuItems(gameTarget(g, { selectable: false }), false))).not.toContain("Select");
  });

  it("offers the extraction action of a finished game", () => {
    const done = game([file("Done", { filename: "a.rar" })], { status: "Done" });
    expect(labels(menuItems(gameTarget(done), false))).toContain("Extract");
    const extracting = game([file("Done", { filename: "a.rar" })], {
      status: "Done",
      extraction: { state: "extracting", percent: 5 },
    } as unknown as Partial<GameView>);
    expect(labels(menuItems(gameTarget(extracting), false))).toContain("Cancel extracting");
  });

  it("ends with a separator and a danger Remove…", () => {
    const items = menuItems(gameTarget(game([file("Queued")])), false);
    const last = items[items.length - 1];
    expect(last).toMatchObject({ kind: "action", id: "remove", label: "Remove…", danger: true });
    expect(items[items.length - 2]).toEqual({ kind: "separator" });
  });
});

describe("selection menus", () => {
  it("offers bulk game actions per gameBulk, then Remove", () => {
    const games = [game([file("Paused")]), game([file("Downloading")]), game([file("Done")])];
    expect(gameBulk(games)).toEqual({ pause: true, start: true });
    expect(labels(menuItems({ kind: "game-selection", games }, false))).toEqual([
      "Pause 3 games",
      "Resume 3 games",
      "-",
      "Remove 3 games…",
    ]);
  });

  it("leaves out a bulk action that touches nothing", () => {
    const games = [game([file("Done")]), game([file("Done")])];
    expect(labels(menuItems({ kind: "game-selection", games }, false))).toEqual(["-", "Remove 2 games…"]);
  });

  it("uses the singular for one file", () => {
    const files = [file("Paused")];
    const items = labels(menuItems({ kind: "file-selection", files }, false));
    expect(items).toContain("Resume 1 file");
    expect(items[items.length - 1]).toBe("Remove 1 file…");
  });
});

describe("file menu", () => {
  it("has the file's actions, with Remove… last after a separator", () => {
    for (const status of ["Queued", "Paused", "Done", { Failed: "network" }] as FileStatus[]) {
      const f = file(status, status === "Paused" ? { last_error: "boom" } : {});
      const items = menuItems({ kind: "file", file: f }, false);
      const ids = items.flatMap((item) => (item.kind === "action" ? [item.id] : []));
      const expected = fileActions(f);
      expect(ids).toEqual([...expected.filter((id) => id !== "remove"), "remove"]);
      expect(items[items.length - 2]).toEqual({ kind: "separator" });
      expect(items[items.length - 1]).toMatchObject({ id: "remove", label: "Remove…", danger: true });
    }
  });
});

describe("text menus", () => {
  it("disables Cut and Copy without a selection", () => {
    const items = menuItems({ kind: "text", hasSelection: false, editable: true }, false);
    expect(find(items, "Cut")).toMatchObject({ disabled: true });
    expect(find(items, "Copy")).toMatchObject({ disabled: true });
    expect(find(items, "Paste")).not.toMatchObject({ disabled: true });
  });

  it("enables Cut and Copy with a selection", () => {
    const items = menuItems({ kind: "text", hasSelection: true, editable: true }, false);
    expect(find(items, "Cut")).not.toMatchObject({ disabled: true });
    expect(find(items, "Copy")).not.toMatchObject({ disabled: true });
  });

  it("leaves Cut and Paste out of a read-only field", () => {
    const items = labels(menuItems({ kind: "text", hasSelection: true, editable: false }, false));
    expect(items).not.toContain("Cut");
    expect(items).not.toContain("Paste");
    expect(items).toContain("Copy");
    expect(items).toContain("Select all");
  });

  it("gives only Copy for selected text", () => {
    expect(labels(menuItems({ kind: "selection" }, false))).toEqual(["Copy"]);
  });
});

describe("app and browse menus", () => {
  it("lists the app menu", () => {
    expect(labels(menuItems({ kind: "app" }, false))).toEqual([
      "Paste links…",
      "My games",
      "Browse FitGirl",
      "Settings",
      "-",
      "Pause all",
      "Resume all",
    ]);
  });

  it("lists the Browse card menu", () => {
    expect(labels(menuItems({ kind: "browse-card", url: "https://x/y" }, false))).toEqual([
      "View",
      "Download…",
      "Copy page address",
    ]);
  });

  it("leaves Download… out of a post without links", () => {
    const bare = { card: {}, sections: [], screenshots: [], files: [], has_paste: false } as unknown as PostDetail;
    const items = labels(menuItems({ kind: "browse-post", detail: bare }, false));
    expect(items).not.toContain("Download…");
    expect(items).toEqual(["Back to results", "Copy page address"]);
    const rich = { ...bare, files: [{ name: "a", kind: "main", parts: 1, note: null }] } as PostDetail;
    expect(labels(menuItems({ kind: "browse-post", detail: rich }, false))[0]).toBe("Download…");
  });
});

describe("inside a dialog", () => {
  it("keeps only the text and selection menus", () => {
    const g = game([file("Queued")]);
    expect(menuItems(gameTarget(g), true)).toEqual([]);
    expect(menuItems({ kind: "game-selection", games: [g] }, true)).toEqual([]);
    expect(menuItems({ kind: "file", file: file("Queued") }, true)).toEqual([]);
    expect(menuItems({ kind: "app" }, true)).toEqual([]);
    expect(menuItems({ kind: "browse-card", url: "u" }, true)).toEqual([]);
    expect(menuItems({ kind: "text", hasSelection: true, editable: true }, true)).not.toEqual([]);
    expect(labels(menuItems({ kind: "selection" }, true))).toEqual(["Copy"]);
  });
});
