import { describe, expect, it } from "vitest";
import type { GameView, LibraryView } from "./api";
import { canMoveFolder, closesItself, moveDialogStep, moveDialogView, moveTarget, parentOf } from "./move";

function game(extra: Partial<GameView> = {}): GameView {
  return {
    id: "g",
    name: "Game X",
    origin: null,
    extraction: { state: "not_started" },
    moving: null,
    ...extra,
  } as unknown as GameView;
}

function view(install: LibraryView["install"], playing = false): LibraryView {
  return { install, playing } as unknown as LibraryView;
}

describe("canMoveFolder", () => {
  it("allows_move_while_downloading", () => {
    const g = game({ status: "Active" } as Partial<GameView>);
    expect(canMoveFolder(g, undefined)).toEqual({ ok: true });
    expect(canMoveFolder(g, view({ state: "installed" }))).toEqual({ ok: true });
  });

  it("blocks_local_extracting_playing_and_moving", () => {
    const blocked = (g: GameView, v?: LibraryView): boolean => !canMoveFolder(g, v).ok;
    expect(blocked(game({ origin: { kind: "local" } }))).toBe(true);
    expect(blocked(game({ extraction: { state: "extracting", percent: 3 } }))).toBe(true);
    expect(blocked(game({ moving: { to: "/x", bytes_done: 0, bytes_total: 0 } }))).toBe(true);
    expect(blocked(game(), view({ state: "verifying", percent: 1 }))).toBe(true);
    expect(blocked(game(), view({ state: "setting_up", checked: true }))).toBe(true);
    expect(blocked(game(), view({ state: "installed" }, true))).toBe(true);
    const result = canMoveFolder(game({ extraction: { state: "extracting", percent: 3 } }), undefined);
    expect(result.ok === false && result.reason.length > 0).toBe(true);
  });
});

describe("moveTarget", () => {
  it("target_keeps_folder_name", () => {
    expect(moveTarget("/a/Game X", "/mnt/d")).toBe("/mnt/d/Game X");
    expect(moveTarget("/a/Game X/", "/mnt/d/")).toBe("/mnt/d/Game X");
    expect(moveTarget("C:\\a\\Game", "D:\\")).toBe("D:\\Game");
    expect(moveTarget("C:\\a\\Game", "D:\\games")).toBe("D:\\games\\Game");
  });
});

describe("parentOf", () => {
  it("parent_is_the_folder_above", () => {
    expect(parentOf("/a/b/Game X")).toBe("/a/b");
    expect(parentOf("/a/b/Game X/")).toBe("/a/b");
    expect(parentOf("/Game")).toBe("/");
    expect(parentOf("C:\\a\\Game")).toBe("C:\\a");
    expect(parentOf("C:\\Game")).toBe("C:\\");
  });
});

describe("moveDialogView", () => {
  it("confirm_view_mentions_pause_when_downloading", () => {
    const quiet = moveDialogView("Game X", { step: "confirm", target: "/mnt/d/Game X", downloading: false });
    expect(quiet).toMatchObject({
      title: "MOVE FOLDER",
      body: "Move Game X to /mnt/d/Game X?",
      primary: "Move",
      secondary: "Cancel",
    });
    expect(quiet.note).toBeUndefined();
    const busy = moveDialogView("Game X", { step: "confirm", target: "/mnt/d/Game X", downloading: true });
    expect(busy.note).toBe("Downloads pause for the move and start again after it.");
  });

  it("moving_view_shows_percent", () => {
    const v = moveDialogView("Game X", { step: "moving", bytesDone: 512, bytesTotal: 1024 });
    expect(v.progress).toEqual({ percent: 50, text: "512 B / 1.0 KB" });
    expect(v.secondary).toBe("Cancel move");
  });

  it("zero_total_shows_no_percent", () => {
    const v = moveDialogView("Game X", { step: "moving", bytesDone: 0, bytesTotal: 0 });
    expect(v.progress?.percent).toBeNull();
    expect(v.progress?.text).toBe("Moving…");
  });

  it("failed_view_offers_close", () => {
    const v = moveDialogView("Game X", { step: "failed", reason: "no space" });
    expect(v).toMatchObject({ title: "MOVE FOLDER", body: "no space", primary: "Close" });
  });

  it("done_view_shows_the_warning", () => {
    expect(moveDialogView("Game X", { step: "done", warning: "old copy left" })).toMatchObject({
      note: "old copy left",
      primary: "Close",
    });
  });

  it("cancel_is_hidden_once_everything_is_copied", () => {
    expect(moveDialogView("Game X", { step: "moving", bytesDone: 1023, bytesTotal: 1024 }).secondary).toBe(
      "Cancel move",
    );
    expect(moveDialogView("Game X", { step: "moving", bytesDone: 1024, bytesTotal: 1024 }).secondary).toBeUndefined();
  });

  it("ended_view_says_whether_the_folder_moved", () => {
    expect(moveDialogView("Game X", { step: "ended", moved: true })).toMatchObject({
      body: "The folder was moved.",
      primary: "Close",
    });
    expect(moveDialogView("Game X", { step: "ended", moved: false }).body).toContain("still in its old folder");
  });
});

describe("moveDialogStep", () => {
  const moved = { ok: true, from: "/a/Game X", to: "/mnt/d/Game X", warning: null } as const;

  it("confirms_until_the_move_starts_then_follows_it", () => {
    const g = game({ folder: "/a/Game X" } as Partial<GameView>);
    expect(moveDialogStep(g, "/mnt/d", undefined, false, true)).toEqual({
      step: "confirm",
      target: "/mnt/d/Game X",
      downloading: true,
    });
    const running = game({
      folder: "/a/Game X",
      moving: { to: "/mnt/d/Game X", bytes_done: 5, bytes_total: 10 },
    } as Partial<GameView>);
    expect(moveDialogStep(running, "/mnt/d", undefined, true, false)).toEqual({
      step: "moving",
      bytesDone: 5,
      bytesTotal: 10,
    });
  });

  it("a_result_wins", () => {
    const g = game({ folder: "/mnt/d/Game X" } as Partial<GameView>);
    expect(moveDialogStep(g, "/mnt/d", moved, true, false)).toEqual({ step: "done", warning: null });
    const failed = { ok: false, from: "/a", leftAtTarget: false, reason: "no space" } as const;
    expect(moveDialogStep(g, "/mnt/d", failed, true, false)).toEqual({ step: "failed", reason: "no space" });
  });

  it("a_started_move_with_no_end_shows_where_the_folder_is", () => {
    const there = game({ folder: "/mnt/d/Game X" } as Partial<GameView>);
    expect(moveDialogStep(there, "/mnt/d", undefined, true, false)).toEqual({ step: "ended", moved: true });
    const here = game({ folder: "/a/Game X" } as Partial<GameView>);
    expect(moveDialogStep(here, "/mnt/d", undefined, true, false)).toEqual({ step: "ended", moved: false });
  });
});

describe("closesItself", () => {
  it("only_a_clean_success_closes_the_dialog", () => {
    const ok = { ok: true, from: "/a", to: "/b", warning: null } as const;
    expect(closesItself(ok)).toBe(true);
    expect(closesItself({ ...ok, warning: "old copy left" })).toBe(false);
    expect(closesItself({ ok: false, from: "/a", leftAtTarget: false, reason: "no" })).toBe(false);
    expect(closesItself(undefined)).toBe(false);
  });
});
