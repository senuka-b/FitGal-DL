<!-- The review before anything is added: every accepted file with a checkbox,
     checked by default. The filename is the main text, the link sits under it.
     The parent owns the selection (a set of unchecked links); this component
     only shows it and reports changes. -->
<script lang="ts">
  import {
    addLabel,
    count,
    selectAll,
    selectedLine,
    selectNone,
    skipOptional,
    toggle,
  } from "../choose";
  import type { ReviewGame } from "../choose";
  import type { PostCard } from "../api";
  import { sizeTotal, totalLine } from "../size";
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
        onclick={() => onChange(selectNone(files.map((file) => file.link)))}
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

    {#if !several && singleLine}
      <p class="single">{singleLine}</p>
    {/if}

    <div class="list" class:multi={several}>
      {#each games as game, gi (game.group.links[0])}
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
          {#each game.files as file, fi (file.link)}
            {@const linkId = `choose-link-${gi}-${fi}`}
            <li>
              <label class:off={unchecked.has(file.link)}>
                <input
                  type="checkbox"
                  disabled={busy}
                  aria-describedby={linkId}
                  checked={!unchecked.has(file.link)}
                  onchange={() => onChange(toggle(unchecked, file.link))}
                />
                <span class="name"><FileName name={file.filename} /></span>
                {#if file.optional}<span class="optional">optional</span>{/if}
                <span class="link" id={linkId} aria-hidden="true" title={file.link}>{file.link}</span>
              </label>
            </li>
          {/each}
        </ul>
      {/each}
    </div>

    {#if total}<p class="total">{total}</p>{/if}

    <footer>
      <button type="button" class="secondary back" onclick={onBack}>
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false">
          <path d="M13 8H3M7.5 3.5L3 8l4.5 4.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square" />
        </svg>
        Back
      </button>
      <button
        type="button"
        class="primary"
        disabled={chosenCount === 0 || busy}
        onclick={onAdd}
      >
        {addLabel(gameCount, chosenCount)}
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
    contain-intrinsic-size: auto 52px;
  }

  li + li {
    border-top: 1px solid var(--rule);
  }

  /* The whole row is the hit area: checkbox on the left spanning both lines,
     the filename over the link, the optional word at the end of the first line. */
  label {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    grid-template-areas:
      "box name optional"
      "box link link";
    align-items: center;
    column-gap: var(--sp-3);
    row-gap: 2px;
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
    grid-area: name;
    min-width: 0;
    font-size: var(--fs-body);
    color: var(--text);
  }

  .off .name {
    color: var(--text-muted);
  }

  .link {
    grid-area: link;
    min-width: 0;
    overflow: hidden;
    color: var(--text-faint);
    font-size: var(--fs-small);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .optional {
    grid-area: optional;
    color: var(--text-muted);
    font-size: var(--fs-small);
  }

  .back {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-2);
  }

  .back svg {
    flex: none;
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
