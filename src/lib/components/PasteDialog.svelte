<!-- Dialog for adding a batch: paste links, FitGirl page addresses (or HTML) or
     import a .txt file, see which links are accepted, set the game name and
     folder, then add. One file in one game is added at once; anything else
     opens the "Choose files" review first, so the user picks what is added. -->
<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import * as api from "../api";
  import type {
    BatchGroup,
    BatchRow,
    FetchedPage,
    GameId,
    Origin,
    PageRow,
    ParseResult,
    PostCard,
    Schedule,
  } from "../api";
  import { nextSource } from "../origin";
  import { buildReview, chosen, plan } from "../choose";
  import type { ReviewGame } from "../choose";
  import {
    fileCount,
    forget,
    groupName,
    isBusy,
    pageCountLine,
    pagesToFetch,
  } from "../pages";
  import { sizeTotal, totalLine } from "../size";
  import ChooseFiles from "./ChooseFiles.svelte";
  import FileName from "./FileName.svelte";
  import GameHeader from "./GameHeader.svelte";
  import Modal from "./Modal.svelte";

  interface Props {
    open: boolean;
    onClose: () => void;
    /** Called with the id of the game that was just added. */
    onAdded: (id: GameId) => void;
    /** The game to add the links to; `null` starts a new game. */
    addTo: { id: GameId; name: string } | null;
    /** The download window setting; the switch needs it turned on. */
    schedule: Schedule;
  }

  let { open, addTo, onClose, onAdded, schedule }: Props = $props();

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
  /** Links the user unchecked in the review; every other link is checked. */
  let unchecked = $state<Set<string>>(new Set());
  /** True while the "Choose files" review is open. */
  let choosing = $state(false);
  /** The "Only download in the schedule window" switch; applies to every game added. */
  let scheduled = $state(false);

  /** What each page answered, by page URL, for the whole dialog session. */
  const known = new Map<string, FetchedPage>();
  /** Pages already requested, so each is fetched once. */
  const asked = new Set<string>();
  /** The card of each post page that gave one, by page URL, for the dialog session. */
  const cards = new Map<string, PostCard>();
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
  const several = $derived(addTo === null && groups.length > 1);
  const busy = $derived(result !== null && isBusy(result.rows));
  /** The review: one game per FitGirl group, or every accepted row as one game when adding to `addTo`. */
  const review = $derived<ReviewGame[]>(
    addTo === null
      ? buildReview(groups, result?.rows ?? [], folder)
      : [
          {
            name: addTo.name,
            folder: "",
            files: buildReview(groups, result?.rows ?? [], "").flatMap((game) => game.files),
            group: {
              release: null,
              origin_url: null,
              links: accepted.map((row) => row.raw),
              files: [],
              suggested_name: null,
            },
          },
        ],
  );
  const pageRows = $derived((result?.rows ?? []).filter((row): row is PageRow => row.kind === "page"));
  const notAdded = $derived(
    (result?.rows ?? []).filter(
      (row): row is Extract<BatchRow, { kind: "rejected" }> => row.kind === "rejected",
    ),
  );
  /** One block per game: its post card, its accepted rows and its page row. */
  const blocks = $derived(
    groups.map((group) => {
      const links = new Set(group.links);
      return {
        group,
        card: group.origin_url === null ? null : (cards.get(group.origin_url) ?? null),
        rows: accepted.filter((row) => links.has(row.raw)),
        page: pageRows.find((row) => row.raw === group.origin_url) ?? null,
      };
    }),
  );
  /** Pages with no game yet: still being read, failed, or giving nothing new. */
  const orphanPages = $derived(pageRows.filter((row) => !groups.some((group) => group.origin_url === row.raw)));
  const total = $derived(
    totalLine(sizeTotal(blocks.map((block) => block.card?.repack_size ?? null)), 0),
  );

  function blockTitle(block: { group: BatchGroup; card: PostCard | null }): string {
    return block.card?.title ?? block.group.suggested_name ?? "Loose links";
  }

  // A dialog opened for a different target than last time starts empty.
  let lastTarget: GameId | null | undefined;
  $effect(() => {
    if (!open) return;
    const target = addTo?.id ?? null;
    untrack(() => {
      if (lastTarget !== undefined && lastTarget !== target) reset();
      lastTarget = target;
    });
  });

  onDestroy(() => clearTimeout(timer));

  /** Parses the current text with the backend and fills in the suggestions. */
  async function parse(): Promise<void> {
    clearTimeout(timer);
    timer = undefined;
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
    let card: PostCard | null = null;
    try {
      const reply = await api.fetchPage(url);
      page = { ...reply.page, url };
      card = reply.card;
    } catch (failure) {
      page = { url, error: api.errorMessage(failure) };
    }
    if (started !== session) return;
    known.set(url, page);
    if (card) cards.set(url, card);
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

  /**
   * Starts a clean batch with one post address in the text box and parses at
   * once: whatever was there before is forgotten. Used by Browse's Download button.
   */
  export async function openWith(url: string): Promise<void> {
    reset();
    text = url;
    source = nextSource(source, { kind: "paste" });
    await parse();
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
    cards.clear();
    text = "";
    result = null;
    name = "";
    folder = "";
    error = "";
    addError = "";
    unchecked = new Set();
    scheduled = false;
    choosing = false;
    nameEdited = false;
    folderEdited = false;
    parseNext = false;
    source = nextSource(source, { kind: "reset" });
  }

  /**
   * The primary button: one file in one game is added at once, anything else is
   * reviewed first. Text typed just before the click is parsed first, so the
   * decision uses what the user sees.
   */
  async function submit(): Promise<void> {
    if (adding) return;
    if (timer !== undefined) {
      await parse();
      // A failed parse keeps the old rows; do not act on text the user has since edited.
      if (error) return;
    }
    if (adding || busy || accepted.length === 0) return;
    const realFiles = review.reduce((sum, game) => sum + game.files.length, 0);
    if (several || realFiles > 1) choosing = true;
    else if (addTo) await addToGame(new Set());
    else await addChosen(new Set());
  }

  /**
   * Adds the checked files, one `add_game` call per game with a checked file, in
   * order. A failure stops the loop, closes the review and parses again.
   */
  async function addChosen(selection: ReadonlySet<string>): Promise<void> {
    if (adding || busy) return;
    const calls = plan(review, selection, several, name, folder, source);
    if (calls.length === 0) return;
    const onlyInWindow: boolean = scheduled && schedule.enabled;
    adding = true;
    addError = "";
    let first: GameId | null = null;
    try {
      for (const call of calls) {
        const id = await api.addGame(
          call.name,
          call.folder,
          call.links,
          call.origin,
          onlyInWindow,
          call.leftOut,
        );
        first ??= id;
      }
      reset();
      if (first !== null) onAdded(first);
      onClose();
    } catch (failure) {
      choosing = false;
      addError = api.errorMessage(failure);
      void parse();
    } finally {
      adding = false;
    }
  }

  /** Adds the checked links to the game `addTo`; the dialog closes once they are added. */
  async function addToGame(selection: ReadonlySet<string>): Promise<void> {
    if (addTo === null || adding || busy) return;
    const links = chosen(review[0]?.files ?? [], selection);
    if (links.length === 0) return;
    adding = true;
    addError = "";
    try {
      await api.addLinks(addTo.id, links);
      choosing = false;
      reset();
      onClose();
    } catch (failure) {
      choosing = false;
      addError = api.errorMessage(failure);
      void parse();
    } finally {
      adding = false;
    }
  }
</script>

{#snippet pageState(row: PageRow)}
  {#if row.state.state === "fetching"}
    <span class="pending" role="status">Reading the {row.page_kind === "post" ? "post" : "paste"}…</span>
  {:else if row.state.state === "failed"}
    <span class="problem">
      {row.state.message}
      <button type="button" class="retry" onclick={() => retryPage(row.raw)}>Retry</button>
    </span>
  {:else if !groups.some((group) => group.origin_url === row.raw)}
    <span class="message">
      {pageCountLine(row.state.count, accepted.filter((item) => item.from_page === row.raw).length)}
    </span>
  {/if}
{/snippet}

<Modal {open} label={addTo ? "Add links to game" : "Add links"} {onClose}>
  <form onsubmit={(event) => { event.preventDefault(); void submit(); }}>
    <h2>{addTo ? `Add links to ${addTo.name}` : "Add links"}</h2>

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
      <div class="blocks" aria-busy={busy}>
        {#each blocks as block (block.group.origin_url ?? block.group.links[0])}
          <div class="block">
            <GameHeader card={block.card} title={blockTitle(block)} files={block.rows.length} />
            {#if block.page}
              {@render pageState(block.page)}
            {/if}
            <details>
              <summary>{fileCount(block.rows.length)}</summary>
              <ul class="rows">
                {#each block.rows as row (row.raw)}
                  <li class="accepted">
                    <span class="word"><span aria-hidden="true">✓</span> ok</span>
                    <span class="detail"><FileName name={row.filename} /></span>
                  </li>
                {/each}
              </ul>
            </details>
          </div>
        {/each}

        {#each orphanPages as row (row.raw)}
          <div class="block orphan">
            <div class="thumb shimmer" aria-hidden="true"></div>
            <div class="text">
              <span class="detail clip" title={row.raw}>{row.raw}</span>
              {@render pageState(row)}
            </div>
          </div>
        {/each}

        {#if notAdded.length > 0}
          <div class="block">
            <h3>Not added</h3>
            <ul class="rows">
              {#each notAdded as row, index (index)}
                <li class="rejected">
                  <span class="word">{row.reason.replaceAll("_", " ")}</span>
                  <span class="detail">{row.raw}</span>
                  <span class="message">{row.message}</span>
                </li>
              {/each}
            </ul>
          </div>
        {/if}
      </div>

      {#if addTo}
        <!-- The links all go to the chosen game: no name, folder or grouping. -->
      {:else if several}
        <!-- Each game is named by its own block above. -->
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

      {#if !addTo}
        <div class="schedule">
          <label class="check">
            <input
              type="checkbox"
              bind:checked={scheduled}
              disabled={!schedule.enabled}
              aria-describedby={schedule.enabled ? undefined : "paste-schedule-hint"}
            />
            Only download in the schedule window
          </label>
          {#if !schedule.enabled}
            <p class="summary" id="paste-schedule-hint">Turn on the download window in Settings first</p>
          {/if}
        </div>
      {/if}
    {/if}

    {#if total}<p class="total">{total}</p>{/if}

    {#if error || addError}
      <p class="error" role="alert">{error || addError}</p>
    {/if}

    <div class="buttons">
      <button type="button" class="secondary" onclick={onClose}>Cancel</button>
      <button type="submit" class="primary" disabled={accepted.length === 0 || adding || busy}>
        {accepted.length === 1 && !several ? "Add" : "Choose files"}
      </button>
    </div>
  </form>
</Modal>

<ChooseFiles
  open={choosing}
  games={review}
  {cards}
  {several}
  {unchecked}
  busy={adding || busy}
  singleName={addTo ? addTo.name : name}
  singleFolder={addTo ? "" : folder}
  onChange={(next) => (unchecked = next)}
  onBack={() => (choosing = false)}
  onAdd={() => void (addTo ? addToGame(unchecked) : addChosen(unchecked))}
/>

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

  textarea:focus,
  input:not([type="file"]):focus {
    border-color: var(--game-edge);
  }

  textarea {
    resize: vertical;
  }

  /* The games scroll as one list so the fields and buttons stay in view. */
  .blocks {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
    max-height: 320px;
    overflow-y: auto;
  }

  .block {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
    padding: var(--sp-2) var(--sp-3);
    border: 1px solid var(--rule);
  }

  .block.orphan {
    flex-direction: row;
    align-items: center;
    gap: var(--sp-3);
  }

  .orphan .thumb {
    flex: none;
    width: 56px;
    aspect-ratio: 2 / 3;
    background: var(--bg-sidebar);
  }

  .orphan .text {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: var(--sp-2);
    min-width: 0;
  }

  .block summary {
    color: var(--text-muted);
    font-size: var(--fs-small);
    cursor: pointer;
  }

  .block h3 {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--fs-small);
    font-weight: 600;
  }

  .total {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--fs-body);
  }

  .rows {
    margin: 0;
    padding: 0;
    list-style: none;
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

  .schedule {
    display: flex;
    flex-direction: column;
    gap: var(--sp-1);
  }

  .check {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    font-size: var(--fs-body);
  }

  .check input {
    width: auto;
    margin: 0;
  }

  .check:has(input:disabled) {
    color: var(--text-faint);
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
