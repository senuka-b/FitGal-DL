import { describe, it, expect } from "vitest";
import type { FileGroupView, FileView } from "./api";
import { visibleRows } from "./fileGroups";
import type { FileListRow } from "./fileGroups";

function file(id: string): FileView {
  return {
    id,
    game_id: "g",
    filename: `${id}.rar`,
    link_id: id,
    status: "Paused",
    bytes_done: 0,
    bytes_total: 100,
    attempts: 0,
    last_error: null,
  };
}

const files = ["a", "b", "c", "d"].map(file);
const groups: FileGroupView[] = [
  { name: "Game", kind: "main", file_ids: ["a", "b"] },
  { name: "opt.bin", kind: "optional", file_ids: ["c"] },
  { name: "Extra", kind: "other", file_ids: ["d"] },
];

function shape(rows: FileListRow[]): string[] {
  return rows.map((row) => (row.kind === "group" ? `group:${row.group.name}` : `${row.indented ? "piece" : "file"}:${row.file.id}`));
}

describe("visibleRows", () => {
  it("shows a collapsed group as one group row", () => {
    expect(shape(visibleRows(groups, files, new Set()))).toEqual(["group:Game", "file:c", "file:d"]);
  });
  it("shows an expanded group's pieces, indented, after its group row", () => {
    expect(shape(visibleRows(groups, files, new Set(["Game"])))).toEqual([
      "group:Game",
      "piece:a",
      "piece:b",
      "file:c",
      "file:d",
    ]);
  });
  it("shows a one-piece group as a plain file row even when its name is expanded", () => {
    expect(shape(visibleRows(groups, files, new Set(["opt.bin"])))).toEqual(["group:Game", "file:c", "file:d"]);
  });
  it("expanded state survives a piece leaving", () => {
    const shrunk: FileGroupView[] = [{ name: "Game", kind: "main", file_ids: ["a"] }, ...groups.slice(1)];
    expect(shape(visibleRows(shrunk, files.slice(0, 1).concat(files.slice(2)), new Set(["Game"])))).toEqual([
      "file:a",
      "file:c",
      "file:d",
    ]);
  });
  it("still shows a file that no group lists yet", () => {
    expect(shape(visibleRows(groups.slice(0, 1), files, new Set()))).toEqual(["group:Game", "file:c", "file:d"]);
  });
  it("carries a group row's pieces", () => {
    const [row] = visibleRows(groups, files, new Set());
    expect(row.kind === "group" && row.files.map((piece) => piece.id)).toEqual(["a", "b"]);
  });
});
