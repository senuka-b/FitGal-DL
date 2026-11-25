// What the add dialog needs to know about FitGirl page rows: which pages still
// need fetching, whether it must wait, and how groups become games. Pure
// rules, so tests pin them down without a webview.

import type { BatchGroup, BatchRow, FetchedPage, Origin } from "./api";

/**
 * The page URLs the dialog has not fetched yet, each once, in row order. The
 * caller adds every returned URL to `asked` before it starts the fetch.
 */
export function pagesToFetch(
  rows: BatchRow[],
  known: Map<string, FetchedPage>,
  asked: Set<string>,
): string[] {
  const urls: string[] = [];
  for (const row of rows) {
    if (row.kind !== "page") continue;
    if (known.has(row.raw) || asked.has(row.raw) || urls.includes(row.raw)) continue;
    urls.push(row.raw);
  }
  return urls;
}

/** True while a page row of the current parse is still being fetched. */
export function isBusy(rows: BatchRow[]): boolean {
  return rows.some((row) => row.kind === "page" && row.state.state === "fetching");
}

/** Retry: forget one page so the next parse fetches it again. */
export function forget(known: Map<string, FetchedPage>, asked: Set<string>, url: string): void {
  known.delete(url);
  asked.delete(url);
}

/** The name a group is added under: its suggestion, else its release. */
export function groupName(group: BatchGroup): string {
  return group.suggested_name ?? group.release ?? "Untitled";
}

/** `These links are N games: A, B`. */
export function groupsSummary(groups: BatchGroup[]): string {
  return `These links are ${groups.length} games: ${groups.map(groupName).join(", ")}`;
}

/** A game's origin: the page that supplied its links, else where the batch came from. */
export function originForGroup(group: BatchGroup, source: Origin): Origin {
  return group.origin_url === null ? source : { kind: "page", url: group.origin_url };
}

/**
 * The folder of another game in the batch: the first game's folder with its
 * last part swapped for `name`. Empty when no folder is known.
 */
export function groupFolder(firstFolder: string, name: string): string {
  const cut = Math.max(firstFolder.lastIndexOf("/"), firstFolder.lastIndexOf("\\"));
  return cut < 0 ? "" : `${firstFolder.slice(0, cut + 1)}${name}`;
}

/** A page row's count: `1 link`, `N links`. */
export function linkCount(count: number): string {
  return count === 1 ? "1 link" : `${count} links`;
}

/** `1 file`, `N files`. */
export function fileCount(count: number): string {
  return count === 1 ? "1 file" : `${count} files`;
}

/**
 * A done page row's line: how many of its links were accepted, or, when the
 * page gave links but none were accepted, that they were all listed already.
 */
export function pageCountLine(given: number, accepted: number): string {
  return accepted === 0 && given > 0 ? `all ${given} already listed` : linkCount(accepted);
}

/** The origin for a one-game add: the page that supplied the group, else the source. */
export function originForAdd(groups: BatchGroup[], source: Origin): Origin {
  return groups.length === 1 ? originForGroup(groups[0], source) : source;
}
