<!-- Dialog for adding a batch: paste links, FitGirl page addresses (or HTML) or
     import a .txt file, see which links are accepted, set the game name and
     folder, then add. Two or more games ask for a confirmation first. -->
<script lang="ts">
  import { onDestroy } from "svelte";
  import * as api from "../api";
  import type { BatchRow, FetchedPage, GameId, Origin, ParseResult } from "../api";
  import { nextSource } from "../origin";
  import {
    forget,
    groupFolder,
    groupName,
    groupsSummary,
    isBusy,
    fileCount,
    originForAdd,
    pageCountLine,
    linkCount,
    originForGroup,
    pagesToFetch,
  } from "../pages";
  import FileName from "./FileName.svelte";
  import Modal from "./Modal.svelte";

  interface Props {
    open: boolean;
    onClose: () => void;
    /** Called with the id of the game that was just added. */
    onAdded: (id: GameId) => void;
  }

  let { open, onClose, onAdded }: Props = $props();

  /** How long typing must pause before the text is parsed. */
  const DEBOUNCE_MS = 300;

  let text = $state("");
  let result = $state<ParseResult | null>(null);
  let name = $state("");
  let folder = $state("");
  let error = $state("");
  /** Why the last add failed; kept across the re-parse that follows, unlike `error`. */
  let addError = $state("");
  let adding = $state(false);
  /** Where the batch came from: set by a paste or an import, kept while typing. */
  let source = $state<Origin>({ kind: "pasted" });
  /** True while the "Add N games?" confirmation is open. */
  let confirming = $state(false);

  /** What each page answered, by page URL, for the whole dialog session. */
  const known = new Map<string, FetchedPage>();
  /** Pages already requested, so each is fetched once. */
  const asked = new Set<string>();
  /** Bumped by `reset()`; a page answer from an older session is dropped. */
  let session = 0;

  /** True once the user typed in the field, so a new parse does not overwrite it. */
  let nameEdited = false;
  let folderEdited = false;
  /** Set by the `paste` event; the `input` event that follows parses at once. */
  let parseNext = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  /** Number of the latest parse; an older answer arriving late is dropped. */
  let parseCount = 0;
  let fileInput: HTMLInputElement | undefined = $state();

  const accepted = $derived(
    (result?.rows ?? []).filter(
      (row): row is Extract<BatchRow, { kind: "accepted" }> => row.kind === "accepted",
    ),
  );
  const groups = $derived(result?.groups ?? []);
  const several = $derived(groups.length > 1);
  const busy = $derived(result !== null && isBusy(result.rows));

  onDestroy(() => clearTimeout(timer));

  /** Parses the current text with the backend and fills in the suggestions. */
  async function parse(): Promise<void> {
    clearTimeout(timer);
    const current = ++parseCount;
    if (text.trim() === "") {
      result = null;
      error = "";
      return;
    }
    try {
      const parsed = await api.parseLinks(text, [...known.values()]);
      if (current !== parseCount) return;
      result = parsed;
      error = "";
      if (!nameEdited) name = parsed.suggested_name ?? "";
      if (!folderEdited) folder = parsed.suggested_folder ?? "";
      fetchPages(parsed.rows);
    } catch (failure) {
      if (current !== parseCount) return;
      error = api.errorMessage(failure);
    }
  }

  /** Starts a fetch for every page row that has not been asked for yet. */
  function fetchPages(rows: BatchRow[]): void {
    for (const url of pagesToFetch(rows, known, asked)) {
      asked.add(url);
      void fetchOne(url);
    }
  }

  /** Fetches one page, keeps the answer and parses again so its links show. */
  async function fetchOne(url: string): Promise<void> {
    const started = session;
    let page: FetchedPage;
    try {
      page = { ...(await api.fetchPage(url)), url };
    } catch (failure) {
      page = { url, error: api.errorMessage(failure) };
    }
    if (started !== session) return;
    known.set(url, page);
    void parse();
  }

  /** Retry on a failed page: forget it so the next parse fetches it again. */
  function retryPage(url: string): void {
    forget(known, asked, url);
    void parse();
  }

  function onPasteEvent(): void {
    parseNext = true;
    source = nextSource(source, { kind: "paste" });
  }

  function onInput(): void {
    clearTimeout(timer);
    if (parseNext) {
      parseNext = false;
      void parse();
    } else {
      timer = setTimeout(() => void parse(), DEBOUNCE_MS);
    }
  }

  /**
   * Reads the system clipboard into the text box and parses it. Used by the
   * Ctrl V shortcut: WebKitGTK does not deliver that key's paste to a textarea
   * focused during the same keydown.
   */
  export async function pasteClipboard(): Promise<void> {
    try {
      const clip = await api.readClipboard();
      text = text === "" ? clip : `${text}\n${clip}`;
      source = nextSource(source, { kind: "paste" });
      await parse();
    } catch (failure) {
      error = `Could not read the clipboard: ${api.errorMessage(failure)}`;
    }
  }

  /** Reads the chosen .txt file into the text box and parses it. */
  function onFileChosen(event: Event): void {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = "";
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      text = String(reader.result ?? "");
      source = nextSource(source, { kind: "import", name: file.name });
      void parse();
    };
    reader.onerror = () => {
      error = `Could not read ${file.name}.`;
    };
    reader.readAsText(file);
  }

  async function pickFolder(): Promise<void> {
    try {
      const chosen = await api.pickFolder();
      if (chosen !== null) {
        folder = chosen;
        folderEdited = true;
      }
    } catch (failure) {
      error = api.errorMessage(failure);
    }
  }

  /** Forgets everything typed, ready for the next batch. */
  function reset(): void {
    clearTimeout(timer);
    parseCount++;
    session++;
    known.clear();
    asked.clear();
    text = "";
    result = null;
    name = "";
    folder = "";
    error = "";
    addError = "";
    confirming = false;
    nameEdited = false;
    folderEdited = false;
    parseNext = false;
    source = nextSource(source, { kind: "reset" });
  }

  /** The Add button: one game is added at once, several ask first. */
  function submit(): void {
    if (adding || busy || accepted.length === 0) return;
    if (several) confirming = true;
    else void add();
  }

  async function add(): Promise<void> {
    if (adding || busy || accepted.length === 0) return;
    adding = true;
    addError = "";
    try {
      const id = await api.addGame(
        name,
        folder,
        accepted.map((row) => row.raw),
        originForAdd(groups, source),
      );
      reset();
      onAdded(id);
      onClose();
    } catch (failure) {
      error = api.errorMessage(failure);
    } finally {
      adding = false;
    }
  }

  /** Adds each group as its own game, in order; a failure stops and parses again. */
  async function addAll(): Promise<void> {
    if (adding || busy) return;
    adding = true;
    addError = "";
    const planned = groups;
    let first: GameId | null = null;
    try {
      for (const group of planned) {
        const gameName = groupName(group);
        const id = await api.addGame(
          gameName,
          groupFolder(folder, gameName),
          group.links,
          originForGroup(group, source),
        );
        first ??= id;
      }
      reset();
      if (first !== null) onAdded(first);
      onClose();
    } catch (failure) {
      confirming = false;
      addError = api.errorMessage(failure);
      void parse();
    } finally {
      adding = false;
    }
  }
</script>

<Modal {open} label="Add links" {onClose}>
  <form onsubmit={(event) => { event.preventDefault(); submit(); }}>
    <h2>Add links</h2>

    <!-- svelte-ignore a11y_autofocus -->
    <textarea
      rows="6"
      autofocus
      placeholder="Paste fuckingfast links or the page HTML"
      aria-label="Links to add"
      bind:value={text}
      onpaste={onPasteEvent}
      oninput={onInput}
    ></textarea>

    <div class="import">
      <button type="button" class="secondary" onclick={() => fileInput?.click()}>Import .txt</button>
      <input
        bind:this={fileInput}
        type="file"
        accept=".txt,text/plain"
        hidden
        onchange={onFileChosen}
      />
    </div>

    {#if result}
      <p class="visually-hidden" role="status">{busy ? "Fetching pages…" : ""}</p>
      <ul class="rows" aria-busy={busy}>
        {#each result.rows as row, index (index)}
          <li class={row.kind}>
            {#if row.kind === "accepted"}
              <span class="word"><span aria-hidden="true">✓</span> ok</span>
              <span class="detail"><FileName name={row.filename} /></span>
            {:else if row.kind === "rejected"}
              <span class="word">{row.reason.replaceAll("_", " ")}</span>
              <span class="detail">{row.raw}</span>
              <span class="message">{row.message}</span>
            {:else}
              <span class="word">{row.page_kind}</span>
              <span class="detail clip" title={row.raw}>{row.raw}</span>
              {#if row.state.state === "fetching"}
                <span class="message pending">fetching…</span>
              {:else if row.state.state === "failed"}
                <span class="message problem">
                  {row.state.message}
                  <button type="button" class="retry" onclick={() => retryPage(row.raw)}>
                    Retry
                  </button>
                </span>
              {:else}
                {@const links = accepted.filter((item) => item.from_page === row.raw).length}
                <span class="message">{pageCountLine(row.state.count, links)}</span>
              {/if}
            {/if}
          </li>
        {/each}
      </ul>

      {#if several}
        <p class="summary">{groupsSummary(groups)}</p>
      {:else}
        <label class="field">
          <span>Name</span>
          <input bind:value={name} oninput={() => (nameEdited = true)} />
        </label>
        <div class="field">
          <label for="paste-folder">Folder</label>
          <div class="folder">
            <input id="paste-folder" bind:value={folder} oninput={() => (folderEdited = true)} />
            <button type="button" class="secondary" onclick={pickFolder}>Pick…</button>
          </div>
        </div>
      {/if}
    {/if}

    {#if error || addError}
      <p class="error" role="alert">{error || addError}</p>
    {/if}

    <div class="buttons">
      <button type="button" class="secondary" onclick={onClose}>Cancel</button>
      <button type="submit" class="primary" disabled={accepted.length === 0 || adding || busy}>
        {several ? `Add ${groups.length} games` : "Add"}
      </button>
    </div>
  </form>
</Modal>

<Modal open={confirming} label="Add {groups.length} games?" onClose={() => (confirming = false)}>
  <div class="confirm">
    <h2>Add {groups.length} games?</h2>
    <ul class="games">
      {#each groups as group (group.links[0])}
        {@const gameName = groupName(group)}
        <li>
          <span class="game-name">{gameName}</span>
          <span class="game-meta">
            {fileCount(group.links.length)} · {groupFolder(folder, gameName)}
          </span>
        </li>
      {/each}
    </ul>
    <div class="buttons">
      <!-- svelte-ignore a11y_autofocus -->
      <button type="button" class="secondary" autofocus onclick={() => (confirming = false)}>
        Cancel
      </button>
      <button type="button" class="primary" disabled={adding} onclick={() => void addAll()}>
        Make {groups.length} games
      </button>
    </div>
  </div>
</Modal>

<style>
  form {
    display: flex;
    flex-direction: column;
    gap: var(--sp-3);
  }

  h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 22px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }

  /* Field borders reach 3:1 on the dialog and input backgrounds (WCAG 1.4.11). */
  textarea,
  input:not([type="file"]) {
    width: 100%;
    padding: var(--sp-2);
    border: 1px solid var(--text-faint);
    border-radius: var(--radius);
    background: var(--bg);
    color: var(--text);
    font: inherit;
    font-size: var(--fs-body);
  }

  textarea {
    resize: vertical;
  }

  .rows {
    margin: 0;
    padding: 0;
    list-style: none;
    max-height: 200px;
    overflow-y: auto;
    border: 1px solid var(--rule);
  }

  /* One row per link: the verdict word in its own column, the file or link
     next to it, and a rejected link's message under that. */
  .rows li {
    display: grid;
    grid-template-columns: 10em minmax(0, 1fr);
    gap: 2px var(--sp-3);
    padding: var(--sp-1) var(--sp-3);
    font-size: var(--fs-small);
  }

  .rows li + li {
    border-top: 1px solid var(--rule);
  }

  .word {
    white-space: nowrap;
  }

  .accepted .word {
    color: var(--st-done-text);
  }

  .rejected .word,
  .rejected .message {
    color: var(--st-failed-text);
  }

  .detail {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .message {
    grid-column: 2;
  }

  /* A page address stays on one line; the full text is in the tooltip. */
  .clip {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pending {
    color: var(--text-muted);
  }

  .problem {
    color: var(--st-failed-text);
  }

  .retry {
    margin-left: var(--sp-2);
    padding: 0 var(--sp-2);
    border: 1px solid var(--rule-strong);
    border-radius: var(--radius);
    color: var(--text);
    font-size: var(--fs-small);
  }

  .retry:hover {
    border-color: var(--text-faint);
  }

  .summary {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--fs-small);
    overflow-wrap: anywhere;
  }

  .confirm {
    display: flex;
    flex-direction: column;
    gap: var(--sp-4);
  }

  .games {
    margin: 0;
    padding: 0;
    list-style: none;
    max-height: 240px;
    overflow-y: auto;
    border: 1px solid var(--rule);
  }

  .games li {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: var(--sp-2) var(--sp-3);
  }

  .games li + li {
    border-top: 1px solid var(--rule);
  }

  .game-name {
    overflow-wrap: anywhere;
  }

  .game-meta {
    color: var(--text-muted);
    font-size: var(--fs-small);
    overflow-wrap: anywhere;
  }

  .visually-hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    margin: -1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: var(--sp-1);
    font-size: var(--fs-small);
    color: var(--text-muted);
  }

  .folder {
    display: flex;
    gap: var(--sp-2);
  }

  .error {
    margin: 0;
    color: var(--st-failed-text);
    font-size: var(--fs-small);
  }

  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: var(--sp-2);
  }

  .secondary,
  .primary {
    flex: none;
    padding: var(--sp-2) var(--sp-4);
    border: 1px solid var(--rule-strong);
    border-radius: var(--radius);
    color: var(--text-muted);
    transition:
      color var(--dur-fast) linear,
      border-color var(--dur-fast) linear,
      background-color var(--dur-fast) linear;
  }

  .secondary:hover {
    color: var(--text);
    border-color: var(--text-faint);
  }

  /* Filled like every primary action; neutral, because status colours mark state, not actions. */
  .primary {
    border-color: var(--text);
    background: var(--text);
    color: var(--bg);
  }

  .primary:hover:not(:disabled) {
    background: color-mix(in oklab, var(--text) 85%, var(--bg));
  }

  .primary:disabled {
    border-color: var(--rule-strong);
    background: none;
    color: var(--text-faint);
  }
</style>
