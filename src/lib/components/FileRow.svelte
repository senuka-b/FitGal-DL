<!-- One file in the list: status dot, name, thin bar, status text and the
     actions that fit its state. Actions are always in the DOM (so Tab reaches
     them) but only drawn on hover or keyboard focus, on top of the bar. -->
<script lang="ts">
  import * as api from "../api";
  import type { FileStatus, FileView } from "../api";
  import { becameDone, prefersReducedMotion, staggerDelayMs } from "../motion";
  import { fileActions, fileStatusKey, fileStatusText } from "../status";
  import type { FileAction } from "../status";
  import type { RemoveRequest, Run } from "../ui";
  import FileName from "./FileName.svelte";
  import ProgressBar from "./ProgressBar.svelte";

  interface Props {
    file: FileView;
    /** Position in the list; sets the entry delay. */
    index: number;
    /** Current speed in bytes per second, or null when unknown. */
    speed: number | null;
    /** Opening time of the download window (`HH:MM`), or null when it is off. */
    opensAt: string | null;
    run: Run;
    onRemove: (request: RemoveRequest) => void;
  }

  let { file, index, speed, opensAt, run, onRemove }: Props = $props();

  // The status this row last saw; null until the first render, so a row that
  // mounts already done (first render, snapshot load, game switch) never flashes.
  let flashing = $state(false);
  let previous: FileStatus | null = null;
  $effect(() => {
    const next = file.status;
    if (becameDone(previous, next) && !prefersReducedMotion()) flashing = true;
    previous = next;
  });

  /** Clears the flash class once its animation has played. */
  function endFlash(event: AnimationEvent): void {
    if (event.animationName === "flash") flashing = false;
  }

  const key = $derived(fileStatusKey(file.status));
  const percent = $derived(
    file.status === "Done"
      ? 100
      : file.bytes_total !== null && file.bytes_total > 0
        ? Math.min(100, (file.bytes_done / file.bytes_total) * 100)
        : 0,
  );
  /** The thin bar is one segment in the status colour; a done file fills it. */
  const segments = $derived(
    percent > 0 ? [{ key, fraction: percent / 100, minMark: false }] : [],
  );

  const LABELS: Record<FileAction, string> = {
    start: "START",
    pause: "PAUSE",
    retry: "RETRY",
    redownload: "REDOWNLOAD",
    remove: "REMOVE",
    copyError: "COPY ERROR",
  };

  /** Does what the button says for this file. */
  function perform(action: FileAction): void {
    const target = { file: file.id };
    switch (action) {
      case "start":
        void run(() => api.start(target));
        break;
      case "pause":
        void run(() => api.pause(target));
        break;
      case "retry":
        void run(() => api.retry(target));
        break;
      case "redownload":
        void run(() => api.redownload(target));
        break;
      case "remove":
        onRemove({ target, name: file.filename });
        break;
      case "copyError":
        // Only offered when `last_error` is set.
        void run(() => api.copyText(file.last_error ?? ""));
        break;
    }
  }
</script>

<li
  class="row fade-up"
  class:failed={key === "failed"}
  class:waiting={key === "waiting"}
  class:flash={flashing}
  style="--status: var(--st-{key}); --status-text: var(--st-{key}-text); --delay: {staggerDelayMs(index)}ms; --flash: var(--st-done)"
  onanimationend={endFlash}
>
  <span class="dot" aria-hidden="true"></span>
  <span class="name" id="file-{file.id}"><FileName name={file.filename} /></span>
  <div class="bar">
    <ProgressBar {segments} accent="var(--status)" size="thin" {percent} label={file.filename} />
  </div>
  <span class="status num">{fileStatusText(file, speed, opensAt)}</span>
  <span class="actions">
    {#each fileActions(file) as action (action)}
      <button type="button" aria-describedby="file-{file.id}" onclick={() => perform(action)}>
        {LABELS[action]}
      </button>
    {/each}
  </span>
</li>

<style>
  /* No column is kept for the actions: when shown they cover the bar's cell. */
  .row {
    position: relative;
    display: grid;
    grid-template-columns: 8px minmax(0, 1fr) 264px minmax(0, 232px);
    align-items: center;
    column-gap: var(--sp-3);
    padding: var(--sp-2) var(--sp-5) var(--sp-2) calc(var(--sp-5) - 2px);
    border-top: 1px solid var(--rule);
    border-left: 2px solid var(--status);
    font-size: var(--fs-body);
  }

  /* Completion flash: an overlay in the done green that fades out once. */
  .row.flash::after {
    content: "";
    position: absolute;
    inset: 0;
    pointer-events: none;
    animation: flash var(--dur-slow) var(--ease-out);
  }

  /* Hover and keyboard focus add a faint game-colour outline; failed (red) and waiting (amber) rows never get a game-colour edge. */
  .row:not(.failed, .waiting):hover,
  .row:not(.failed, .waiting):focus-within {
    outline: 1px solid var(--game-faint);
    outline-offset: -1px;
  }

  .row:hover,
  .row:focus-within {
    background: var(--bg-selected);
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--status);
  }

  .name {
    min-width: 0;
  }

  .bar,
  .actions {
    grid-row: 1;
    grid-column: 3;
  }

  .status {
    grid-row: 1;
    grid-column: 4;
    overflow: hidden;
    color: var(--status-text);
    font-size: var(--fs-small);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .actions {
    position: relative;
    z-index: 1;
    display: flex;
    align-self: stretch;
    align-items: center;
    justify-content: flex-end;
    gap: var(--sp-3);
    background: var(--bg-selected);
    opacity: 0;
    transition: opacity var(--dur-fast) linear;
  }

  .row:hover .actions,
  .row:focus-within .actions {
    opacity: 1;
  }

  .actions button {
    color: var(--text-muted);
    font-family: var(--font-display);
    font-size: var(--fs-small);
    font-weight: 600;
    letter-spacing: 0.06em;
    white-space: nowrap;
  }

  .actions button:hover {
    color: var(--text);
  }

  /* Narrow panel: a short bar, and the shown actions cover the bar and the status. */
  @container files (max-width: 760px) {
    .row {
      grid-template-columns: 8px minmax(0, 1fr) 96px minmax(0, 232px);
    }

    .actions {
      grid-column: 3 / 5;
    }
  }
</style>
