<!-- The selected game: folder, title over the faded cover, stats, the big
     progress bar, game buttons, and the list of its files. -->
<script lang="ts">
  import { onDestroy } from "svelte";
  import { tooltip } from "../tooltip";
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
    primaryAction,
    showDeleteSwitch,
  } from "../status";
  import type { BarSegment, ExtractAction, PrimaryAction, Speeds } from "../status";
  import { completionStage, gameCompleted, prefersReducedMotion } from "../motion";
  import { linksText } from "../checks";
  import { menuRequest } from "../menuRequest.svelte";
  import { originLine, originTooltip } from "../origin";
  import { gameFolder, isLocal } from "../library";
  import { windowLabel } from "../window";
  import { filesOf } from "../ui";
  import type { RemoveRequest, Run } from "../ui";
  import { canMoveFolder, movePercent } from "../move";
  import InstallPanel from "./InstallPanel.svelte";
  import Cover from "./Cover.svelte";
  import FileList from "./FileList.svelte";
  import PasswordDialog from "./PasswordDialog.svelte";
  import { coverCache, coverLoading, libraryStore } from "../library.svelte";
  import ProgressBar from "./ProgressBar.svelte";

  interface Props {
    game: GameView;
    speeds: Speeds;
    run: Run;
    onRemove: (request: RemoveRequest) => void;
    /** Asks to move the game's folder: App picks the folder and opens the dialog. */
    onMove: () => void;
    /** Opens the add dialog for this game. */
    onAddLinks: (game: { id: GameId; name: string }) => void;
    /** Opens the file checklist of this game. */
    onEditFiles: (id: GameId) => void;
    /** The download window setting. */
    schedule: Schedule;
    /** Next opening of the window (`HH:MM` or `Fri 22:00`), or null when it is off. */
    opensAt: string | null;
  }

  let { game, speeds, run, onRemove, onMove, onAddLinks, onEditFiles, schedule, opensAt }: Props = $props();
  const canMove = $derived(canMoveFolder(game, libraryStore.views[game.id]));
  const COPIED_MS = 1500;
  /** The switch cannot be turned on while the window is off; a scheduled game can always be turned off. */
  const scheduleLocked = $derived(!schedule.enabled && !game.scheduled);

  const accent = $derived(gameAccent(game));
  const shownFolder = $derived(gameFolder(game, libraryStore.views[game.id]));
  const files = $derived(game.files);
  const extraction = $derived(gameExtraction(game));
  /** While a folder moves, the bar shows the move in its own colour too. */
  const movingPercent = $derived(game.moving ? movePercent(game.moving.bytes_done, game.moving.bytes_total) : null);
  /** While extracting, the bar shows the extraction percent in its own colour instead of the download. */
  const segments = $derived<BarSegment[]>(
    movingPercent !== null
      ? [{ key: "extracting", fraction: movingPercent / 100, minMark: false }]
      : extraction?.percent != null
        ? [{ key: "extracting", fraction: extraction.percent / 100, minMark: false }]
        : barSegments(files),
  );
  const fraction = $derived(
    movingPercent !== null ? movingPercent / 100 : extraction?.percent != null ? extraction.percent / 100 : gamePercent(files),
  );
  const failureMessage = $derived(game.extraction.state === "failed" ? game.extraction.message : null);
  /** The delete switch only matters while there is something to delete. */
  const deleteSwitch = $derived(showDeleteSwitch(game));
  let passwordOpen = $state(false);
  // The dialog only makes sense while the backend asks for a password.
  $effect(() => {
    if (extraction?.action !== "password") passwordOpen = false;
  });
  // The right-click menu's Enter password asks for the same dialog.
  $effect(() => {
    if (menuRequest.password !== game.id) return;
    menuRequest.password = null;
    if (extraction?.action === "password") passwordOpen = true;
  });
  const bytes = $derived(gameBytes(files));
  const primary = $derived(primaryAction(files));
  /** True while the folder moves: remove, resume and retry would write to it, so they wait (pause stays). */
  const moving = $derived(game.moving !== null);
  const primaryBlocked = $derived(moving && primary !== null && primary !== "pause");
  /** Why the move button is off; while the folder moves, also what the held-back buttons say. */
  const blockedReason = $derived(canMove.ok ? "" : canMove.reason);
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
  <div
    class="hero"
    class:flash={flashing}
    style="--flash: var(--game)"
    data-menu="game-page"
    data-menu-id={game.id}
    onanimationend={endFlash}
  >
    <div class="cover"><Cover name={game.name} variant="backdrop" src={coverCache[game.id]} loading={coverLoading(game.id)} /></div>
    <div class="heading">
      <p class="folder" title={shownFolder}>{shownFolder}</p>
      <p class="origin" title={lineTip}>{line}</p>
      <h1 title={game.name}>{game.name}</h1>
    </div>
  </div>

  {#if isLocal(game)}
    <!-- Added from disk: no files, so only the library panel; its Play, folder and cover buttons are the page. -->
    <div class="body">
      <InstallPanel {game} {run} />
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
  {:else if files.length === 0}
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

      {#if game.moving}
        <div class="moving">
          <p class="state" style="color: {accent}">
            {movingPercent === null ? "Moving…" : `Moving ${movingPercent}%`}
          </p>
          <p class="hint" title={game.moving.to}>to {game.moving.to}</p>
          <button type="button" class="reopen" onclick={onMove}>Show progress</button>
        </div>
      {/if}

      <InstallPanel {game} {run} />

      {#if waiting}
        <p class="waiting">
          The browser needs a click to get the next file.
        </p>
      {/if}

      <div class="actions">
        <div class="group">
          {#if waiting}
            <button type="button" class="amber" onclick={() => void run(() => api.showBrowser())}>
              SHOW BROWSER
            </button>
          {/if}
          {#if primary !== null}
            <button
              type="button"
              class="primary"
              title={primaryBlocked ? blockedReason : "Shortcut: Space"}
              aria-keyshortcuts="Space"
              aria-describedby={primaryBlocked ? "move-hint" : undefined}
              disabled={primaryBlocked}
              onclick={() => runPrimary(primary)}
            >
              <svg class="icon" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true" focusable="false">
                {#if primary === "pause"}
                  <path d="M4 2h3v12H4zM9 2h3v12H9z" />
                {:else if primary === "resume"}
                  <path d="M4 2l10 6-10 6z" />
                {:else}
                  <path
                    d="M8 2a6 6 0 1 0 6 6h-2a4 4 0 1 1-1.2-2.8L9 7h5V2l-1.8 1.8A6 6 0 0 0 8 2z"
                  />
                {/if}
              </svg>
              {PRIMARY_LABEL[primary]}
            </button>
          {/if}
          {#if extraction?.action}
            {@const action = extraction.action}
            <button type="button" class:primary={action !== "cancel"} onclick={() => runExtract(action)}>
              {EXTRACT_LABEL[action]}
            </button>
          {/if}
        </div>
        <span class="divider" aria-hidden="true"></span>
        <div class="group">
          <button type="button" onclick={() => void run(() => api.openFolder(game.id))}>
            <svg class="icon" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true" focusable="false">
              <path d="M1.75 3.75h4l1.5 1.5h7v7.5h-12.5z" />
            </svg>
            OPEN FOLDER
          </button>
          <button
            type="button"
            disabled={!canMove.ok}
            title={canMove.ok ? undefined : canMove.reason}
            aria-describedby={canMove.ok ? undefined : "move-hint"}
            onclick={onMove}
          >
            <svg class="icon" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true" focusable="false">
              <path d="M1.75 3.75h4l1.5 1.5h7v7.5h-12.5zM7 9.25h4M9.5 7.5l1.75 1.75L9.5 11" />
            </svg>
            MOVE FOLDER
          </button>
          <button type="button" onclick={() => onAddLinks({ id: game.id, name: game.name })}>
            <svg class="icon" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true" focusable="false">
              <path d="M8 2.5v11M2.5 8h11" />
            </svg>
            ADD LINKS
          </button>
          {#if game.origin?.kind !== "local"}
            <button
              type="button"
              disabled={moving}
              title={moving ? blockedReason : undefined}
              aria-describedby={moving ? "move-hint" : undefined}
              onclick={() => onEditFiles(game.id)}
            >
              <svg class="icon" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true" focusable="false">
                <path d="M2.5 3.5h2M6.5 3.5h7M2.5 8h2M6.5 8h7M2.5 12.5h2M6.5 12.5h7" />
              </svg>
              CHOOSE FILES
            </button>
          {/if}
          <button type="button" onclick={() => void copyAll()}>
            <svg class="icon" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true" focusable="false">
              <path d="M5.5 5.5h8v8h-8zM10.5 5.5v-3h-8v8h3" />
            </svg>
            {copied ? "COPIED" : "COPY ALL LINKS"}
          </button>
        </div>
        <div class="group remove-group">
          <button
            type="button"
            class="remove"
            title={moving ? blockedReason : "Shortcut: Delete"}
            aria-keyshortcuts="Delete"
            aria-describedby={moving ? "move-hint" : undefined}
            disabled={moving}
            onclick={() => onRemove({ target: { game: game.id }, name: game.name })}
          >
            <svg class="icon" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true" focusable="false">
              <path d="M2.5 4h11M6 4V2.5h4V4M4 4l.7 9.5h6.6L12 4M6.75 6.5v5M9.25 6.5v5" />
            </svg>
            REMOVE
          </button>
        </div>
      </div>
      {#if !canMove.ok}
        <!-- The reason stays visible (a disabled button takes no focus or hover); while moving the layer above says it already. -->
        <p class="hint" class:sr-only={game.moving !== null} id="move-hint">{canMove.reason}</p>
      {/if}
      <div class="settings">
        <button
          type="button"
          class="switch"
          role="switch"
          aria-checked={game.scheduled}
          disabled={scheduleLocked}
          aria-describedby={scheduleLocked ? "schedule-hint" : undefined}
          onclick={() => void run(() => api.setGameScheduled(game.id, !game.scheduled))}
        >
          <span class="track" aria-hidden="true"></span>
          Only download in the schedule window
          <span class="window num">{windowLabel(schedule)}</span>
        </button>
        {#if deleteSwitch}
          <button
            type="button"
            class="switch"
            role="switch"
            aria-checked={game.delete_archives}
            use:tooltip={"Permanently deletes the archive files once extraction succeeds."}
            onclick={() => void run(() => api.setGameDeleteArchives(game.id, !game.delete_archives))}
          >
            <span class="track" aria-hidden="true"></span>
            Delete archives after extracting
          </button>
          {#if game.delete_archives}
            <select
              class="mode"
              aria-label="When to delete archives"
              use:tooltip={"After each archive set frees space sooner, but an earlier set stays deleted if a later one fails."}
              value={game.delete_mode}
              onchange={(event) =>
                void run(() => api.setGameDeleteMode(game.id, event.currentTarget.value as DeleteMode))}
            >
              {#each DELETE_MODES as option (option.mode)}
                <option value={option.mode}>{option.label}</option>
              {/each}
            </select>
          {/if}
        {/if}
      </div>
      {#if scheduleLocked}
        <p class="hint" id="schedule-hint">Turn on the download window in Settings first</p>
      {/if}
    </div>

    <FileList
      gameId={game.id}
      groups={game.file_groups}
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

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--sp-3);
  }

  .group {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--sp-2);
  }

  .divider {
    align-self: stretch;
    width: 1px;
    background: var(--rule-strong);
  }

  .remove-group {
    margin-left: auto;
  }

  .actions button {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-2);
    min-height: 32px;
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

  .actions button:hover {
    color: var(--text);
    border-color: var(--game);
  }

  .actions .primary,
  .actions .primary:hover {
    min-height: 40px;
    border-color: var(--game);
    background: var(--game);
    color: var(--bg);
  }

  .actions .primary:hover {
    background: color-mix(in oklab, var(--game) 82%, var(--text));
  }

  .actions .amber,
  .actions .amber:hover {
    border-color: var(--st-waiting);
    color: var(--st-waiting-text);
  }

  .actions .amber:hover {
    background: color-mix(in srgb, var(--st-waiting) 14%, transparent);
  }

  /* Same danger style as the remove dialog's confirm button. */
  .actions .remove {
    border-color: var(--rule-strong);
  }

  .actions .remove:hover,
  .actions .remove:focus-visible {
    border-color: var(--st-failed);
    color: var(--st-failed-text);
  }

  .icon {
    flex: none;
    width: 14px;
    height: 14px;
  }

  .hint {
    align-self: center;
    margin: 0;
    color: var(--text-muted);
    font-size: var(--fs-small);
  }

  .settings {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--sp-2) var(--sp-5);
    padding-top: var(--sp-3);
    border-top: 1px solid var(--rule-strong);
  }

  .switch {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-2);
    min-height: 32px;
    color: var(--text);
  }

  .switch:disabled {
    color: var(--text-faint);
    cursor: not-allowed;
  }

  .track {
    position: relative;
    flex: none;
    width: 30px;
    height: 16px;
    border: 1px solid var(--game-edge);
    border-radius: 8px;
    transition: background-color var(--dur-fast) linear;
  }

  .track::after {
    content: "";
    position: absolute;
    top: 2px;
    left: 2px;
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: var(--text-muted);
    transition:
      transform var(--dur-fast) linear,
      background-color var(--dur-fast) linear;
  }

  .switch[aria-checked="true"] .track {
    border-color: var(--game);
    background: var(--game);
  }

  .switch[aria-checked="true"] .track::after {
    background: var(--bg);
    transform: translateX(14px);
  }

  .switch:disabled .track {
    border-color: var(--rule-strong);
  }

  .window {
    color: var(--text-muted);
    font-family: var(--font-figures);
  }

  .mode {
    min-height: 32px;
    padding: 0 var(--sp-2);
    border: 1px solid var(--game-edge);
    border-radius: var(--radius);
    background: var(--bg);
    color: var(--text);
  }

  @media (prefers-reduced-motion: reduce) {
    .actions button,
    .track,
    .track::after {
      transition: none;
    }
  }

  .reopen {
    align-self: flex-start;
    padding: 0;
    color: var(--text);
    font-size: var(--fs-small);
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .moving {
    display: flex;
    flex-direction: column;
    gap: var(--sp-1);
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

  .actions button:disabled,
  .actions button:disabled:hover {
    border-color: var(--rule-strong);
    color: var(--text-faint);
  }
</style>
