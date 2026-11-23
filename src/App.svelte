<script lang="ts">
  import { onMount } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import * as api from "./lib/api";
  import type {
    BatchRow,
    FileView,
    GameView,
    ParseResult,
    QueueEvent,
    QueueSnapshot,
    Settings,
    Target,
    GameStatus,
  } from "./lib/api";

  /** How many raw events the log keeps. */
  const LOG_LIMIT = 200;

  // Queue state, kept in step by `queue-event` and `queue-resync`.
  let games: GameView[] = $state([]);
  let maxConcurrent: number = $state(0);
  let waitingFile: string | null = $state(null);
  let speeds: Record<string, number> = $state({});
  let eventLog: string[] = $state([]);
  let errorText: string = $state("");

  let pasted: string = $state("");
  let parsed: ParseResult | null = $state(null);
  let gameName: string = $state("");
  let gameFolder: string = $state("");

  let settings: Settings | null = $state(null);
  let deleteFiles: boolean = $state(false);

  function fail(error: unknown): void {
    errorText = api.describeError(error);
  }

  /** Runs a command; shows its error, if any. */
  async function run(action: () => Promise<unknown>): Promise<void> {
    try {
      await action();
      errorText = "";
    } catch (error) {
      fail(error);
    }
  }

  function applySnapshot(next: QueueSnapshot): void {
    games = next.games;
    maxConcurrent = next.max_concurrent;
    waitingFile = next.resolver_waiting;
  }

  /** Events that arrive while a snapshot is being fetched; null when none is in flight. */
  let buffered: QueueEvent[] | null = null;
  let refreshing = false;
  let refreshAgain = false;

  /** Applies an event now, or holds it until the snapshot in flight has been applied. */
  function receive(event: QueueEvent): void {
    if (buffered) buffered.push(event);
    else handleEvent(event);
  }

  /**
   * Fetches a snapshot and applies it, then replays the events that arrived
   * meanwhile, in order. A request during a fetch runs one more round after it.
   */
  async function refresh(): Promise<void> {
    if (refreshing) {
      refreshAgain = true;
      return;
    }
    refreshing = true;
    try {
      do {
        refreshAgain = false;
        buffered = [];
        await run(async () => applySnapshot(await api.snapshot()));
        const held: QueueEvent[] = buffered;
        buffered = null;
        for (const event of held) handleEvent(event);
      } while (refreshAgain);
    } finally {
      buffered = null;
      refreshing = false;
    }
  }

  function replaceFile(view: FileView): void {
    const game = games.find((candidate) => candidate.id === view.game_id);
    if (!game) return;
    const index = game.files.findIndex((file) => file.id === view.id);
    if (index >= 0) game.files[index] = view;
    else game.files.push(view);
  }

  function handleEvent(event: QueueEvent): void {
    eventLog = [JSON.stringify(event), ...eventLog].slice(0, LOG_LIMIT);
    if ("GameAdded" in event) {
      const view = event.GameAdded;
      const index = games.findIndex((game) => game.id === view.id);
      if (index >= 0) games[index] = view;
      else games.push(view);
    } else if ("GameRemoved" in event) {
      games = games.filter((game) => game.id !== event.GameRemoved);
    } else if ("FileRemoved" in event) {
      delete speeds[event.FileRemoved];
      for (const game of games) {
        game.files = game.files.filter((file) => file.id !== event.FileRemoved);
      }
    } else if ("FileChanged" in event) {
      if (event.FileChanged.status !== "Downloading") delete speeds[event.FileChanged.id];
      replaceFile(event.FileChanged);
    } else if ("Progress" in event) {
      for (const progress of event.Progress) {
        speeds[progress.id] = progress.bytes_per_second;
        for (const game of games) {
          const file = game.files.find((candidate) => candidate.id === progress.id);
          if (file) {
            file.bytes_done = progress.bytes_done;
            file.bytes_total = progress.bytes_total;
          }
        }
      }
    } else if ("ResolverWaiting" in event) {
      waitingFile = event.ResolverWaiting;
    }
  }

  onMount(() => {
    const unlisteners: UnlistenFn[] = [];
    let disposed = false;

    async function start(): Promise<void> {
      // Listen first, then fetch, so no event falls between the two.
      const onEvent = await listen<QueueEvent>("queue-event", (message) =>
        receive(message.payload),
      );
      const onResync = await listen("queue-resync", () => void refresh());
      if (disposed) {
        onEvent();
        onResync();
        return;
      }
      unlisteners.push(onEvent, onResync);
      await refresh();
      await run(async () => (settings = await api.getSettings()));
    }
    void start();

    return () => {
      disposed = true;
      for (const unlisten of unlisteners) unlisten();
    };
  });

  async function parsePasted(): Promise<void> {
    await run(async () => {
      const result = await api.parseLinks(pasted);
      parsed = result;
      gameName = result.suggested_name ?? "";
      gameFolder = result.suggested_folder ?? "";
    });
  }

  async function pickFolder(): Promise<void> {
    await run(async () => {
      const chosen = await open({ directory: true });
      if (typeof chosen === "string") gameFolder = chosen;
    });
  }

  function acceptedLinks(rows: BatchRow[]): string[] {
    const links: string[] = [];
    for (const row of rows) {
      if (row.kind === "accepted") links.push(row.raw);
    }
    return links;
  }

  async function addParsed(): Promise<void> {
    if (!parsed) return;
    const links = acceptedLinks(parsed.rows);
    await run(async () => {
      await api.addGame(gameName, gameFolder, links);
      parsed = null;
      pasted = "";
    });
  }

  async function saveSettings(): Promise<void> {
    if (!settings) return;
    const toSave = settings;
    await run(async () => (settings = await api.setSettings(toSave)));
  }

  /** An empty text box means "not set". */
  function blankToNull(text: string): string | null {
    return text.trim() === "" ? null : text;
  }

  function statusText(status: unknown): string {
    return typeof status === "string" ? status : JSON.stringify(status);
  }

  function counts(game: GameView): string {
    const tally: Record<string, number> = {};
    for (const file of game.files) {
      const key = typeof file.status === "string" ? file.status : Object.keys(file.status)[0];
      tally[key] = (tally[key] ?? 0) + 1;
    }
    return Object.entries(tally)
      .map(([key, count]) => `${key}: ${count}`)
      .join(", ");
  }

  function bytes(done: number, total: number | null): string {
    return `${done} / ${total ?? "?"} bytes`;
  }

  /** The game status, from its files; same precedence as `game_status` in the core crate. */
  function gameStatus(game: GameView): GameStatus {
    const names: string[] = game.files.map((file) =>
      typeof file.status === "string" ? file.status : Object.keys(file.status)[0],
    );
    const has = (wanted: string[]): boolean => names.some((name) => wanted.includes(name));
    if (has(["WaitingForUser"])) return "WaitingForUser";
    if (has(["Resolving", "Downloading", "Verifying"])) return "Active";
    if (has(["Retrying"])) return "Retrying";
    const failed: number = names.filter((name) => name === "Failed").length;
    if (failed > 0) return { Failed: { count: failed } };
    if (has(["Paused"])) return "Paused";
    if (has(["Queued"])) return "Queued";
    return "Done";
  }

  function gameBytesDone(game: GameView): number {
    return game.files.reduce((sum, file) => sum + file.bytes_done, 0);
  }

  /** The sum of the file totals, or `null` while any file's total is unknown. */
  function gameBytesTotal(game: GameView): number | null {
    let sum = 0;
    for (const file of game.files) {
      if (file.bytes_total === null) return null;
      sum += file.bytes_total;
    }
    return sum;
  }
</script>

<h1>FitGal-DL debug page</h1>

{#if errorText}
  <p role="alert"><strong>{errorText}</strong></p>
{/if}

<section>
  <h2>Add links</h2>
  <textarea rows="6" cols="80" bind:value={pasted} placeholder="Paste links or HTML"></textarea>
  <div><button onclick={parsePasted}>Parse</button></div>

  {#if parsed}
    <table border="1">
      <thead>
        <tr><th>Result</th><th>Link</th><th>Detail</th></tr>
      </thead>
      <tbody>
        {#each parsed.rows as row, index (index)}
          <tr>
            {#if row.kind === "accepted"}
              <td>accepted</td>
              <td>{row.raw}</td>
              <td>{row.filename}</td>
            {:else}
              <td>rejected ({row.reason})</td>
              <td>{row.raw}</td>
              <td>{row.message}</td>
            {/if}
          </tr>
        {/each}
      </tbody>
    </table>
    <div>
      <label>Name <input bind:value={gameName} /></label>
    </div>
    <div>
      <label>Folder <input size="60" bind:value={gameFolder} /></label>
      <button onclick={pickFolder}>Pick…</button>
    </div>
    <button onclick={addParsed}>Add</button>
  {/if}
</section>

<section>
  <h2>Queue (max {maxConcurrent} at once)</h2>
  <div>
    <button onclick={() => run(() => api.pause("all"))}>Pause all</button>
    <button onclick={() => run(() => api.start("all"))}>Resume all</button>
    <button onclick={() => run(() => api.showBrowser())}>Show browser</button>
    <label><input type="checkbox" bind:checked={deleteFiles} /> delete files on remove</label>
  </div>
  {#if waitingFile}
    <p>Waiting for a click in the browser for file {waitingFile}.</p>
  {/if}

  {#snippet actions(target: Target)}
    <button onclick={() => run(() => api.start(target))}>Start</button>
    <button onclick={() => run(() => api.pause(target))}>Pause</button>
    <button onclick={() => run(() => api.retry(target))}>Retry</button>
    <button onclick={() => run(() => api.redownload(target))}>Redownload</button>
    <button onclick={() => run(() => api.remove(target, deleteFiles))}>Remove</button>
  {/snippet}

  {#each games as game (game.id)}
    {@const total = gameBytesTotal(game)}
    <article>
      <h3>{game.name} <small>{statusText(gameStatus(game))}</small></h3>
      <p>
        {game.folder} · {bytes(gameBytesDone(game), total)} · {counts(game)}
      </p>
      <div>
        {@render actions({ game: game.id })}
        <button onclick={() => run(() => api.openFolder(game.id))}>Open folder</button>
      </div>
      <table border="1">
        <thead>
          <tr>
            <th>File</th><th>Status</th><th>Bytes</th><th>Speed</th><th>Last error</th><th>Actions</th>
          </tr>
        </thead>
        <tbody>
          {#each game.files as file (file.id)}
            <tr>
              <td>{file.filename}</td>
              <td>{statusText(file.status)}</td>
              <td>{bytes(file.bytes_done, file.bytes_total)}</td>
              <td>{Math.round(speeds[file.id] ?? 0)} B/s</td>
              <td>{file.last_error ?? ""}</td>
              <td>{@render actions({ file: file.id })}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </article>
  {:else}
    <p>The queue is empty.</p>
  {/each}
</section>

<section>
  <h2>Settings</h2>
  {#if settings}
    <form
      onsubmit={(event) => {
        event.preventDefault();
        void saveSettings();
      }}
    >
      <div>
        <label>
          Concurrent downloads (1–8)
          <input type="number" min="1" max="8" bind:value={settings.max_concurrent} />
        </label>
      </div>
      <div>
        <label>
          Download root
          <input
            size="50"
            value={settings.download_root ?? ""}
            oninput={(event) => {
              if (settings) settings.download_root = blankToNull(event.currentTarget.value);
            }}
          />
        </label>
      </div>
      <div>
        <label>
          Wait time for the check (seconds, 1–120)
          <input type="number" min="1" max="120" bind:value={settings.token_wait_secs} />
        </label>
      </div>
      <div>
        <label>
          Browser path
          <input
            size="50"
            value={settings.browser_path ?? ""}
            oninput={(event) => {
              if (settings) settings.browser_path = blankToNull(event.currentTarget.value);
            }}
          />
        </label>
      </div>
      <div>
        <label><input type="checkbox" bind:checked={settings.show_browser} /> Show browser</label>
      </div>
      <div>
        <label>
          <input type="checkbox" bind:checked={settings.notifications} /> Notifications
        </label>
      </div>
      <button type="submit">Save settings</button>
    </form>
    <p>
      Concurrent downloads and notifications apply now; download root applies to the next game;
      browser path, show browser and wait time apply at the next browser launch (restart the app to
      force it).
    </p>
  {:else}
    <p>Loading settings…</p>
  {/if}
</section>

<section>
  <h2>Event log (last {LOG_LIMIT}, newest first)</h2>
  <pre>{eventLog.join("\n")}</pre>
</section>
