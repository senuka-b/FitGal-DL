// Tests for the add-existing-game dialog's row model and the drop classification.

import { describe, expect, it } from "vitest";
import { addable, dropTarget, exeLabel, rowFromExe, rowsFromScan, sameName, withExe } from "./localAdd";
import type { ScanCandidate } from "./api";

function candidate(over: Partial<ScanCandidate> = {}): ScanCandidate {
  return {
    name: "Elden Ring",
    folder: "/games/Elden Ring",
    exes: ["/games/Elden Ring/eldenring.exe", "/games/Elden Ring/tool.exe"],
    known: false,
    ...over,
  };
}

describe("rowsFromScan", () => {
  it("ticks new games with the best exe picked", () => {
    const [row] = rowsFromScan([candidate()]);
    expect(row.ticked).toBe(true);
    expect(row.exe).toBe("/games/Elden Ring/eldenring.exe");
    expect(row.steam).toEqual({ state: "idle" });
  });
  it("leaves known games unticked", () => {
    const [row] = rowsFromScan([candidate({ known: true })]);
    expect(row.known).toBe(true);
    expect(row.ticked).toBe(false);
  });
  it("gives each row its own key", () => {
    const rows = rowsFromScan([candidate(), candidate({ folder: "/games/Other" })]);
    expect(new Set(rows.map((r) => r.key)).size).toBe(2);
  });
});

describe("rowFromExe", () => {
  it("is ticked and starts on the picked exe", () => {
    const row = rowFromExe({ name: "Hades", folder: "/g/Hades", exes: ["/g/Hades/Hades.exe"] });
    expect(row.ticked).toBe(true);
    expect(row.exe).toBe("/g/Hades/Hades.exe");
    expect(row.known).toBe(false);
  });
});

describe("addable", () => {
  it("skips unticked rows and empty names, and trims names", () => {
    const rows = rowsFromScan([
      candidate({ name: "  Elden Ring  " }),
      candidate({ name: "Skipped", folder: "/g/b", exes: ["/g/b/b.exe"], known: true }),
      candidate({ name: "   ", folder: "/g/c", exes: ["/g/c/c.exe"] }),
    ]);
    expect(addable(rows)).toEqual([
      { name: "Elden Ring", folder: "/games/Elden Ring", exe: "/games/Elden Ring/eldenring.exe" },
    ]);
  });
  it("skips a row with no exe", () => {
    const rows = rowsFromScan([candidate({ exes: [] })]);
    expect(addable(rows)).toEqual([]);
  });
});

describe("withExe", () => {
  it("keeps the row ticked and adds an outside choice to the list", () => {
    const [row] = rowsFromScan([candidate()]);
    const next = withExe(row, "/games/Elden Ring/other.exe");
    expect(next.ticked).toBe(true);
    expect(next.exe).toBe("/games/Elden Ring/other.exe");
    expect(next.exes).toContain("/games/Elden Ring/other.exe");
  });
  it("does not duplicate a listed exe", () => {
    const [row] = rowsFromScan([candidate()]);
    const next = withExe(row, "/games/Elden Ring/tool.exe");
    expect(next.exes).toEqual(row.exes);
  });
});

describe("dropTarget", () => {
  it("picks the first exe or folder", () => {
    expect(dropTarget(["/a/notes.txt", "/a/Game.EXE", "/a/Folder"])).toEqual({
      kind: "exe",
      path: "/a/Game.EXE",
    });
    expect(dropTarget(["/a/Folder", "/a/Game.exe"])).toEqual({ kind: "folder", path: "/a/Folder" });
  });
  it("ignores other files", () => {
    expect(dropTarget(["/a/notes.txt", "C:\\x\\readme.md"])).toBeNull();
  });
  it("returns null for no paths", () => {
    expect(dropTarget([])).toBeNull();
  });
  it("uses the injected directory test when given", () => {
    expect(dropTarget(["/a/dotted.name"], (p) => p === "/a/dotted.name")).toEqual({
      kind: "folder",
      path: "/a/dotted.name",
    });
  });
});

describe("exeLabel", () => {
  it("shows a program relative to the game folder", () => {
    expect(exeLabel("/g/Game", "/g/Game/bin/x64/game.exe")).toBe("bin/x64/game.exe");
    expect(exeLabel("C:\\Games\\Game\\", "C:\\Games\\Game\\game.exe")).toBe("game.exe");
  });
  it("keeps a program outside the folder whole", () => {
    expect(exeLabel("/g/Game", "/g/Game2/game.exe")).toBe("/g/Game2/game.exe");
  });
});

describe("sameName", () => {
  it("ignores case and spacing", () => {
    expect(sameName(" Elden  Ring ", "elden ring")).toBe(true);
    expect(sameName("Elden Ring", "Elden Ring: Nightreign")).toBe(false);
  });
});
