<!-- One real file of several pieces: chevron button that folds its pieces in
     and out, name, kind and piece count, one bar over all pieces and the
     combined status. The status shows a failed piece even while collapsed.
     In select mode the box ticks or clears every piece. -->
<script lang="ts">
  import type { FileGroupView, FileView } from "../api";
  import { indeterminate } from "../checks";
  import { staggerDelayMs } from "../motion";
  import { gameStatusKey, groupPercent, groupStatus, groupStatusText } from "../status";
  import FileName from "./FileName.svelte";
  import ProgressBar from "./ProgressBar.svelte";

  interface Props {
    group: FileGroupView;
    /** The group's pieces, in piece order. */
    files: FileView[];
    /** Position in the list; sets the entry delay. */
    index: number;
    /** The pieces' summed speed in bytes per second. */
    speed: number;
    /** Opening time of the download window (`HH:MM`), or null when it is off. */
    opensAt: string | null;
    expanded: boolean;
    onToggle: () => void;
    /** Whether select mode is on: the box shows. */
    selecting: boolean;
    /** How many of the pieces are ticked. */
    checked: "none" | "some" | "all";
    /** The box was clicked: tick all the pieces, or clear them. */
    onCheck: (on: boolean) => void;
  }

  let { group, files, index, speed, opensAt, expanded, onToggle, selecting, checked, onCheck }: Props = $props();

  const status = $derived(groupStatus(files));
  const key = $derived(gameStatusKey(status));
  const percent = $derived(groupPercent(files));
  /** The bar fills by bytes; with an unknown total it falls back to the share of finished pieces. */
  const fill = $derived(
    percent ?? (files.filter((file) => file.status === "Done").length / files.length) * 100,
  );
  const segments = $derived(fill > 0 ? [{ key, fraction: fill / 100, minMark: false }] : []);
  const kindWord = $derived(group.kind === "other" ? null : group.kind);
</script>

<li
  class="row fade-up"
  class:failed={key === "failed"}
  class:waiting={key === "waiting"}
  class:checked={selecting && checked !== "none"}
  style="--status: var(--st-{key}); --status-text: var(--st-{key}-text); --delay: {staggerDelayMs(index)}ms"
>
  {#if selecting}
    <input
      type="checkbox"
      class="check"
      checked={checked === "all"}
      use:indeterminate={checked === "some"}
      aria-label="Select all {files.length} parts of {group.name}"
      onchange={(event) => onCheck(event.currentTarget.checked)}
    />
  {/if}
  <span class="dot" aria-hidden="true"></span>
  <button type="button" class="toggle" aria-expanded={expanded} onclick={onToggle}>
    <span class="chevron" aria-hidden="true"></span>
    <span class="name">
      <FileName name={group.name} />
      <span class="meta">{kindWord === null ? "" : `${kindWord} · `}{files.length} parts</span>
    </span>
  </button>
  <div class="bar">
    <ProgressBar {segments} accent="var(--status)" size="thin" percent={fill} label={group.name} />
  </div>
  <span class="status num">{groupStatusText(files, speed, opensAt)}</span>
</li>

<style>
  /* The same columns as FileRow, so group rows and file rows line up. */
  .row {
    position: relative;
    display: grid;
    grid-template-columns: 16px 8px minmax(0, 1fr) 264px minmax(0, 232px);
    align-items: center;
    column-gap: var(--sp-3);
    padding: var(--sp-2) var(--sp-5) var(--sp-2) calc(var(--sp-5) - 2px);
    border-top: 1px solid var(--rule);
    border-left: 2px solid var(--status);
    font-size: var(--fs-body);
  }

  .row:hover,
  .row:focus-within,
  .row.checked {
    background: var(--bg-selected);
  }

  .check {
    grid-column: 1;
    cursor: pointer;
    accent-color: var(--text);
  }

  .dot {
    grid-column: 2;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--status);
  }

  /* The whole name area is the button, so the target is large and Enter/Space work natively. */
  .toggle {
    grid-column: 3;
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    min-width: 0;
    padding: var(--sp-1) 0;
    color: var(--text);
    text-align: left;
  }

  .chevron {
    flex: none;
    width: 6px;
    height: 6px;
    border-right: 1.5px solid var(--text-muted);
    border-bottom: 1.5px solid var(--text-muted);
    transform: rotate(-45deg);
    transition: transform var(--dur-fast) var(--ease-out);
  }

  .toggle[aria-expanded="true"] .chevron {
    transform: rotate(45deg);
  }

  .name {
    min-width: 0;
  }

  .meta {
    display: block;
    color: var(--text-faint);
    font-size: var(--fs-small);
  }

  .bar {
    grid-column: 4;
  }

  .status {
    grid-column: 5;
    overflow: hidden;
    color: var(--status-text);
    font-size: var(--fs-small);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  @container files (max-width: 760px) {
    .row {
      grid-template-columns: 16px 8px minmax(0, 1fr) 96px minmax(0, 232px);
    }
  }
</style>
