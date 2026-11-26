<!-- The files of one game: a header with the coloured count summary, then one
     row per file. The list scrolls inside the panel. -->
<script lang="ts">
  import type { FileView } from "../api";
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
</script>

<section class="files">
  <header>
    <h2>FILES</h2>
    <p class="summary num">
      {#each summary as item (item.key)}
        <span style="color: var(--st-{item.key}-text)">{item.count} {item.word}</span>
      {/each}
    </p>
  </header>
  <ul>
    {#each files as file, index (file.id)}
      <FileRow {file} {index} speed={speeds[file.id] ?? null} {opensAt} {run} {onRemove} />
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

  header {
    display: flex;
    align-items: baseline;
    gap: var(--sp-4);
    padding: var(--sp-2) var(--sp-5);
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

  ul {
    flex: 1;
    min-height: 0;
    margin: 0;
    padding: 0;
    list-style: none;
    overflow-y: auto;
  }
</style>
