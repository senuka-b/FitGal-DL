<!-- The files of one game: a header with the select-all box and the coloured
     count summary, then one row per file. While rows are checked the summary
     gives way to the selection bar. The list scrolls inside the panel. -->
<script lang="ts">
  import * as api from "../api";
  import type { FileView } from "../api";
  import { allState, fileBulk, prune, rangeTo, setAll, toggle } from "../checks";
  import type { FileBulkAction } from "../checks";
  import { countSummary } from "../status";
  import type { Speeds } from "../status";
  import type { RemoveRequest, Run } from "../ui";
  import FileRow from "./FileRow.svelte";

  interface Props {
    files: FileView[];
    speeds: Speeds;
    /** Opening time of the download window (`HH:MM`), or null when it is off. */
    opensAt: string | null;
    run: Run;
    onRemove: (request: RemoveRequest) => void;
  }

  let { files, speeds, opensAt, run, onRemove }: Props = $props();

  const summary = $derived(countSummary(files));
  const order = $derived(files.map((file) => file.id));

  /** Ids of the checked rows, and the row a Shift-click or Shift+Space extends from. */
  let checked = $state<Set<string>>(new Set());
  let anchor = $state<string | null>(null);
  /** The one row whose replace-link form is open. */
  let replacingId = $state<string | null>(null);

  // Rows that left the list drop out of the checks, the anchor and the open form.
  $effect(() => {
    const kept = prune(checked, order);
    if (kept.size !== checked.size) checked = kept;
    if (anchor !== null && !order.includes(anchor)) anchor = null;
    if (replacingId !== null && !order.includes(replacingId)) replacingId = null;
  });

  const selectAll = $derived(allState(order, checked));
  const checkedFiles = $derived(files.filter((file) => checked.has(file.id)));
  const bulk = $derived(fileBulk(checkedFiles));

  /** A row's box was clicked: toggle it, or with Shift set the range from the anchor to its new state. */
  function check(id: string, shift: boolean): void {
    const on = !checked.has(id);
    if (shift) {
      const next = new Set(checked);
      for (const covered of rangeTo(order, anchor, id, on)) {
        if (on) next.add(covered);
        else next.delete(covered);
      }
      checked = next;
      if (anchor === null) anchor = id;
    } else {
      checked = toggle(checked, id);
      anchor = id;
    }
  }

  function checkAll(on: boolean): void {
    checked = setAll(order, on);
    anchor = null;
  }

  function clear(): void {
    checkAll(false);
  }

  /** Applies one of the bar's actions to the checked files; REMOVE asks first. */
  function perform(action: FileBulkAction): void {
    const ids = checkedFiles.map((file) => file.id);
    if (action === "remove") {
      onRemove({ target: { files: ids }, name: ids.length === 1 ? checkedFiles[0].filename : `${ids.length} files` });
      return;
    }
    void run(() => api.bulkAction(action, { files: ids }));
  }

  const LABELS: Record<FileBulkAction, string> = {
    pause: "PAUSE",
    start: "RESUME",
    retry: "RETRY",
    remove: "REMOVE",
  };

  /** Keeps the box's indeterminate flag in step with the state; it has no HTML attribute. */
  function indeterminate(node: HTMLInputElement, on: boolean) {
    node.indeterminate = on;
    return {
      update(next: boolean) {
        node.indeterminate = next;
      },
    };
  }
</script>

<section class="files">
  <header>
    <input
      type="checkbox"
      class="all"
      aria-label="Select all files"
      checked={selectAll === "all"}
      use:indeterminate={selectAll === "some"}
      disabled={files.length === 0}
      onchange={(event) => checkAll(event.currentTarget.checked)}
    />
    <h2>FILES</h2>
    <span class="count num" aria-live="polite">{checkedFiles.length > 0 ? `${checkedFiles.length} selected` : ""}</span>
    {#if checkedFiles.length === 0}
      <p class="summary num">
        {#each summary as item (item.key)}
          <span style="color: var(--st-{item.key}-text)">{item.count} {item.word}</span>
        {/each}
      </p>
    {:else}
      <div class="bar" role="group" aria-label="Actions for the checked files">
        {#each bulk as item (item.action)}
          <button type="button" class:danger={item.action === "remove"} onclick={() => perform(item.action)}>
            {LABELS[item.action]}<span class="n num">{item.count}</span>
          </button>
        {/each}
        <button type="button" onclick={clear}>CLEAR</button>
      </div>
    {/if}
  </header>
  <ul>
    {#each files as file, index (file.id)}
      <FileRow
        {file}
        {index}
        speed={speeds[file.id] ?? null}
        {opensAt}
        {run}
        {onRemove}
        checked={checked.has(file.id)}
        onCheck={check}
        replacing={replacingId === file.id}
        onReplaceOpen={(id) => (replacingId = id)}
        onReplaceClose={() => (replacingId = null)}
      />
    {/each}
  </ul>
</section>

<style>
  .files {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    /* FileRow switches its columns on this width. */
    container: files / inline-size;
  }

  /* Tall enough for the bar's bordered REMOVE, so swapping the summary for the bar does not move the rows. */
  header {
    display: flex;
    align-items: center;
    gap: var(--sp-4);
    min-height: 2.5rem;
    padding: var(--sp-1) var(--sp-5);
  }

  .all {
    cursor: pointer;
    accent-color: var(--text);
  }

  h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--fs-body);
    font-weight: 600;
    letter-spacing: 0.08em;
    color: var(--text-muted);
  }

  .summary {
    display: flex;
    gap: var(--sp-3);
    margin: 0;
    font-size: var(--fs-small);
  }

  .count {
    color: var(--text);
    font-size: var(--fs-small);
  }

  .count:empty {
    display: none;
  }

  /* Neutral chrome: no status colour except on REMOVE, which warns as the dialog does. */
  .bar {
    display: flex;
    align-items: center;
    gap: var(--sp-4);
    animation: bar-in var(--dur-fade) var(--ease-out);
  }

  .bar button {
    padding: var(--sp-1) var(--sp-3);
    border: 1px solid transparent;
    border-radius: var(--radius);
    color: var(--text-muted);
    font-family: var(--font-display);
    font-size: var(--fs-small);
    font-weight: 600;
    letter-spacing: 0.06em;
    white-space: nowrap;
    transition:
      color var(--dur-fast) linear,
      border-color var(--dur-fast) linear;
  }

  .bar button:hover {
    color: var(--text);
  }

  .bar button.danger {
    border-color: var(--st-failed);
    color: var(--st-failed-text);
  }

  .n {
    margin-left: var(--sp-2);
    color: var(--text-faint);
  }

  @keyframes bar-in {
    from {
      opacity: 0;
    }
  }

  ul {
    flex: 1;
    min-height: 0;
    margin: 0;
    padding: 0;
    list-style: none;
    overflow-y: auto;
  }
</style>
