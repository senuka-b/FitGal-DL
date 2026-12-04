// Command palette logic: which rows to show for a query, and in what order.

/** An app-wide action the palette can run. */
export type AppAction = "games" | "browse" | "add" | "add-local" | "settings" | "pause-all" | "resume-all";

/** An action on one game. */
export type GameAction = "open" | "play" | "folder" | "move-folder" | "choose-files" | "pause" | "resume";

/** One row of the palette. */
export type PaletteItem =
  | { kind: "action"; action: AppAction; label: string }
  | { kind: "game"; action: GameAction; gameId: string; label: string }
  | { kind: "fitgirl"; query: string; label: string };

/** What the palette needs to know about a game; the caller builds it in sidebar order. */
export interface PaletteGame {
  id: string;
  name: string;
  canPlay: boolean;
  canPause: boolean;
  canMove: boolean;
  canEdit: boolean;
  canResume: boolean;
}

/** The app actions, in the order the empty palette lists them. */
export const ACTIONS: { action: AppAction; label: string }[] = [
  { action: "games", label: "My games" },
  { action: "browse", label: "Browse FitGirl" },
  { action: "add", label: "Add links…" },
  { action: "add-local", label: "Add existing game…" },
  { action: "settings", label: "Settings" },
  { action: "pause-all", label: "Pause all" },
  { action: "resume-all", label: "Resume all" },
];

const MAX_ROWS = 12;
const MAX_GAMES_WITH_ACTIONS = 3;

/**
 * How well `label` matches `query`: 0 equals it, 1 starts with it, 2 a word
 * starts with it, 3 it appears anywhere, `null` no match. Case-insensitive,
 * plain text; surrounding spaces of the query are ignored.
 */
export function matchRank(label: string, query: string): number | null {
  const text = label.toLowerCase();
  const needle = query.trim().toLowerCase();
  const at = text.indexOf(needle);
  if (at === -1) return null;
  if (text === needle) return 0;
  if (at === 0) return 1;
  if (text.includes(` ${needle}`)) return 2;
  return 3;
}

/** Keeps the items whose label matches, best rank first, source order within a rank. */
function rankedMatches<T>(items: T[], labelOf: (item: T) => string, query: string): T[] {
  const ranked: { item: T; rank: number }[] = [];
  for (const item of items) {
    const rank = matchRank(labelOf(item), query);
    if (rank !== null) ranked.push({ item, rank });
  }
  // Array.sort is stable, so equal ranks keep their source order.
  ranked.sort((a, b) => a.rank - b.rank);
  return ranked.map((entry) => entry.item);
}

function openRow(game: PaletteGame): PaletteItem {
  return { kind: "game", action: "open", gameId: game.id, label: game.name };
}

/** The per-game action rows for one game, only those that apply. */
function gameActionRows(game: PaletteGame): PaletteItem[] {
  const row = (action: GameAction, label: string): PaletteItem => ({
    kind: "game",
    action,
    gameId: game.id,
    label,
  });
  const rows: PaletteItem[] = [];
  if (game.canPlay) rows.push(row("play", `Play ${game.name}`));
  rows.push(row("folder", `Open folder of ${game.name}`));
  if (game.canMove) rows.push(row("move-folder", `Move folder of ${game.name}`));
  if (game.canEdit) rows.push(row("choose-files", `Choose files of ${game.name}`));
  if (game.canPause) rows.push(row("pause", `Pause ${game.name}`));
  if (game.canResume) rows.push(row("resume", `Resume ${game.name}`));
  return rows;
}

/** The rows to show for `query`, at most 12, with the FitGirl search row last when typing. */
export function paletteItems(query: string, games: PaletteGame[]): PaletteItem[] {
  const text = query.trim();

  if (text === "") {
    const actions: PaletteItem[] = ACTIONS.map((a) => ({ kind: "action", ...a }));
    return [...actions, ...games.map(openRow)].slice(0, MAX_ROWS);
  }

  const matchedGames = rankedMatches(games, (game) => game.name, text);
  const matchedActions = rankedMatches(ACTIONS, (a) => a.label, text);

  const rows: PaletteItem[] = matchedGames.map(openRow);
  for (const game of matchedGames.slice(0, MAX_GAMES_WITH_ACTIONS)) {
    rows.push(...gameActionRows(game));
  }
  for (const a of matchedActions) rows.push({ kind: "action", ...a });

  // Leave room so the FitGirl row always fits as the last row.
  const fitgirl: PaletteItem = {
    kind: "fitgirl",
    query: text,
    label: `Search FitGirl for "${text}"`,
  };
  return [...rows.slice(0, MAX_ROWS - 1), fitgirl];
}
