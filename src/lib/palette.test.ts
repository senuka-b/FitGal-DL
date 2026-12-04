// Tests for the command palette's matching, ranking and row cap.

import { describe, expect, it } from "vitest";
import { ACTIONS, matchRank, paletteItems } from "./palette";
import type { PaletteGame } from "./palette";

function game(id: string, name: string, over: Partial<PaletteGame> = {}): PaletteGame {
  return {
    id,
    name,
    canPlay: false,
    canPause: false,
    canResume: false,
    canMove: false,
    canEdit: false,
    ...over,
  };
}

function labels(query: string, games: PaletteGame[]): string[] {
  return paletteItems(query, games).map((item) => item.label);
}

describe("matchRank", () => {
  it("ranks equals, starts-with, word-start and anywhere", () => {
    expect(matchRank("Elden", "elden")).toBe(0);
    expect(matchRank("Elden Ring", "eld")).toBe(1);
    expect(matchRank("Elden Ring", "ring")).toBe(2);
    expect(matchRank("Elden Ring", "den")).toBe(3);
  });
  it("treats the query as plain text", () => {
    expect(matchRank("C++ Game", "c++")).toBe(1);
  });
  it("returns null without a match and ignores case", () => {
    expect(matchRank("Elden", "x")).toBeNull();
    expect(matchRank("ELDEN", "elden")).toBe(0);
  });
  it("puts an exact name above a longer prefix match", () => {
    const games = [game("s", "Hollow Knight: Silksong"), game("h", "Hollow Knight")];
    expect(labels("hollow knight", games).slice(0, 2)).toEqual([
      "Hollow Knight",
      "Hollow Knight: Silksong",
    ]);
  });
});

describe("paletteItems", () => {
  it("lists the actions then the games for an empty query", () => {
    const games = [game("a", "Alpha"), game("b", "Beta")];
    const items = paletteItems("", games);
    const count = ACTIONS.length;
    expect(items.slice(0, count).map((i) => i.label)).toEqual(ACTIONS.map((a) => a.label));
    expect(items.slice(count).map((i) => i.label)).toEqual(["Alpha", "Beta"]);
    expect(items[count]).toEqual({ kind: "game", action: "open", gameId: "a", label: "Alpha" });
  });

  it("offers Add existing game", () => {
    expect(ACTIONS).toContainEqual({ action: "add-local", label: "Add existing game…" });
    expect(labels("existing", [])[0]).toBe("Add existing game…");
  });

  it("caps the empty list at twelve rows", () => {
    const games = Array.from({ length: 20 }, (_, i) => game(`g${i}`, `Game ${i}`));
    expect(paletteItems("", games)).toHaveLength(12);
  });

  it("orders games, their actions, app actions then the FitGirl row", () => {
    const games = [
      game("e", "Elden Ring", { canPlay: true, canPause: true }),
      game("s", "Shelden"),
    ];
    expect(labels("eld", games)).toEqual([
      "Elden Ring",
      "Shelden",
      "Play Elden Ring",
      "Open folder of Elden Ring",
      "Pause Elden Ring",
      "Open folder of Shelden",
      'Search FitGirl for "eld"',
    ]);
  });

  it("offers Resume only when the game can resume, Play only when it can play", () => {
    const resumable = labels("a", [game("a", "Alpha", { canResume: true })]);
    expect(resumable).toContain("Resume Alpha");
    expect(resumable).not.toContain("Play Alpha");
    expect(resumable).not.toContain("Pause Alpha");
  });

  it("offers Move folder of X, after Open folder, only when the game can move", () => {
    const movable = labels("alpha", [game("a", "Alpha", { canMove: true })]);
    expect(movable.indexOf("Move folder of Alpha")).toBe(movable.indexOf("Open folder of Alpha") + 1);
    expect(labels("alpha", [game("a", "Alpha")])).not.toContain("Move folder of Alpha");
  });

  it("a_game_that_can_be_edited_lists_choose_files_of_it_after_move_folder", () => {
    const rows = labels("alpha", [game("a", "Alpha", { canMove: true, canEdit: true, canPause: true })]);
    expect(rows.indexOf("Choose files of Alpha")).toBe(rows.indexOf("Move folder of Alpha") + 1);
  });

  it("a_game_that_cannot_be_edited_has_no_choose_files_row", () => {
    expect(labels("alpha", [game("a", "Alpha")])).not.toContain("Choose files of Alpha");
  });

  it("gives per-game actions to at most three games", () => {
    const games = ["A1", "A2", "A3", "A4"].map((n) => game(n, `Aa ${n}`));
    const result = labels("aa", games);
    expect(result).toContain("Open folder of Aa A3");
    expect(result).not.toContain("Open folder of Aa A4");
  });

  it("caps at twelve rows and keeps the FitGirl row last", () => {
    const games = Array.from({ length: 20 }, (_, i) =>
      game(`g${i}`, `Game ${i}`, { canPlay: true }),
    );
    const items = paletteItems("game", games);
    expect(items).toHaveLength(12);
    expect(items[11]).toEqual({ kind: "fitgirl", query: "game", label: 'Search FitGirl for "game"' });
  });

  it("treats a whitespace-only query as empty", () => {
    const items = paletteItems("   ", [game("a", "Alpha")]);
    expect(items.some((i) => i.kind === "fitgirl")).toBe(false);
    expect(items).toHaveLength(ACTIONS.length + 1);
  });

  it("shows matching app actions after game rows", () => {
    expect(labels("brow", [])).toEqual(["Browse FitGirl", 'Search FitGirl for "brow"']);
  });

  it("sorts by rank and keeps source order within a rank", () => {
    const games = [game("1", "Xa Beta"), game("2", "Beta One"), game("3", "Beta Two")];
    const opens = paletteItems("beta", games)
      .filter((i) => i.kind === "game" && i.action === "open")
      .map((i) => i.label);
    expect(opens).toEqual(["Beta One", "Beta Two", "Xa Beta"]);
  });
});
