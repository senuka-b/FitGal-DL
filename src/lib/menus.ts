// What the right-click menu offers for each kind of target. Pure: no DOM and no
// backend calls, so every rule is tested; App.svelte runs the chosen id.

import type { FileView, GameView, LibraryView, PostDetail } from "./api";
import { canDownload } from "./browse";
import { fileBulk, gameBulk } from "./checks";
import { canMoveFolder } from "./move";
import { fileActions, gameExtraction, primaryAction } from "./status";
import type { ExtractAction, FileAction, PrimaryAction } from "./status";

/** One row of the menu. `id` names what to run; the rest is how it draws. */
export type MenuItem =
  | { kind: "action"; id: string; label: string; danger?: boolean; disabled?: boolean }
  | { kind: "check"; id: string; label: string; checked: boolean }
  | { kind: "separator" };

/** What was right-clicked, with the facts the item rules need. */
export type MenuTarget =
  | {
      kind: "game";
      game: GameView;
      view: LibraryView | undefined;
      /** The menu is for the game's own page, so Open makes no sense. */
      onOwnPage: boolean;
      /** The window switch cannot be turned on while the download window is off. */
      scheduleLocked: boolean;
      /** The delete-archives switch is shown on the game's page. */
      canDeleteSwitch: boolean;
      /** The surface can start select mode with this game ticked. */
      selectable: boolean;
    }
  | { kind: "game-selection"; games: GameView[] }
  | { kind: "file"; file: FileView }
  | { kind: "file-selection"; files: FileView[] }
  | { kind: "browse-card"; url: string }
  | { kind: "browse-post"; detail: PostDetail }
  | { kind: "text"; hasSelection: boolean; editable: boolean }
  | { kind: "selection" }
  | { kind: "app" };

const SEPARATOR: MenuItem = { kind: "separator" };

function action(id: string, label: string, extra: { danger?: boolean; disabled?: boolean } = {}): MenuItem {
  return { kind: "action", id, label, ...extra };
}

function count(n: number, noun: "game" | "file"): string {
  return `${n} ${n === 1 ? noun : `${noun}s`}`;
}

const PRIMARY: Record<PrimaryAction, { id: string; label: string }> = {
  pause: { id: "pause", label: "Pause" },
  resume: { id: "resume", label: "Resume" },
  retry: { id: "retry", label: "Retry" },
};

const EXTRACT: Record<ExtractAction, { id: string; label: string }> = {
  extract: { id: "extract", label: "Extract" },
  cancel: { id: "cancel-extract", label: "Cancel extracting" },
  retry: { id: "retry-extract", label: "Retry extract" },
  password: { id: "password", label: "Enter password" },
};

const FILE_LABEL: Record<FileAction, string> = {
  start: "Start",
  pause: "Pause",
  retry: "Retry",
  redownload: "Redownload",
  remove: "Remove…",
  copyLink: "Copy link",
  replaceLink: "Replace link…",
  copyError: "Copy error",
};

function gameItems(target: Extract<MenuTarget, { kind: "game" }>): MenuItem[] {
  const { game, view } = target;
  const items: MenuItem[] = [];
  if (!target.onOwnPage) items.push(action("open", "Open"));
  if (view?.install.state === "installed" && !view.playing) items.push(action("play", "Play"));
  const primary = primaryAction(game.files);
  if (primary !== null) items.push(action(PRIMARY[primary].id, PRIMARY[primary].label));
  const extract = gameExtraction(game)?.action;
  if (extract) items.push(action(EXTRACT[extract].id, EXTRACT[extract].label));
  items.push(action("open-folder", "Open folder"));
  // Local games stay where they are; otherwise the item shows, greyed while the move is not allowed.
  if (game.origin?.kind !== "local") {
    items.push(action("move-folder", "Move folder…", { disabled: !canMoveFolder(game, view).ok }));
  }
  // A game added from disk has no downloads: its folder is the user's own.
  if (game.origin?.kind !== "local") {
    items.push(action("add-links", "Add links…"));
    items.push(action("choose-files", "Choose files…", { disabled: game.moving !== null }));
    items.push(action("copy-links", "Copy all links"));
    if (!target.scheduleLocked) {
      items.push({ kind: "check", id: "scheduled", label: "Only download in the window", checked: game.scheduled });
    }
  }
  if (target.canDeleteSwitch) {
    items.push({
      kind: "check",
      id: "delete-archives",
      label: "Delete archives after extracting",
      checked: game.delete_archives,
    });
  }
  if (target.selectable) items.push(action("select", "Select"));
  items.push(SEPARATOR, action("remove", "Remove…", { danger: true }));
  return items;
}

function gameSelectionItems(games: GameView[]): MenuItem[] {
  const bulk = gameBulk(games);
  const items: MenuItem[] = [];
  if (bulk.pause) items.push(action("bulk-pause", `Pause ${count(games.length, "game")}`));
  if (bulk.start) items.push(action("bulk-start", `Resume ${count(games.length, "game")}`));
  items.push(SEPARATOR, action("bulk-remove", `Remove ${count(games.length, "game")}…`, { danger: true }));
  return items;
}

function fileItems(file: FileView): MenuItem[] {
  const actions = fileActions(file);
  const items = actions.filter((id) => id !== "remove").map((id) => action(id, FILE_LABEL[id]));
  items.push(SEPARATOR, action("remove", FILE_LABEL.remove, { danger: true }));
  return items;
}

function fileSelectionItems(files: FileView[]): MenuItem[] {
  const items: MenuItem[] = [];
  for (const { action: kind, count: n } of fileBulk(files)) {
    if (kind === "pause") items.push(action("bulk-pause", `Pause ${count(n, "file")}`));
    else if (kind === "start") items.push(action("bulk-start", `Resume ${count(n, "file")}`));
    else if (kind === "retry") items.push(action("bulk-retry", `Retry ${count(n, "file")}`));
  }
  items.push(SEPARATOR, action("bulk-remove", `Remove ${count(files.length, "file")}…`, { danger: true }));
  return items;
}

function textItems(hasSelection: boolean, editable: boolean): MenuItem[] {
  const items: MenuItem[] = [];
  if (editable) items.push(action("cut", "Cut", { disabled: !hasSelection }));
  items.push(action("copy", "Copy", { disabled: !hasSelection }));
  if (editable) items.push(action("paste", "Paste"));
  items.push(action("select-all", "Select all"));
  return items;
}

/** The items for `target`; inside a dialog only the text and selection menus exist. */
export function menuItems(target: MenuTarget, inDialog: boolean): MenuItem[] {
  switch (target.kind) {
    case "text":
      return textItems(target.hasSelection, target.editable);
    case "selection":
      return [action("copy", "Copy")];
  }
  if (inDialog) return [];
  switch (target.kind) {
    case "game":
      return gameItems(target);
    case "game-selection":
      return gameSelectionItems(target.games);
    case "file":
      return fileItems(target.file);
    case "file-selection":
      return fileSelectionItems(target.files);
    case "browse-card":
      return [action("view", "View"), action("download", "Download…"), action("copy-address", "Copy page address")];
    case "browse-post":
      return [
        ...(canDownload(target.detail) ? [action("download", "Download…")] : []),
        action("back", "Back to results"),
        action("copy-address", "Copy page address"),
      ];
    case "app":
      return [
        action("paste-links", "Paste links…"),
        action("games", "My games"),
        action("browse", "Browse FitGirl"),
        action("settings", "Settings"),
        SEPARATOR,
        action("pause-all", "Pause all"),
        action("resume-all", "Resume all"),
      ];
  }
}
