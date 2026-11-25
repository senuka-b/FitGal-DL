// The rules of the "Choose files" review: which files are optional, how the
// batch becomes a list of games with files, how a checkbox changes the
// selection, and what the add button says. Pure rules, so tests pin them down
// without a webview.
//
// The selection is a set of UNCHECKED links. A link that is not in the set is
// checked, so every new link (for example from a later page fetch) starts
// checked without any extra bookkeeping.

import type { BatchGroup, BatchRow, Origin } from "./api";
import { fileCount, groupFolder, groupName, originForAdd, originForGroup } from "./pages";

/** One file in the review. */
export interface ReviewFile {
  link: string;
  filename: string;
  optional: boolean;
}

/** One game in the review: its files in paste order and the group it came from. */
export interface ReviewGame {
  name: string;
  folder: string;
  files: ReviewFile[];
  group: BatchGroup;
}

/** One `add_game` call: only the checked links of one game. */
export interface AddPlan {
  name: string;
  folder: string;
  links: string[];
  origin: Origin;
}

const OPTIONAL_PREFIX = "fg-optional-";

/** FitGirl's optional (bonus or language) files are named `fg-optional-…`. */
export function isOptional(filename: string): boolean {
  return filename.toLowerCase().startsWith(OPTIONAL_PREFIX);
}

/** The name shown for a link with no accepted row: its `#fragment`, else the link. */
function fallbackName(link: string): string {
  const hash = link.indexOf("#");
  return hash >= 0 && hash < link.length - 1 ? link.slice(hash + 1) : link;
}

/**
 * One review game per group. A single game keeps `folder` as given; with
 * several games each folder sits next to the first one, named after the game.
 */
export function buildReview(groups: BatchGroup[], rows: BatchRow[], folder: string): ReviewGame[] {
  const filenames = new Map<string, string>();
  for (const row of rows) {
    if (row.kind === "accepted") filenames.set(row.raw, row.filename);
  }

  return groups.map((group) => {
    const name = groupName(group);
    const files = group.links.map((link) => {
      const filename = filenames.get(link) ?? fallbackName(link);
      return { link, filename, optional: isOptional(filename) };
    });
    return {
      name,
      folder: groups.length > 1 ? groupFolder(folder, name) : folder,
      files,
      group,
    };
  });
}

/** A new selection with `link` flipped. */
export function toggle(unchecked: ReadonlySet<string>, link: string): Set<string> {
  const next = new Set(unchecked);
  if (!next.delete(link)) next.add(link);
  return next;
}

/** Everything checked. */
export function selectAll(): Set<string> {
  return new Set();
}

/** Everything in `links` unchecked. */
export function selectNone(links: string[]): Set<string> {
  return new Set(links);
}

/** Unchecks every optional file and leaves all other choices as they are. */
export function skipOptional(files: ReviewFile[], unchecked: ReadonlySet<string>): Set<string> {
  const next = new Set(unchecked);
  for (const file of files) {
    if (file.optional) next.add(file.link);
  }
  return next;
}

/** The checked links of `files`, in order. */
export function chosen(files: ReviewFile[], unchecked: ReadonlySet<string>): string[] {
  return files.filter((file) => !unchecked.has(file.link)).map((file) => file.link);
}

/** How many of `files` are checked. */
export function count(files: ReviewFile[], unchecked: ReadonlySet<string>): number {
  return chosen(files, unchecked).length;
}

/**
 * The `add_game` calls to make, in game order. Games with no checked link are
 * dropped. One game uses the name and folder typed in the add dialog; several
 * use their own.
 */
export function plan(
  games: ReviewGame[],
  unchecked: ReadonlySet<string>,
  several: boolean,
  singleName: string,
  singleFolder: string,
  source: Origin,
): AddPlan[] {
  const calls: AddPlan[] = [];
  for (const game of games) {
    const links = chosen(game.files, unchecked);
    if (links.length === 0) continue;
    calls.push(
      several
        ? { name: game.name, folder: game.folder, links, origin: originForGroup(game.group, source) }
        : {
            name: singleName,
            folder: singleFolder,
            links,
            origin: originForAdd([game.group], source),
          },
    );
  }
  return calls;
}

/** `37 of 40 files selected`. */
export function selectedLine(chosenCount: number, total: number): string {
  return `${chosenCount} of ${total} ${total === 1 ? "file" : "files"} selected`;
}

/** The add button: `Add 37 files`, `Add 2 games · 80 files`. */
export function addLabel(games: number, files: number): string {
  if (games <= 1) return `Add ${fileCount(files)}`;
  return `Add ${games} games · ${fileCount(files)}`;
}
