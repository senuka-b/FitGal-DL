<!-- The review before anything is added: every real file of every game with a
     checkbox, checked by default. A file made of several archive pieces is one
     row, with a part count; its box is half-ticked when only some pieces are on.
     The parent owns the selection (a set of unchecked links); this component
     only shows it and reports changes. -->
<script lang="ts">
  import { indeterminate } from "../checks";
  import {
    addLabel,
    count,
    fileState,
    selectAll,
    selectedLine,
    selectNone,
    skipOptional,
    toggleFile,
  } from "../choose";
  import type { ReviewGame } from "../choose";
  import type { PostCard } from "../api";
  import { sizeTotal, totalLine } from "../size";
  import BackIcon from "./BackIcon.svelte";
  import FileName from "./FileName.svelte";
  import GameHeader from "./GameHeader.svelte";
  import Modal from "./Modal.svelte";

  interface Props {
    open: boolean;
    games: ReviewGame[];
    /** The post card of each page that gave one, by page URL. */
    cards: ReadonlyMap<string, PostCard>;
    several: boolean;
    /** Links the user unchecked; every other link is checked. */
    unchecked: ReadonlySet<string>;
    /** True while the files are being added. */
    busy: boolean;
    /** The name and folder typed in the add dialog, shown when there is one game. */
    singleName: string;
    singleFolder: string;
    /** Replaces the footer button's text (the add dialog says how many files it adds). */
    applyLabel?: string;
    /** Replaces the footer button's rule (the add dialog needs one file chosen and nothing busy). */
    applyDisabled?: boolean;
    /** Muted lines under the toolbar. */
    notes?: string[];
    /** A failure to show above the footer. */
    error?: string;
    onChange: (next: Set<string>) => void;
    onBack: () => void;
    onAdd: () => void;
  }

  let {
    open,
    games,
    cards,
    several,
    unchecked,
    busy,
    singleName,
    singleFolder,
    applyLabel,
    applyDisabled,
    notes = [],
    error,
    onChange,
    onBack,
    onAdd,
  }: Props = $props();

  const files = $derived(games.flatMap((game) => game.files));
  const chosenCount = $derived(count(files, unchecked));
  const gameCount = $derived(games.filter((game) => count(game.files, unchecked) > 0).length);
  const hasOptional = $derived(files.some((file) => file.optional));
  const singleLine = $derived([singleName, singleFolder].filter((part) => part !== "").join(" · "));

  /** The post card of a game, by the page that supplied its links. */
  function cardOf(game: ReviewGame): PostCard | null {
    return game.group.origin_url === null ? null : (cards.get(game.group.origin_url) ?? null);
  }

  const total = $derived(
    totalLine(
      sizeTotal(
        games
          .filter((game) => count(game.files, unchecked) > 0)
          .map((game) => cardOf(game)?.repack_size ?? null),
      ),
      files.length - chosenCount,
    ),
  );
</script>

<Modal {open} label="Choose files" size="large" onClose={onBack}>
  <div class="choose">
    <header>
      <h2>Choose files</h2>
      <p class="count" aria-live="polite">{selectedLine(chosenCount, files.length)}</p>
    </header>

    <div class="toolbar">
      <button type="button" class="secondary" disabled={busy} onclick={() => onChange(selectAll())}>
        Select all
      </button>
      <button
        type="button"
        class="secondary"
        disabled={busy}
        onclick={() => onChange(selectNone(files.flatMap((file) => file.links)))}
      >
        Select none
      </button>
      {#if hasOptional}
        <button
          type="button"
          class="secondary"
          disabled={busy}
          onclick={() => onChange(skipOptional(files, unchecked))}
        >
          Skip optional files
        </button>
      {/if}
    </div>

    <div class="notes" aria-live="polite">
      {#each notes as note (note)}
        <p class="note">{note}</p>
      {/each}
    </div>

    {#if !several && singleLine}
      <p class="single">{singleLine}</p>
    {/if}

    <div class="list" class:multi={several}>
      {#each games as game (game.group.links[0])}
        {#if several}
          <div class="game">
            <GameHeader card={cardOf(game)} title={game.name} files={game.files.length} />
            <p>
              {count(game.files, unchecked)} of {game.files.length}
              {game.files.length === 1 ? "file" : "files"}{game.folder ? ` · ${game.folder}` : ""}
            </p>
          </div>
        {/if}
        <ul>
          {#each game.files as file (file.links[0])}
            {@const state = fileState(file, unchecked)}
            <li>
              <label class:off={state === "none"}>
                <input
                  type="checkbox"
                  disabled={busy}
                  checked={state === "all"}
                  use:indeterminate={state === "some"}
                  onchange={() => onChange(toggleFile(file, unchecked))}
                />
                <span class="name">
                  <FileName name={file.name} />
                  {#if file.links.length > 1}
                    <span class="parts"> · {file.links.length} parts</span>
                  {/if}
                </span>
                {#if file.kind !== "other"}<span class="kind">{file.kind}</span>{/if}
              </label>
            </li>
          {/each}
        </ul>
      {/each}
    </div>

    {#if total}<p class="total">{total}</p>{/if}

    {#if error}<p class="error" role="alert">{error}</p>{/if}

    <footer>
      <button type="button" class="secondary back" onclick={onBack}>
        <BackIcon />
        Back
      </button>
      <button
        type="button"
        class="primary"
        disabled={applyDisabled ?? (chosenCount === 0 || busy)}
        onclick={onAdd}
      >
        {applyLabel ?? addLabel(gameCount, chosenCount)}
      </button>
    </footer>
  </div>
</Modal>

<style>
  .choose {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: var(--sp-3);
    min-height: 0;
    padding: var(--sp-5);
  }

  header {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--sp-4);
  }

  h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 22px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }

  .count {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--fs-body);
    font-variant-numeric: tabular-nums;
  }

  .toolbar {
    display: flex;
    gap: var(--sp-2);
  }

  .notes {
    display: flex;
    flex-direction: column;
    gap: var(--sp-1);
  }

  .notes:empty {
    display: none;
  }

  .note {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--fs-small);
  }

  .error {
    margin: 0;
    color: var(--st-failed-text);
    font-size: var(--fs-body);
    overflow-wrap: anywhere;
  }

  .single {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--fs-small);
    overflow-wrap: anywhere;
  }

  /* Only the list scrolls; the title, toolbar and footer stay in view. */
  .list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    border: 1px solid var(--rule-strong);
    background: var(--bg);
  }

  /* A focused row scrolls clear of the sticky game heading (about 100px tall). */
  .list.multi {
    scroll-padding-top: 108px;
  }

  .game {
    position: sticky;
    top: 0;
    z-index: 1;
    padding: var(--sp-3) var(--sp-4) var(--sp-2);
    border-bottom: 1px solid var(--rule-strong);
    background: var(--bg-selected);
  }

  .game:not(:first-child) {
    border-top: 1px solid var(--rule-strong);
  }

  .game p {
    margin: var(--sp-1) 0 0;
    color: var(--text-muted);
    font-size: var(--fs-small);
    overflow-wrap: anywhere;
  }

  .total {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--fs-body);
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  /* Plain rows, drawn only when scrolled near, so 1,500 files stay smooth. */
  li {
    content-visibility: auto;
    contain-intrinsic-size: auto 36px;
  }

  li + li {
    border-top: 1px solid var(--rule);
  }

  /* The whole row is the hit area: checkbox, the file name with its part count,
     and the kind word at the end. */
  label {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    align-items: center;
    column-gap: var(--sp-3);
    padding: var(--sp-2) var(--sp-4);
    cursor: pointer;
  }

  label:hover {
    background: var(--bg-selected);
  }

  input[type="checkbox"] {
    grid-area: box;
    width: 16px;
    height: 16px;
    margin: 0;
    accent-color: var(--text);
  }

  .name {
    display: flex;
    align-items: baseline;
    gap: var(--sp-2);
    min-width: 0;
    font-size: var(--fs-body);
    color: var(--text);
  }

  .off .name {
    color: var(--text-muted);
  }

  .parts {
    flex: none;
    color: var(--text-muted);
    font-size: var(--fs-small);
    white-space: nowrap;
  }

  .kind {
    color: var(--text-muted);
    font-size: var(--fs-small);
  }

  .back {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-2);
  }

  footer {
    display: flex;
    justify-content: flex-end;
    gap: var(--sp-2);
    padding-top: var(--sp-3);
    border-top: 1px solid var(--rule-strong);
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
