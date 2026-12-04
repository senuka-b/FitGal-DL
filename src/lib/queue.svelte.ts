// The live download queue as reactive state. It listens to the backend's
// `queue-event` and `queue-resync` events and keeps `games`, `speeds` and
// `waitingFile` in step. The IPC is injected (`QueueSource`) so tests can fake it.

import type { FileId, FileView, GameId, GameView, QueueEvent, QueueSnapshot } from "./api";

/** How a folder move ended. `leftAtTarget`: a failed move left files at the target folder. */
export type MoveResult =
  | { ok: true; from: string; to: string; warning: string | null }
  | { ok: false; from: string; leftAtTarget: boolean; reason: string };

/** Where the queue gets its data: one snapshot command and two event streams. */
export interface QueueSource {
  snapshot: () => Promise<QueueSnapshot>;
  onQueueEvent: (handler: (event: QueueEvent) => void) => Promise<() => void>;
  onQueueResync: (handler: () => void) => Promise<() => void>;
}

/** The queue as the UI shows it. Create one, call `connect()`, call `disconnect()` when done. */
export class Queue {
  games: GameView[] = $state([]);
  /** The file the resolver is waiting on the user for, if any. */
  waitingFile: FileId | null = $state(null);
  /** Current bytes per second of each downloading file. */
  speeds: Record<FileId, number> = $state({});
  /** How each game's last folder move ended, until `clearMove` is called. */
  lastMove: Record<GameId, MoveResult> = $state({});

  #source: QueueSource;
  #onError: (error: unknown) => void;

  /** Events that arrive while a snapshot is being fetched; null when none is in flight. */
  #buffered: QueueEvent[] | null = null;
  #refreshing = false;
  #refreshAgain = false;

  #unlisteners: (() => void)[] = [];
  #disposed = false;

  /** `onError` receives any failure of the snapshot command. */
  constructor(source: QueueSource, onError: (error: unknown) => void) {
    this.#source = source;
    this.#onError = onError;
  }

  /** Listens to both event streams first, then fetches the snapshot, so no event falls between. */
  async connect(): Promise<void> {
    const onEvent = await this.#source.onQueueEvent((event) => this.#receive(event));
    const onResync = await this.#source.onQueueResync(() => void this.refresh());
    if (this.#disposed) {
      // `disconnect()` ran while we were subscribing: undo at once.
      onEvent();
      onResync();
      return;
    }
    this.#unlisteners.push(onEvent, onResync);
    await this.refresh();
  }

  /** Stops listening. Safe before `connect()` has resolved. */
  disconnect(): void {
    this.#disposed = true;
    for (const unlisten of this.#unlisteners) unlisten();
    this.#unlisteners = [];
  }

  /** Forgets the result of a game's last move, once the user has seen it. */
  clearMove(game: GameId): void {
    delete this.lastMove[game];
  }

  /**
   * Fetches a snapshot and applies it, then replays the events that arrived
   * meanwhile, in order. A request during a fetch runs one more round after it.
   */
  async refresh(): Promise<void> {
    if (this.#refreshing) {
      this.#refreshAgain = true;
      return;
    }
    this.#refreshing = true;
    try {
      do {
        this.#refreshAgain = false;
        this.#buffered = [];
        try {
          this.#applySnapshot(await this.#source.snapshot());
        } catch (error) {
          this.#onError(error);
        }
        const held: QueueEvent[] = this.#buffered;
        this.#buffered = null;
        for (const event of held) this.#handle(event);
      } while (this.#refreshAgain);
    } finally {
      this.#buffered = null;
      this.#refreshing = false;
    }
  }

  #applySnapshot(next: QueueSnapshot): void {
    this.games = next.games;
    this.waitingFile = next.resolver_waiting;
  }

  /** Applies an event now, or holds it until the snapshot in flight has been applied. */
  #receive(event: QueueEvent): void {
    if (this.#buffered) this.#buffered.push(event);
    else this.#handle(event);
  }

  #replaceFile(view: FileView): void {
    const game = this.games.find((candidate) => candidate.id === view.game_id);
    if (!game) return;
    const index = game.files.findIndex((file) => file.id === view.id);
    if (index >= 0) game.files[index] = view;
    else game.files.push(view);
  }

  #handle(event: QueueEvent): void {
    if ("GameAdded" in event || "GameChanged" in event) {
      const view = "GameAdded" in event ? event.GameAdded : event.GameChanged;
      const index = this.games.findIndex((game) => game.id === view.id);
      if (index >= 0) this.games[index] = view;
      else this.games.push(view);
    } else if ("GameRemoved" in event) {
      this.games = this.games.filter((game) => game.id !== event.GameRemoved);
    } else if ("FileRemoved" in event) {
      delete this.speeds[event.FileRemoved];
      for (const game of this.games) {
        game.files = game.files.filter((file) => file.id !== event.FileRemoved);
      }
    } else if ("FileChanged" in event) {
      if (event.FileChanged.status !== "Downloading") delete this.speeds[event.FileChanged.id];
      this.#replaceFile(event.FileChanged);
    } else if ("Progress" in event) {
      for (const progress of event.Progress) {
        this.speeds[progress.id] = progress.bytes_per_second;
        for (const game of this.games) {
          const file = game.files.find((candidate) => candidate.id === progress.id);
          if (file) {
            file.bytes_done = progress.bytes_done;
            file.bytes_total = progress.bytes_total;
          }
        }
      }
    } else if ("ResolverWaiting" in event) {
      this.waitingFile = event.ResolverWaiting;
    } else if ("ExtractProgress" in event) {
      const game = this.games.find((candidate) => candidate.id === event.ExtractProgress.game);
      if (game?.extraction.state === "extracting") {
        game.extraction = { state: "extracting", percent: event.ExtractProgress.percent };
      }
    } else if ("MoveProgress" in event) {
      const { game: id, bytes_done, bytes_total } = event.MoveProgress;
      const game = this.games.find((candidate) => candidate.id === id);
      if (game?.moving) game.moving = { to: game.moving.to, bytes_done, bytes_total };
    } else if ("MoveFinished" in event) {
      const { game, from, to } = event.MoveFinished;
      this.lastMove[game] = { ok: true, from, to, warning: null };
    } else if ("MoveOldCopyLeft" in event) {
      const { game, from, to, warning } = event.MoveOldCopyLeft;
      this.lastMove[game] = { ok: true, from, to, warning };
    } else if ("MoveFailed" in event) {
      const { game, from, left_at_target, reason } = event.MoveFailed;
      this.lastMove[game] = { ok: false, from, leftAtTarget: left_at_target, reason };
    }
  }
}
