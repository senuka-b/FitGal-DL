<!-- One file in the list: status dot, name, thin bar, status text and the
     actions that fit its state. Actions are always in the DOM (so Tab reaches
     them) but only drawn on hover or keyboard focus. -->
<script lang="ts">
  import * as api from "../api";
  import type { FileView } from "../api";
  import { fileActions, fileStatusKey, fileStatusText } from "../status";
  import type { FileAction } from "../status";
  import type { RemoveRequest, Run } from "../ui";
  import ProgressBar from "./ProgressBar.svelte";

  interface Props {
    file: FileView;
    /** Current speed in bytes per second, or null when unknown. */
    speed: number | null;
    run: Run;
    onRemove: (request: RemoveRequest) => void;
  }

  let { file, speed, run, onRemove }: Props = $props();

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

<li class="row" style="--status: var(--st-{key}); --status-text: var(--st-{key}-text)">
  <span class="dot" aria-hidden="true"></span>
  <span class="name" title={file.filename}>{file.filename}</span>
  <div class="bar">
    <ProgressBar {segments} accent="var(--status)" size="thin" {percent} label={file.filename} />
  </div>
  <span class="status num">{fileStatusText(file, speed)}</span>
  <span class="actions">
    {#each fileActions(file) as action (action)}
      <button type="button" onclick={() => perform(action)}>{LABELS[action]}</button>
    {/each}
  </span>
</li>

<style>
  .row {
    display: grid;
    grid-template-columns: 8px minmax(0, 1fr) 120px minmax(150px, auto) auto;
    align-items: center;
    column-gap: var(--sp-3);
    padding: var(--sp-2) var(--sp-5);
    border-top: 1px solid var(--rule);
    font-size: var(--fs-body);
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
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .status {
    color: var(--status-text);
    font-size: var(--fs-small);
    white-space: nowrap;
  }

  .actions {
    display: flex;
    gap: var(--sp-3);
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
</style>
