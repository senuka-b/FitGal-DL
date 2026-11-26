<!-- The selected game: folder, title over the faded cover, stats, the big
     progress bar, game buttons, and the list of its files. -->
<script lang="ts">
  import { onDestroy } from "svelte";
  import * as api from "../api";
  import type { DeleteMode, GameId, GameView, Schedule } from "../api";
  import { gameAccent } from "../color";
  import { DASH, formatBytes, formatDuration, formatPercent, formatSpeed } from "../format";
  import {
    barSegments,
    gameBytes,
    gameExtraction,
    gamePercent,
    gameSecondsLeft,
    gameSpeed,
    gameStatus,
    hasArchive,
    primaryAction,
  } from "../status";
  import type { BarSegment, ExtractAction, PrimaryAction, Speeds } from "../status";
  import { completionStage, gameCompleted, prefersReducedMotion } from "../motion";
  import { linksText } from "../checks";
  import { originLine, originTooltip } from "../origin";
  import { windowLabel } from "../window";
  import { filesOf } from "../ui";
  import type { RemoveRequest, Run } from "../ui";
  import InstallPanel from "./InstallPanel.svelte";
  import Cover from "./Cover.svelte";
  import FileList from "./FileList.svelte";
  import PasswordDialog from "./PasswordDialog.svelte";
  import { coverCache } from "../library.svelte";
  import ProgressBar from "./ProgressBar.svelte";

  interface Props {
    game: GameView;
    speeds: Speeds;
    run: Run;
    onRemove: (request: RemoveRequest) => void;
    /** Opens the add dialog for this game. */
    onAddLinks: (game: { id: GameId; name: string }) => void;
    /** The download window setting. */
    schedule: Schedule;
    /** Next opening of the window (`HH:MM` or `Fri 22:00`), or null when it is off. */
    opensAt: string | null;
  }

  let { game, speeds, run, onRemove, onAddLinks, schedule, opensAt }: Props = $props();
  const COPIED_MS = 1500;
  /** The switch cannot be turned on while the window is off; a scheduled game can always be turned off. */
  const scheduleLocked = $derived(!schedule.enabled && !game.scheduled);

  const accent = $derived(gameAccent(game));
  const files = $derived(game.files);
  const extraction = $derived(gameExtraction(game));
  /** While extracting, the bar shows the extraction percent in its own colour instead of the download. */
  const segments = $derived<BarSegment[]>(
    extraction?.percent != null
      ? [{ key: "extracting", fraction: extraction.percent / 100, minMark: false }]
      : barSegments(files),
  );
  const fraction = $derived(extraction?.percent != null ? extraction.percent / 100 : gamePercent(files));
  const failureMessage = $derived(game.extraction.state === "failed" ? game.extraction.message : null);
  /** The delete switch only matters while there is something to delete. */
  const showDeleteSwitch = $derived(
    hasArchive(files) && !(game.extraction.state === "done" && game.extraction.archives_removed),
  );
  let passwordOpen = $state(false);
  // The dialog only makes sense while the backend asks for a password.
  $effect(() => {
    if (extraction?.action !== "password") passwordOpen = false;
  });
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

  /** True for 1.5 s after the links were copied. */
  let copied = $state(false);
  let copiedTimer: ReturnType<typeof setTimeout> | undefined;
  onDestroy(() => clearTimeout(copiedTimer));

  /** Copies every file's link, one per line, and shows COPIED briefly. */
  async function copyAll(): Promise<void> {
    if (!(await run(() => api.copyText(linksText(files))))) return;
    copied = true;
    clearTimeout(copiedTimer);
    copiedTimer = setTimeout(() => (copied = false), COPIED_MS);
  }

  const EXTRACT_LABEL: Record<ExtractAction, string> = {
    extract: "EXTRACT",
    cancel: "CANCEL EXTRACTING",
    retry: "RETRY EXTRACT",
    password: "ENTER PASSWORD",
  };

  const DELETE_MODES: { mode: DeleteMode; label: string }[] = [
    { mode: "after_all", label: "After all extraction" },
    { mode: "after_each_set", label: "After each archive set" },
  ];

  /** Runs the game's extraction button; a password request opens the dialog first. */
  function runExtract(action: ExtractAction): void {
    if (action === "password") passwordOpen = true;
    else if (action === "cancel") void run(() => api.cancelExtract(game.id));
    else void run(() => api.extract(game.id, null));
  }

  // The panel is keyed by game id in App, so this component sees one game for
  // its whole life; `null` until the first render means no flash on load or switch.
  let flashing = $state(false);
  let previousStage: number | null = null;
  $effect(() => {
    const next = completionStage(game);
    if (gameCompleted(previousStage, next) && !prefersReducedMotion()) flashing = true;
    previousStage = next;
  });

  /** Clears the flash class once its animation has played. */
  function endFlash(event: AnimationEvent): void {
    if (event.animationName === "flash") flashing = false;
  }
</script>

<section class="panel" style="--game: {accent}">
  <div class="hero" class:flash={flashing} style="--flash: var(--game)" onanimationend={endFlash}>
    <div class="cover"><Cover name={game.name} variant="backdrop" src={coverCache[game.id]} /></div>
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

      {#if extraction && extraction.word !== "done"}
        <div class="extraction" style="--status: var(--st-{extraction.key})">
          <p class="state" style="color: var(--st-{extraction.key}-text)">{extraction.word}</p>
          {#if failureMessage}
            <p class="hint failure" title={failureMessage}>{failureMessage}</p>
          {/if}
        </div>
      {/if}

      <InstallPanel {game} {run} />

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
        {#if extraction?.action}
          {@const action = extraction.action}
          <button type="button" class:primary={action !== "cancel"} onclick={() => runExtract(action)}>
            {EXTRACT_LABEL[action]}
          </button>
        {/if}
        <button type="button" onclick={() => void run(() => api.openFolder(game.id))}>
          OPEN FOLDER
        </button>
        <button type="button" onclick={() => onAddLinks({ id: game.id, name: game.name })}>
          ADD LINKS
        </button>
        <button type="button" onclick={() => void copyAll()}>
          {copied ? "COPIED" : "COPY ALL LINKS"}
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
        {#if showDeleteSwitch}
          <button
            type="button"
            class:armed={game.delete_archives}
            aria-pressed={game.delete_archives}
            aria-describedby="delete-archives-hint"
            onclick={() => void run(() => api.setGameDeleteArchives(game.id, !game.delete_archives))}
          >
            DELETE ARCHIVES AFTER EXTRACTING
            <span class="window num">{game.delete_archives ? "ON" : "OFF"}</span>
          </button>
        {/if}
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
      {#if showDeleteSwitch}
        <p class="hint" id="delete-archives-hint">
          Permanently deletes the archive files once extraction succeeds.
        </p>
      {/if}
      {#if showDeleteSwitch && game.delete_archives}
        <fieldset class="delete-mode">
          <legend>Delete archives</legend>
          {#each DELETE_MODES as option (option.mode)}
            <label>
              <input
                type="radio"
                name="delete-mode-{game.id}"
                value={option.mode}
                checked={game.delete_mode === option.mode}
                onchange={() => void run(() => api.setGameDeleteMode(game.id, option.mode))}
              />
              {option.label}
            </label>
          {/each}
          <p class="hint">
            After each archive set frees space sooner, but an earlier set stays deleted if a later one fails.
          </p>
        </fieldset>
      {/if}
    </div>

    <FileList
      {files}
      {speeds}
      {opensAt}
      {run}
      onRemove={(request) =>
        onRemove(
          filesOf(request.target) !== null
            ? { ...request, game: { id: game.id, name: game.name, fileCount: () => files.length } }
            : request,
        )}
    />
    <PasswordDialog open={passwordOpen} {game} {run} onClose={() => (passwordOpen = false)} />
  {/if}
</section>

<style>
  /* Frame in the faint game colour with a 2px game-colour line on top. */
  .panel {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    margin: var(--sp-3) var(--sp-4) var(--sp-4);
    border: 1px solid var(--game-faint);
    border-top: 2px solid var(--game);
    animation: panel-in var(--dur-slow) var(--ease-out);
  }

  .hero {
    position: relative;
    flex: none;
    padding: var(--sp-5) var(--sp-5) var(--sp-3);
    overflow: hidden;
  }

  /* Completion flash over the hero: a game-colour wash and left edge, fading out once. */
  .hero.flash::after {
    content: "";
    position: absolute;
    inset: 0;
    pointer-events: none;
    animation: flash var(--dur-slow) var(--ease-out);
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
    border: 1px solid var(--game-edge);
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
    border-color: var(--game);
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

  /* Switch on: a full-strength outline, neutral because status colours mark state, not options. */
  .buttons .armed,
  .buttons .armed:hover {
    border-color: var(--text);
    color: var(--text);
  }

  .delete-mode {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--sp-2) var(--sp-4);
    margin: 0;
    padding: 0;
    border: 0;
  }

  .delete-mode legend {
    padding: 0;
    margin-bottom: var(--sp-1);
    color: var(--text-muted);
    font-size: var(--fs-small);
  }

  .delete-mode label {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-2);
  }

  .extraction {
    display: flex;
    flex-direction: column;
    gap: var(--sp-1);
    padding-left: var(--sp-3);
    border-left: 2px solid var(--status);
  }

  .state {
    margin: 0;
  }

  .failure {
    align-self: flex-start;
    display: -webkit-box;
    overflow: hidden;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow-wrap: anywhere;
  }
</style>
