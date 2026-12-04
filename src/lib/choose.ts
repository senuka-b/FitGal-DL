// The rules of the "Choose files" review: which files are optional, how the
// batch becomes a list of games with files, how a checkbox changes the
// selection, and what the add button says. Pure rules, so tests pin them down
// without a webview.
//
// The selection is a set of UNCHECKED links. A link that is not in the set is
// checked, so every new link (for example from a later page fetch) starts
// checked without any extra bookkeeping.

import type { BatchFile, BatchGroup, BatchRow, Origin } from "./api";
import { allState, setSome } from "./checks";
import { fileCount, groupFolder, groupName, originForAdd, originForGroup } from "./pages";

/** One real file in the review: all the pieces of one file, ticked together. */
export interface ReviewFile {
  name: string;
  kind: BatchFile["kind"];
  links: string[];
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
  /** The game's unchecked links, in file order; stored as left out, not downloaded. */
  leftOut: string[];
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
    const files: ReviewFile[] = group.files.map((file) => ({
      name: file.name,
      kind: file.kind,
      links: file.links,
      optional: file.kind === "optional",
    }));
    const covered = new Set(group.files.flatMap((file) => file.links));
    for (const link of group.links) {
      if (covered.has(link)) continue;
      const filename = filenames.get(link) ?? fallbackName(link);
      const optional = isOptional(filename);
      files.push({ name: filename, kind: optional ? "optional" : "other", links: [link], optional });
    }
    return {
      name,
      folder: groups.length > 1 ? groupFolder(folder, name) : folder,
      files,
      group,
    };
  });
}

/** Whether none, some or all of a file's links are checked. */
export function fileState(
  file: ReviewFile,
  unchecked: ReadonlySet<string>,
): "none" | "some" | "all" {
  const checked = new Set(file.links.filter((link) => !unchecked.has(link)));
  return allState(file.links, checked);
}

/** A new selection with the file flipped: a fully checked file is unchecked, any other is checked whole. */
export function toggleFile(file: ReviewFile, unchecked: ReadonlySet<string>): Set<string> {
  return setSome(unchecked, file.links, fileState(file, unchecked) === "all");
}

/** Everything checked. */
export function selectAll(): Set<string> {
  return new Set();
}

/** Everything in `links` unchecked. */
export function selectNone(links: string[]): Set<string> {
  return new Set(links);
}

/** Unchecks every link of every optional file and leaves all other choices as they are. */
export function skipOptional(files: ReviewFile[], unchecked: ReadonlySet<string>): Set<string> {
  let next = new Set(unchecked);
  for (const file of files) {
    if (file.optional) next = setSome(next, file.links, true);
  }
  return next;
}

/** The checked links of `files`, in order. */
export function chosen(files: ReviewFile[], unchecked: ReadonlySet<string>): string[] {
  return files.flatMap((file) => file.links.filter((link) => !unchecked.has(link)));
}

/** How many of `files` have at least one checked link. */
export function count(files: ReviewFile[], unchecked: ReadonlySet<string>): number {
  return files.filter((file) => fileState(file, unchecked) !== "none").length;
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
    const leftOut = game.files.flatMap((file) => file.links.filter((link) => unchecked.has(link)));
    calls.push(
      several
        ? {
            name: game.name,
            folder: game.folder,
            links,
            origin: originForGroup(game.group, source),
            leftOut,
          }
        : {
            name: singleName,
            folder: singleFolder,
            links,
            origin: originForAdd([game.group], source),
            leftOut,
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
