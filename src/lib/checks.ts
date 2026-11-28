// Check-box rules for the file list and the sidebar, plus the link text the
// copy actions produce. Pure: no DOM, so the components stay thin.

import type { FileView, GameView } from "./api";
import { isActive } from "./status";

/** Svelte action: keeps a check box's indeterminate flag in step with `on`; it has no HTML attribute. */
export function indeterminate(node: HTMLInputElement, on: boolean) {
  node.indeterminate = on;
  return {
    update(next: boolean) {
      node.indeterminate = next;
    },
  };
}

/** A copy of `checked` with `id` flipped. A plain click also moves the caller's anchor to `id`. */
export function toggle(checked: ReadonlySet<string>, id: string): Set<string> {
  const next = new Set(checked);
  if (!next.delete(id)) next.add(id);
  return next;
}

/**
 * Ids a Shift-click covers: every row between `anchor` and `id`, inclusive, in
 * list order. With no anchor, or an anchor that left the list, only the
 * clicked row is covered.
 */
export function rangeTo(order: string[], anchor: string | null, id: string): Set<string> {
  const to = order.indexOf(id);
  const from = anchor === null ? -1 : order.indexOf(anchor);
  if (to < 0) return new Set();
  if (from < 0) return new Set([id]);
  const [first, last] = from <= to ? [from, to] : [to, from];
  return new Set(order.slice(first, last + 1));
}

/**
 * A click on a row's box. A plain click flips the row and moves the anchor to
 * it. A Shift-click sets every row from the anchor to the clicked one to the
 * clicked row's new state and keeps the anchor; with no anchor yet it acts on
 * the row alone and makes it the anchor.
 */
export function applyClick(
  checked: ReadonlySet<string>,
  anchor: string | null,
  order: string[],
  id: string,
  shift: boolean,
): { checked: Set<string>; anchor: string | null } {
  if (!shift) return { checked: toggle(checked, id), anchor: id };
  const on = !checked.has(id);
  const next = new Set(checked);
  for (const covered of rangeTo(order, anchor, id)) {
    if (on) next.add(covered);
    else next.delete(covered);
  }
  return { checked: next, anchor: anchor ?? id };
}

/** State of a check-all box: no row checked, some, or every row of `order`. */
export function allState(order: string[], checked: ReadonlySet<string>): "none" | "some" | "all" {
  const count = order.filter((id) => checked.has(id)).length;
  if (count === 0) return "none";
  return count === order.length ? "all" : "some";
}

/** Every id of `order` when `on`, else nothing. */
export function setAll(order: string[], on: boolean): Set<string> {
  return new Set(on ? order : []);
}

/** A copy of `checked` with every id of `ids` ticked when `on`, else cleared; the other ticks stay. */
export function setSome(checked: ReadonlySet<string>, ids: string[], on: boolean): Set<string> {
  const next = new Set(checked);
  for (const id of ids) {
    if (on) next.add(id);
    else next.delete(id);
  }
  return next;
}

/** `checked` without the ids that are no longer in `order`. */
export function prune(checked: ReadonlySet<string>, order: string[]): Set<string> {
  const present = new Set(order);
  return new Set([...checked].filter((id) => present.has(id)));
}

/** A bulk action offered for checked files. */
export type FileBulkAction = "pause" | "start" | "retry" | "remove";

/** Whether a file can be paused: queued, active or waiting for the schedule. */
function pausable(file: FileView): boolean {
  return isActive(file.status) || file.status === "Queued" || file.status === "WaitingForSchedule";
}

/** Whether a file has failed. */
function failed(file: FileView): boolean {
  return typeof file.status === "object" && "Failed" in file.status;
}

/** Bulk actions for checked files with how many each touches; actions that touch none are left out. */
export function fileBulk(files: FileView[]): { action: FileBulkAction; count: number }[] {
  const counts: { action: FileBulkAction; count: number }[] = [
    { action: "pause", count: files.filter(pausable).length },
    { action: "start", count: files.filter((file) => file.status === "Paused").length },
    { action: "retry", count: files.filter(failed).length },
    { action: "remove", count: files.length },
  ];
  return counts.filter((item) => item.count > 0);
}

/** Bulk actions offered for checked games: pause when any has a pausable file, resume when any has a paused or failed one. */
export function gameBulk(games: GameView[]): { pause: boolean; start: boolean } {
  const files = games.flatMap((game) => game.files);
  return {
    pause: files.some(pausable),
    start: files.some((file) => file.status === "Paused" || failed(file)),
  };
}

/** The file's link in the canonical form, `https://fuckingfast.co/<link_id>`. */
export function linkUrl(file: FileView): string {
  return `https://fuckingfast.co/${file.link_id}`;
}

/** The link with the percent-encoded file name as its fragment, which the add dialog accepts when pasted back. */
export function linkCopyText(file: FileView): string {
  return `${linkUrl(file)}#${encodeURIComponent(file.filename)}`;
}

/** One `linkCopyText` per line. */
export function linksText(files: FileView[]): string {
  return files.map(linkCopyText).join("\n");
}
