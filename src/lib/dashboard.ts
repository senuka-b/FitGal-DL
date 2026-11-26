// Pure model of the Dashboard: one card per game, ordered and labelled.

import type { GameId, GameView, LibraryView } from "./api";
import { formatPlayTime } from "./library";
import { gamePercent, gameSidebarLine, type Speeds } from "./status";

export type CardKind = "playing" | "playable" | "locked";

export interface DashboardCard {
  id: GameId;
  name: string;
  kind: CardKind;
  badge: string;
  tone: "amber" | "neutral" | "error";
  /** Download percent 0-100 while downloading, else null. */
  percent: number | null;
  /** Why the last start failed, when it did. */
  error: string | null;
}

function cardFor(game: GameView, view: LibraryView | undefined, speeds: Speeds): DashboardCard {
  const base = { id: game.id, name: game.name, error: view?.last_error ?? null };
  if (view?.playing) {
    return { ...base, kind: "playing", badge: "Playing", tone: "neutral", percent: null };
  }
  if (view?.install.state === "installed") {
    const badge = view.play_seconds > 0 ? `Played ${formatPlayTime(view.play_seconds)}` : "Installed";
    return { ...base, kind: "playable", badge, tone: "neutral", percent: null };
  }
  const locked = { ...base, kind: "locked" as const };
  const install = view?.install;
  switch (install?.state) {
    case "ready":
      return { ...locked, badge: "Ready to install", tone: "amber", percent: null };
    case "setting_up":
      return { ...locked, badge: "Setting up", tone: "neutral", percent: null };
    case "verifying":
      return { ...locked, badge: `Checking files ${Math.round(install.percent)}%`, tone: "neutral", percent: null };
    case "setup_failed":
      return { ...locked, badge: "Setup failed", tone: "error", percent: null };
    case "verify_failed":
      return { ...locked, badge: "Files failed the check", tone: "error", percent: null };
  }
  const line = gameSidebarLine(game, speeds);
  const tone = line.key === "failed" ? "error" : line.key === "waiting" ? "amber" : "neutral";
  const percent = line.key === "downloading" ? Math.round(gamePercent(game.files) * 100) : null;
  return { ...locked, badge: line.text, tone, percent };
}

/**
 * Cards in display order: playing, installed by last played (newest first),
 * installed never played by name, then every other game in input order.
 * `_nowSeconds` is part of the call so a later badge can say "played 2 d ago".
 */
export function dashboardCards(
  games: GameView[],
  views: Record<GameId, LibraryView>,
  speeds: Speeds,
  _nowSeconds: number,
): DashboardCard[] {
  const cards = games.map((game) => ({ card: cardFor(game, views[game.id], speeds), view: views[game.id] }));
  const lastPlayed = (v: LibraryView | undefined) => v?.last_played ?? null;
  const rank = (kind: CardKind, v: LibraryView | undefined): number =>
    kind === "playing" ? 0 : kind === "locked" ? 3 : lastPlayed(v) !== null ? 1 : 2;
  const sorted = cards
    .map((entry, index) => ({ ...entry, index, rank: rank(entry.card.kind, entry.view) }))
    .sort((a, b) => {
      if (a.rank !== b.rank) return a.rank - b.rank;
      if (a.rank === 1) return (lastPlayed(b.view) ?? 0) - (lastPlayed(a.view) ?? 0) || a.index - b.index;
      if (a.rank === 2) return a.card.name.localeCompare(b.card.name) || a.index - b.index;
      return a.index - b.index;
    });
  return sorted.map((entry) => entry.card);
}
