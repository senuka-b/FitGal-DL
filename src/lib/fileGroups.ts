// Which rows the file list draws: a group row for each real file made of
// several pieces, its pieces beneath it while it is expanded, and a plain row
// for every single-piece file.

import type { FileGroupView, FileView } from "./api";

/** A row of the file list. */
export type FileListRow =
  /** A real file of two or more pieces; `files` are its pieces in piece order. */
  | { kind: "group"; group: FileGroupView; files: FileView[] }
  /** One piece; `indented` is true under an expanded group. */
  | { kind: "file"; file: FileView; indented: boolean };

/** The key a group is expanded and drawn under: its first piece's id, unique where a display name need not be. */
export function groupKey(group: FileGroupView): string {
  return group.file_ids[0];
}

/**
 * The rows to draw, in group order. A group with one piece is a plain file
 * row whether or not it is expanded, so an expansion that outlives all but
 * one of its pieces just draws that piece. `expanded` holds group keys
 * ([`groupKey`]). A file that no group lists
 * yet (the group list arrives a moment after the file list) goes last, so no
 * file is ever hidden.
 */
export function visibleRows(groups: FileGroupView[], files: FileView[], expanded: ReadonlySet<string>): FileListRow[] {
  const byId = new Map(files.map((file) => [file.id, file]));
  const listed = new Set<string>();
  const rows: FileListRow[] = [];

  for (const group of groups) {
    const pieces: FileView[] = [];
    for (const id of group.file_ids) {
      const piece = byId.get(id);
      if (piece !== undefined) pieces.push(piece);
    }
    for (const piece of pieces) listed.add(piece.id);

    if (pieces.length === 1) {
      rows.push({ kind: "file", file: pieces[0], indented: false });
    } else if (pieces.length > 1) {
      rows.push({ kind: "group", group, files: pieces });
      if (expanded.has(groupKey(group))) {
        for (const piece of pieces) rows.push({ kind: "file", file: piece, indented: true });
      }
    }
  }

  for (const file of files) {
    if (!listed.has(file.id)) rows.push({ kind: "file", file, indented: false });
  }
  return rows;
}

/** Every file id in on-screen order: pieces group by group, then files no group lists yet. */
export function fileOrder(groups: FileGroupView[], files: FileView[]): string[] {
  const present = new Set(files.map((file) => file.id));
  const ids = groups.flatMap((group) => group.file_ids).filter((id) => present.has(id));
  const listed = new Set(ids);
  for (const file of files) {
    if (!listed.has(file.id)) ids.push(file.id);
  }
  return ids;
}
