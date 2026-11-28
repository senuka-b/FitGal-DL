// Tests for the add-existing-game dialog's row model and the drop classification.

import { describe, expect, it } from "vitest";
import {
  addable,
  dropTarget,
  exeLabel,
  isInsideFolder,
  rowFromExe,
  rowsFromScan,
  sameName,
  withExe,
} from "./localAdd";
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
    const row = rowFromExe({ name: "Hades", folder: "/g/Hades", exes: ["/g/Hades/Hades.exe"], known: false });
    expect(row.ticked).toBe(true);
    expect(row.exe).toBe("/g/Hades/Hades.exe");
    expect(row.known).toBe(false);
  });
  it("starts unticked when the folder is already in My games", () => {
    const row = rowFromExe({ name: "Hades", folder: "/g/Hades", exes: ["/g/Hades/Hades.exe"], known: true });
    expect(row.ticked).toBe(false);
    expect(row.known).toBe(true);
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
  const none = () => false;
  const dirs = (...folders: string[]) => (path: string) => folders.includes(path);
  it("picks the first exe or folder", () => {
    expect(dropTarget(["/a/notes.txt", "/a/Game.EXE", "/a/Folder"], dirs("/a/Folder"))).toEqual({
      kind: "exe",
      path: "/a/Game.EXE",
    });
    expect(dropTarget(["/a/Folder", "/a/Game.exe"], dirs("/a/Folder"))).toEqual({
      kind: "folder",
      path: "/a/Folder",
    });
  });
  it("ignores other files", () => {
    expect(dropTarget(["/a/notes.txt", "C:\\x\\readme.md"], none)).toBeNull();
  });
  it("returns null for no paths", () => {
    expect(dropTarget([], none)).toBeNull();
  });
  it("takes a dotted folder as a folder", () => {
    expect(dropTarget(["/a/Game v1.2.3"], dirs("/a/Game v1.2.3"))).toEqual({
      kind: "folder",
      path: "/a/Game v1.2.3",
    });
  });
  it("ignores an extensionless file", () => {
    expect(dropTarget(["/a/LICENSE"], none)).toBeNull();
  });
});

describe("isInsideFolder", () => {
  it("is true for a path under the folder only", () => {
    expect(isInsideFolder("/g/Game", "/g/Game/bin/a.exe")).toBe(true);
    expect(isInsideFolder("/g/Game/", "/g/Game/a.exe")).toBe(true);
    expect(isInsideFolder("/g/Game", "/g/Game2/a.exe")).toBe(false);
    expect(isInsideFolder("/g/Game", "/other/a.exe")).toBe(false);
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
