// Select mode state: which cards on My games and which rows in a game's file
// list are ticked. One shared store, so the Escape key and the dialogs can
// reach it from anywhere. The tick rules live in checks.ts.

import type { FileId, GameId } from "./api";
import { applyClick, prune, setAll, setSome } from "./checks";

/** Select-mode state for games (the Dashboard) and for files (the focus panel). */
class SelectStore {
  /** Whether the Dashboard is in select mode. */
  gamesOn = $state(false);
  /** The ticked games. */
  games = $state(new Set<GameId>());
  /** Whether the file list is in select mode. */
  filesOn = $state(false);
  /** The ticked files. */
  files = $state(new Set<FileId>());

  /** The card a Shift-click extends from; not reactive, nothing draws it. */
  private gameAnchor: GameId | null = null;
  private fileAnchor: FileId | null = null;

  /** True while either mode is on. */
  get active(): boolean {
    return this.gamesOn || this.filesOn;
  }

  /** Turns game select mode on, with `first` already ticked when given. */
  startGames(first?: GameId): void {
    this.gamesOn = true;
    this.games = new Set(first === undefined ? [] : [first]);
    this.gameAnchor = first ?? null;
  }

  /** A click on a card: flips it, or with `shift` sets the range from the anchor. `order` is the cards as drawn. */
  clickGame(id: GameId, order: GameId[], shift: boolean): void {
    const next = applyClick(this.games, this.gameAnchor, order, id, shift);
    this.games = next.checked;
    this.gameAnchor = next.anchor;
  }

  /** Ticks every game of `order` when `on`, else none. */
  setAllGames(order: GameId[], on: boolean): void {
    this.games = setAll(order, on);
    this.gameAnchor = null;
  }

  /** Drops ticks for games that are no longer in `order`. */
  pruneGames(order: GameId[]): void {
    const kept = prune(this.games, order);
    if (kept.size !== this.games.size) this.games = kept;
    if (this.gameAnchor !== null && !order.includes(this.gameAnchor)) this.gameAnchor = null;
  }

  /** Leaves game select mode and forgets the ticks. */
  endGames(): void {
    this.gamesOn = false;
    this.games = new Set();
    this.gameAnchor = null;
  }

  /** Turns file select mode on with nothing ticked. */
  startFiles(): void {
    this.filesOn = true;
    this.files = new Set();
    this.fileAnchor = null;
  }

  /** A click on a file row: flips it, or with `shift` sets the range from the anchor. */
  clickFile(id: FileId, order: FileId[], shift: boolean): void {
    const next = applyClick(this.files, this.fileAnchor, order, id, shift);
    this.files = next.checked;
    this.fileAnchor = next.anchor;
  }

  /** Ticks every file of `order` when `on`, else none. */
  setAllFiles(order: FileId[], on: boolean): void {
    this.files = setAll(order, on);
    this.fileAnchor = null;
  }

  /** Ticks `ids` when `on`, else clears them; the other ticks stay (a group row's box). */
  setSomeFiles(ids: FileId[], on: boolean): void {
    this.files = setSome(this.files, ids, on);
  }

  /** Drops ticks for files that are no longer in `order`. */
  pruneFiles(order: FileId[]): void {
    const kept = prune(this.files, order);
    if (kept.size !== this.files.size) this.files = kept;
    if (this.fileAnchor !== null && !order.includes(this.fileAnchor)) this.fileAnchor = null;
  }

  /** Leaves file select mode and forgets the ticks. */
  endFiles(): void {
    this.filesOn = false;
    this.files = new Set();
    this.fileAnchor = null;
  }

  /** Leaves both modes. */
  end(): void {
    this.endGames();
    this.endFiles();
  }
}

/** The one select-mode store. */
export const selectStore = new SelectStore();
