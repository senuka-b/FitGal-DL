<!-- The selected game: folder, title over the faded cover, stats, the big
     progress bar, game buttons, and the list of its files. -->
<script lang="ts">
  import * as api from "../api";
  import type { GameView, Schedule } from "../api";
  import { gameAccent } from "../color";
  import { DASH, formatBytes, formatDuration, formatPercent, formatSpeed } from "../format";
  import {
    barSegments,
    gameBytes,
    gamePercent,
    gameSecondsLeft,
    gameSpeed,
    gameStatus,
    primaryAction,
  } from "../status";
  import type { PrimaryAction, Speeds } from "../status";
  import { originLine, originTooltip } from "../origin";
  import { windowLabel } from "../window";
  import type { RemoveRequest, Run } from "../ui";
  import Cover from "./Cover.svelte";
  import FileList from "./FileList.svelte";
  import ProgressBar from "./ProgressBar.svelte";

  interface Props {
    game: GameView;
    speeds: Speeds;
    run: Run;
    onRemove: (request: RemoveRequest) => void;
    /** The download window setting. */
    schedule: Schedule;
    /** Next opening of the window (`HH:MM` or `Fri 22:00`), or null when it is off. */
    opensAt: string | null;
  }

  let { game, speeds, run, onRemove, schedule, opensAt }: Props = $props();
  /** The switch cannot be turned on while the window is off; a scheduled game can always be turned off. */
  const scheduleLocked = $derived(!schedule.enabled && !game.scheduled);

  const accent = $derived(gameAccent(game));
  const files = $derived(game.files);
  const segments = $derived(barSegments(files));
  const fraction = $derived(gamePercent(files));
  const bytes = $derived(gameBytes(files));
  const primary = $derived(primaryAction(files));
  const waiting = $derived(gameStatus(files) === "WaitingForUser");
  const line = $derived(originLine(game.origin, game.release));
  const lineTip = $derived(originTooltip(game.origin, game.release));
  const filesDone = $derived(files.filter((file) => file.status === "Done").length);

  const PRIMARY_LABEL: Record<PrimaryAction, string> = {
    pause: "PAUSE",
    resume: "RESUME",
    retry: "RETRY",
  };

  /** Runs the game's main action. */
  function runPrimary(action: PrimaryAction): void {
    const target = { game: game.id };
    if (action === "pause") void run(() => api.pause(target));
    else if (action === "resume") void run(() => api.start(target));
    else void run(() => api.retry(target));
  }
</script>

<section class="panel" style="--game: {accent}">
  <div class="hero">
    <div class="cover"><Cover name={game.name} variant="backdrop" /></div>
    <div class="heading">
      <p class="folder" title={game.folder}>{game.folder}</p>
      <p class="origin" title={lineTip}>{line}</p>
      <h1 title={game.name}>{game.name}</h1>
    </div>
  </div>

  {#if files.length === 0}
    <div class="body">
      <p class="note">This game has no files.</p>
      <div class="buttons">
        <button
          type="button"
          title="Shortcut: Delete"
          aria-keyshortcuts="Delete"
          onclick={() => onRemove({ target: { game: game.id }, name: game.name })}
        >
          REMOVE
        </button>
      </div>
    </div>
  {:else}
    <div class="body">
      <dl class="stats">
        <div>
          <dt>speed</dt>
          <dd class="num">{formatSpeed(gameSpeed(files, speeds))}</dd>
        </div>
        <div>
          <dt>time left</dt>
          <dd class="num">{formatDuration(gameSecondsLeft(files, speeds))}</dd>
        </div>
        <div>
          <dt>files done</dt>
          <dd class="num">{filesDone} / {files.length}</dd>
        </div>
        <div>
          <dt>downloaded</dt>
          <dd class="num">
            {formatBytes(bytes.done)} / {bytes.total === null ? DASH : formatBytes(bytes.total)}
          </dd>
        </div>
      </dl>

      <div class="progress">
        <ProgressBar
          {segments}
          {accent}
          size="thick"
          percent={fraction * 100}
          label="{game.name} progress"
        />
        <p class="caption">
          <span class="legend">
            {#each segments as segment (segment.key)}
              <span class="key">
                <span
                  class="swatch"
                  style="background: {segment.key === 'done' ? 'var(--game)' : `var(--st-${segment.key})`}"
                  aria-hidden="true"
                ></span>
                {segment.key}
              </span>
            {/each}
          </span>
          <span class="percent num">{formatPercent(fraction)}</span>
        </p>
      </div>

      {#if waiting}
        <p class="waiting">
          The browser needs a click to get the next file.
        </p>
      {/if}

      <div class="buttons">
        {#if waiting}
          <button type="button" class="amber" onclick={() => void run(() => api.showBrowser())}>
            SHOW BROWSER
          </button>
        {/if}
        {#if primary !== null}
          <button
            type="button"
            class="primary"
            title="Shortcut: Space"
            aria-keyshortcuts="Space"
            onclick={() => runPrimary(primary)}
          >
            {PRIMARY_LABEL[primary]}
          </button>
        {/if}
        <button type="button" onclick={() => void run(() => api.openFolder(game.id))}>
          OPEN FOLDER
        </button>
        <button
          type="button"
          class:scheduled={game.scheduled}
          disabled={scheduleLocked}
          aria-describedby={scheduleLocked ? "schedule-hint" : undefined}
          onclick={() => void run(() => api.setGameScheduled(game.id, !game.scheduled))}
        >
          {game.scheduled ? "SCHEDULED" : "NOT SCHEDULED"}
          <span class="window num">{windowLabel(schedule)}</span>
        </button>
        <button
          type="button"
          title="Shortcut: Delete"
          aria-keyshortcuts="Delete"
          onclick={() => onRemove({ target: { game: game.id }, name: game.name })}
        >
          REMOVE
        </button>
      </div>
      {#if scheduleLocked}
        <p class="hint" id="schedule-hint">Turn on the download window in Settings first</p>
      {/if}
    </div>

    <FileList {files} {speeds} {opensAt} {run} {onRemove} />
  {/if}
</section>

<style>
  .panel {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
  }

  .hero {
    position: relative;
    flex: none;
    padding: var(--sp-5) var(--sp-5) var(--sp-3);
    overflow: hidden;
  }

  .cover {
    position: absolute;
    inset: 0;
  }

  .heading {
    position: relative;
  }

  /* Full text colour: the muted one drops under 4.5:1 over the light cover stripes. */
  .folder,
  .origin {
    margin: 0 0 var(--sp-1);
    overflow: hidden;
    color: var(--text);
    font-size: var(--fs-small);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  h1 {
    display: -webkit-box;
    margin: 0;
    overflow: hidden;
    font-family: var(--font-display);
    font-size: var(--fs-title);
    font-weight: 700;
    line-height: 1;
    text-transform: uppercase;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow-wrap: anywhere;
  }

  .body {
    display: flex;
    flex-direction: column;
    flex: none;
    gap: var(--sp-4);
    padding: 0 var(--sp-5) var(--sp-4);
  }

  .stats {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-2) var(--sp-6);
    margin: 0;
  }

  dt {
    color: var(--text-muted);
    font-size: var(--fs-small);
  }

  dd {
    margin: 0;
    font-family: var(--font-figures);
    font-size: var(--fs-stat);
    font-weight: 600;
    line-height: 1.2;
  }

  .progress {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
  }

  .caption {
    display: flex;
    justify-content: space-between;
    margin: 0;
    color: var(--text-muted);
    font-size: var(--fs-small);
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-3);
  }

  .key {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-1);
  }

  .swatch {
    width: 8px;
    height: 8px;
    border-radius: 50%;
  }

  .note {
    margin: 0;
    color: var(--text-muted);
  }

  .waiting {
    margin: 0;
    color: var(--st-waiting-text);
  }

  .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-2);
  }

  .buttons button {
    padding: var(--sp-2) var(--sp-4);
    border: 1px solid var(--rule-strong);
    border-radius: var(--radius);
    color: var(--text-muted);
    font-family: var(--font-display);
    font-weight: 600;
    letter-spacing: 0.06em;
    transition:
      color var(--dur-fast) linear,
      border-color var(--dur-fast) linear,
      background-color var(--dur-fast) linear;
  }

  .buttons button:hover {
    color: var(--text);
    border-color: var(--text-faint);
  }

  /* The game's main action, filled in the game colour with dark text (spec). */
  .buttons .primary,
  .buttons .primary:hover {
    border-color: var(--game);
    background: var(--game);
    color: var(--bg);
  }

  .buttons .primary:hover {
    background: color-mix(in oklab, var(--game) 82%, var(--text));
  }

  .buttons .amber,
  .buttons .amber:hover {
    border-color: var(--st-waiting);
    color: var(--st-waiting-text);
  }

  .buttons .amber:hover {
    background: color-mix(in srgb, var(--st-waiting) 14%, transparent);
  }

  /* Scheduled: orchid outline, the same way the amber button marks "waiting for you". */
  .buttons .scheduled,
  .buttons .scheduled:hover {
    border-color: var(--st-scheduled);
    color: var(--st-scheduled-text);
  }

  .buttons button:disabled {
    border-color: var(--rule-strong);
    color: var(--text-faint);
    cursor: not-allowed;
  }

  .window {
    margin-left: var(--sp-2);
    font-family: var(--font-figures);
    font-weight: 500;
    letter-spacing: 0;
  }

  .hint {
    align-self: center;
    margin: 0;
    color: var(--text-muted);
    font-size: var(--fs-small);
  }
</style>
