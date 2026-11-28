// Pure helpers for the library: which install buttons a game shows, the sidebar
// line, and the play-time texts. No DOM, no IPC.

import type { GameView, LibraryView } from "./api";

/** A game the owner added from disk: it has no files, and the library holds its executable. */
export function isLocal(game: GameView): boolean {
  return game.origin?.kind === "local";
}

/** Whether the library views (install panel, sidebar line) apply: extraction finished, or a local game. */
export function libraryReady(game: GameView): boolean {
  return game.extraction.state === "done" || isLocal(game);
}

/**
 * The folder to show for a game. A local game's folder is the library's
 * install folder (the user can change it); the queue's copy only remembers
 * where it was added.
 */
export function gameFolder(game: GameView, view: LibraryView | undefined): string {
  return (isLocal(game) && view?.install_folder) || game.folder;
}

export type ActionId =
  | "check"
  | "cancel_check"
  | "check_again"
  | "install_anyway"
  | "launch_setup"
  | "i_installed"
  | "i_finished"
  | "play"
  | "choose_folder"
  | "change_exe"
  | "set_cover"
  | "clear_cover";

export type InstallStage =
  | "hidden"
  | "not_checked"
  | "verifying"
  | "verify_failed"
  | "ready"
  | "setting_up"
  | "setup_failed"
  | "installed";

export interface InstallActionSet {
  stage: InstallStage;
  /** The one prominent button, if any. */
  primary: ActionId | null;
  /** The other buttons and links, in display order. */
  secondary: ActionId[];
}

/**
 * Which buttons the install panel shows. The panel appears once extraction is
 * done, or when the game already has a library entry past `not_checked`.
 * Without a repack (no `setup.exe`) the only way forward is "I installed it myself".
 */
export function installActions(
  view: LibraryView | undefined,
  extractionDone: boolean,
): InstallActionSet {
  const install = view?.install ?? { state: "not_checked" as const };
  if (!extractionDone && install.state === "not_checked") {
    return { stage: "hidden", primary: null, secondary: [] };
  }
  const hasRepack = view?.repack != null;

  switch (install.state) {
    case "not_checked":
      return hasRepack
        ? { stage: "not_checked", primary: "check", secondary: ["i_installed"] }
        : { stage: "not_checked", primary: "i_installed", secondary: [] };
    case "verifying":
      return { stage: "verifying", primary: "cancel_check", secondary: [] };
    case "verify_failed":
      return hasRepack
        ? { stage: "verify_failed", primary: "check_again", secondary: ["install_anyway", "i_installed"] }
        : { stage: "verify_failed", primary: "i_installed", secondary: [] };
    case "ready":
      return hasRepack
        ? { stage: "ready", primary: "launch_setup", secondary: ["i_installed"] }
        : { stage: "ready", primary: "i_installed", secondary: [] };
    case "setting_up":
      return { stage: "setting_up", primary: "i_finished", secondary: [] };
    case "setup_failed":
      return hasRepack
        ? { stage: "setup_failed", primary: "launch_setup", secondary: ["i_installed"] }
        : { stage: "setup_failed", primary: "i_installed", secondary: [] };
    case "installed": {
      const cover: ActionId[] = view?.has_cover ? ["set_cover", "clear_cover"] : ["set_cover"];
      if (!view?.install_folder) {
        return { stage: "installed", primary: "choose_folder", secondary: cover };
      }
      if (!view.executable) {
        return { stage: "installed", primary: "change_exe", secondary: ["choose_folder", ...cover] };
      }
      return {
        stage: "installed",
        primary: "play",
        secondary: ["change_exe", "choose_folder", ...cover],
      };
    }
  }
}

/**
 * The sidebar line for a game: `ready to install` (amber: it waits for the
 * user), `installing`, `playing`, `installed` or `installed · 3 h played`.
 * Null when there is nothing to say.
 */
export function libraryLine(
  view: LibraryView | undefined,
  extractionDone: boolean,
): { text: string; tone: "amber" | "neutral" | "none" } | null {
  if (!view || !extractionDone) return null;
  if (view.playing) return { text: "playing", tone: "neutral" };
  switch (view.install.state) {
    case "ready":
      return { text: "ready to install", tone: "amber" };
    case "setting_up":
      return { text: "installing", tone: "neutral" };
    case "installed":
      return {
        text:
          view.play_seconds > 0
            ? `installed · ${formatPlayTime(view.play_seconds)} played`
            : "installed",
        tone: "neutral",
      };
    default:
      return null;
  }
}

/** Play time: `not played`, `<1 min`, `42 min`, `1 h 2 min`, `100 h`. */
export function formatPlayTime(seconds: number): string {
  if (seconds <= 0) return "not played";
  const minutes = Math.floor(seconds / 60);
  if (minutes < 1) return "<1 min";
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return rest === 0 ? `${hours} h` : `${hours} h ${rest} min`;
}

const DAY = 86_400;

/** When a game was last played, relative to now; a UTC date (`2026-10-01`) after 30 days. */
export function formatLastPlayed(unixSeconds: number, nowSeconds: number): string {
  const diff = nowSeconds - unixSeconds;
  if (diff < 60) return "just now";
  if (diff < 3600) return `${Math.floor(diff / 60)} min ago`;
  if (diff < DAY) return `${Math.floor(diff / 3600)} h ago`;
  if (diff <= 30 * DAY) {
    const days = Math.floor(diff / DAY);
    return days === 1 ? "1 day ago" : `${days} days ago`;
  }
  return new Date(unixSeconds * 1000).toISOString().slice(0, 10);
}
