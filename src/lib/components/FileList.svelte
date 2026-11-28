<!-- The files of one game: a header with SELECT / DONE, then one row per file.
     In select mode the header gets the select-all box and, while rows are
     checked, the selection bar in place of the colour summary. The list
     scrolls inside the panel. -->
<script lang="ts">
  import * as api from "../api";
  import type { FileGroupView, FileView, GameId } from "../api";
  import { onDestroy } from "svelte";
  import type { FileBulkAction } from "../checks";
  import { allState, fileBulk, indeterminate } from "../checks";
  import { menuRequest } from "../menuRequest.svelte";
  import { expandedGroups } from "../expandedGroups.svelte";
  import { fileOrder, groupKey, visibleRows } from "../fileGroups";
  import { selectStore } from "../select.svelte";
  import { countSummary, gameSpeed } from "../status";
  import type { Speeds } from "../status";
  import type { RemoveRequest, Run } from "../ui";
  import FileGroupRow from "./FileGroupRow.svelte";
  import FileRow from "./FileRow.svelte";

  interface Props {
    gameId: GameId;
    /** The files folded into the real files they are pieces of. */
    groups: FileGroupView[];
    files: FileView[];
    speeds: Speeds;
    /** Opening time of the download window (`HH:MM`), or null when it is off. */
    opensAt: string | null;
    run: Run;
    onRemove: (request: RemoveRequest) => void;
  }

  let { gameId, groups, files, speeds, opensAt, run, onRemove }: Props = $props();

  const summary = $derived(countSummary(files));
  const order = $derived(fileOrder(groups, files));
  const expanded = $derived(expandedGroups.of(gameId));
  const rows = $derived(visibleRows(groups, files, expanded));

  /** The one row whose replace-link form is open. */
  let replacingId = $state<string | null>(null);

  // Rows that left the list drop out of the selection and the open form.
  $effect(() => {
    selectStore.pruneFiles(order);
    if (replacingId !== null && !order.includes(replacingId)) replacingId = null;
  });

  // The right-click menu's Replace link asks for the same form.
  $effect(() => {
    const id = menuRequest.replaceFile;
    if (id === null || !order.includes(id)) return;
    menuRequest.replaceFile = null;
    replacingId = id;
  });

  // The panel is keyed per game, so leaving the game unmounts it and ends the mode.
  onDestroy(() => selectStore.endFiles());

  const selectAll = $derived(allState(order, selectStore.files));
  const checkedFiles = $derived(files.filter((file) => selectStore.files.has(file.id)));
  const bulk = $derived(fileBulk(checkedFiles));

  function clear(): void {
    selectStore.setAllFiles(order, false);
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
</script>

<section class="files">
  <header>
    {#if selectStore.filesOn}
      <input
        type="checkbox"
        class="all"
        aria-label="Select all files"
        checked={selectAll === "all"}
        use:indeterminate={selectAll === "some"}
        disabled={files.length === 0}
        onchange={(event) => selectStore.setAllFiles(order, event.currentTarget.checked)}
      />
    {/if}
    <h2>FILES</h2>
    <span class="count num" class:sr-only={checkedFiles.length === 0} aria-live="polite">{checkedFiles.length > 0 ? `${checkedFiles.length} selected` : ""}</span>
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
    {#if selectStore.filesOn}
      <button type="button" class="tool" onclick={() => selectStore.endFiles()}>DONE</button>
    {:else}
      <button type="button" class="tool" disabled={files.length === 0} onclick={() => selectStore.startFiles()}>SELECT</button>
    {/if}
  </header>
  <ul>
    {#each rows as row, index (row.kind === "group" ? `group:${groupKey(row.group)}` : row.file.id)}
      {#if row.kind === "group"}
        {@const ids = row.group.file_ids}
        <FileGroupRow
          group={row.group}
          files={row.files}
          {index}
          speed={gameSpeed(row.files, speeds)}
          {opensAt}
          expanded={expanded.has(groupKey(row.group))}
          onToggle={() => expandedGroups.toggle(gameId, groupKey(row.group))}
          selecting={selectStore.filesOn}
          checked={allState(ids, selectStore.files)}
          onCheck={(on) => selectStore.setSomeFiles(ids, on)}
        />
      {:else}
        <FileRow
          file={row.file}
          {index}
          speed={speeds[row.file.id] ?? null}
          {opensAt}
          {run}
          {onRemove}
          selecting={selectStore.filesOn}
          checked={selectStore.files.has(row.file.id)}
          onCheck={(id, shift) => selectStore.clickFile(id, order, shift)}
          replacing={replacingId === row.file.id}
          onReplaceOpen={(id) => (replacingId = id)}
          onReplaceClose={() => (replacingId = null)}
          indented={row.indented}
        />
      {/if}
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

  /* SELECT / DONE sits at the far end of the header, as on My games. */
  .tool {
    margin-left: auto;
  }
</style>
