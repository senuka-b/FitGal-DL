// The rules of the "Edit files" checklist of a game: which files it holds and
// which it left out, what ticking a box changes, what Apply says and whether
// it may run, and how a re-read of the pages merges in. Pure rules, so tests
// pin them down without a webview.
//
// The selection is a set of UNCHECKED link ids, as in `choose.ts`: a held link
// starts checked, a left-out link starts unchecked. `ReviewFile.links` hold
// link ids here, so `fileState` and `toggleFile` work unchanged.

import type { BatchGroup, BatchRow, FileId, GameView } from "./api";
import { linkCopyText } from "./checks";
import type { ReviewFile } from "./choose";
import { formatBytes } from "./format";
import { fileCount } from "./pages";

/** One link of the checklist. `held` is the game's file id when the game holds it. */
export interface EditLink {
  linkId: string;
  link: string;
  held: FileId | null;
  filename: string;
  bytesDone: number;
}

/** The checklist: real files in order, and every link by link id. */
export interface EditList {
  files: ReviewFile[];
  links: Map<string, EditLink>;
}

/** What Apply sends: links to add, file ids to remove, links to keep left out. */
export interface EditPlan {
  add: string[];
  remove: FileId[];
  leftOut: string[];
}

const NAMES_SHOWN = 8;
const NO_FILE_REMAINS = "At least one file must stay. To remove the game, use Remove.";

/** Held real files first, in group order, then the left-out files. */
export function buildEditList(game: GameView): EditList {
  const byId = new Map(game.files.map((file) => [file.id, file]));
  const links = new Map<string, EditLink>();
  const files: ReviewFile[] = [];

  for (const group of game.file_groups) {
    const ids: string[] = [];
    for (const id of group.file_ids) {
      const file = byId.get(id);
      if (!file) continue;
      links.set(file.link_id, {
        linkId: file.link_id,
        link: linkCopyText(file),
        held: file.id,
        filename: file.filename,
        bytesDone: file.bytes_done,
      });
      ids.push(file.link_id);
    }
    if (ids.length > 0) {
      files.push({ name: group.name, kind: group.kind, links: ids, optional: group.kind === "optional" });
    }
  }

  const byLink = new Map(game.left_out.map((item) => [item.link, item]));
  const placed = new Set<string>();
  const addLeftOut = (name: string, kind: ReviewFile["kind"], urls: string[]) => {
    const ids: string[] = [];
    for (const url of urls) {
      const item = byLink.get(url);
      if (!item || links.has(item.link_id)) continue;
      links.set(item.link_id, {
        linkId: item.link_id,
        link: item.link,
        held: null,
        filename: item.filename,
        bytesDone: 0,
      });
      placed.add(url);
      ids.push(item.link_id);
    }
    if (ids.length > 0) files.push({ name, kind, links: ids, optional: kind === "optional" });
  };
  for (const group of game.left_out_groups) addLeftOut(group.name, group.kind, group.links);
  for (const item of game.left_out) {
    if (!placed.has(item.link)) addLeftOut(item.filename, "other", [item.link]);
  }
  return { files, links };
}

/** The link ids a freshly opened checklist has unticked: every one the game does not hold. */
export function startingUnchecked(list: EditList): Set<string> {
  const unchecked = new Set<string>();
  for (const link of list.links.values()) {
    if (link.held === null) unchecked.add(link.linkId);
  }
  return unchecked;
}

/**
 * Adds the re-read files the list does not know, unticked. Matches by file id
 * (a link id), never by filename. A file with some known pieces gets a new row
 * of its unknown pieces only. Returns a new list; merging twice changes nothing.
 */
export function mergeReread(list: EditList, groups: BatchGroup[], rows: BatchRow[]): EditList {
  const found = new Map<string, { fileId: string; filename: string }>();
  for (const row of rows) {
    if (row.kind === "accepted") found.set(row.raw, { fileId: row.file_id, filename: row.filename });
  }

  const links = new Map(list.links);
  const files = list.files.map((file) => ({ ...file, links: [...file.links] }));
  const add = (name: string, kind: ReviewFile["kind"], raws: string[], optional: boolean) => {
    const ids: string[] = [];
    for (const raw of raws) {
      const row = found.get(raw);
      if (!row || links.has(row.fileId)) continue;
      links.set(row.fileId, {
        linkId: row.fileId,
        link: raw,
        held: null,
        filename: row.filename,
        bytesDone: 0,
      });
      ids.push(row.fileId);
    }
    if (ids.length > 0) files.push({ name, kind, links: ids, optional });
  };

  for (const group of groups) {
    const covered = new Set<string>();
    for (const file of group.files) {
      for (const raw of file.links) covered.add(raw);
      add(file.name, file.kind, file.links, file.kind === "optional");
    }
    for (const raw of group.links) {
      if (covered.has(raw)) continue;
      const filename = found.get(raw)?.filename ?? raw;
      add(filename, "other", [raw], false);
    }
  }
  return { files, links };
}

/** What Apply would send; per link, so a half-ticked file sends only its unticked pieces. */
export function editPlan(list: EditList, unchecked: ReadonlySet<string>): EditPlan {
  const plan: EditPlan = { add: [], remove: [], leftOut: [] };
  for (const file of list.files) {
    for (const id of file.links) {
      const link = list.links.get(id);
      if (!link) continue;
      const ticked = !unchecked.has(id);
      if (link.held !== null) {
        if (!ticked) plan.remove.push(link.held);
      } else if (ticked) {
        plan.add.push(link.link);
      } else {
        plan.leftOut.push(link.link);
      }
    }
  }
  return plan;
}

/** Whether Apply may run; `reason` is null when there is simply nothing to apply. */
export function canApply(
  list: EditList,
  unchecked: ReadonlySet<string>,
): { ok: true } | { ok: false; reason: string | null } {
  const { add, remove } = editPlan(list, unchecked);
  if (add.length === 0 && remove.length === 0) return { ok: false, reason: null };
  let held = 0;
  for (const link of list.links.values()) {
    if (link.held !== null) held++;
  }
  if (held - remove.length + add.length === 0) return { ok: false, reason: NO_FILE_REMAINS };
  return { ok: true };
}

/** The Apply button: `Add 2 files`, `Remove 3 files`, `Add 2 · Remove 3 files`. */
export function applyLabel(add: number, remove: number): string {
  if (add > 0 && remove > 0) return `Add ${add} · Remove ${fileCount(remove)}`;
  if (remove > 0) return `Remove ${fileCount(remove)}`;
  if (add > 0) return `Add ${fileCount(add)}`;
  return "Apply";
}

/** The Apply label for the current ticks; counts are real files touched, as in the confirm dialog. */
export function editApplyLabel(list: EditList, unchecked: ReadonlySet<string>): string {
  const { added, removed } = changedFiles(list, unchecked);
  return applyLabel(added.length, removed.length);
}

/** Real-file rows with at least one added link, and with at least one removed link. */
export function changedFiles(
  list: EditList,
  unchecked: ReadonlySet<string>,
): { added: ReviewFile[]; removed: ReviewFile[] } {
  const added: ReviewFile[] = [];
  const removed: ReviewFile[] = [];
  for (const file of list.files) {
    const links = file.links.map((id) => list.links.get(id)).filter((link) => link !== undefined);
    if (links.some((link) => link.held === null && !unchecked.has(link.linkId))) added.push(file);
    if (links.some((link) => link.held !== null && unchecked.has(link.linkId))) removed.push(file);
  }
  return { added, removed };
}

/** The remove confirmation: first names, how many more, and what is already on disk. */
export function confirmText(
  removed: ReviewFile[],
  bytesDone: number,
): { title: string; body: string; names: string[]; more: string | null; downloaded: string | null } {
  const extra = removed.length - NAMES_SHOWN;
  return {
    title: `Remove ${fileCount(removed.length)}?`,
    body: "They will be deleted from disk permanently.",
    names: removed.slice(0, NAMES_SHOWN).map((file) => file.name),
    more: extra > 0 ? `and ${extra} more` : null,
    downloaded: bytesDone > 0 ? `${formatBytes(bytesDone)} already downloaded` : null,
  };
}

/** The bytes already downloaded by the held links that Apply would remove. */
export function removedBytes(list: EditList, unchecked: ReadonlySet<string>): number {
  let total = 0;
  for (const link of list.links.values()) {
    if (link.held !== null && unchecked.has(link.linkId)) total += link.bytesDone;
  }
  return total;
}
