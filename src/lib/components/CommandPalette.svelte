<!-- The Ctrl+K palette: one text box and one list of games, actions and the
     FitGirl search. Focus stays in the box; the arrow keys move a highlighted
     row (aria-activedescendant), Enter runs it. The rows come from palette.ts. -->
<script lang="ts">
  import { tick } from "svelte";
  import { paletteItems } from "../palette";
  import type { PaletteGame, PaletteItem } from "../palette";
  import Modal from "./Modal.svelte";

  interface Props {
    open: boolean;
    games: PaletteGame[];
    onRun: (item: PaletteItem) => void;
    onClose: () => void;
  }

  let { open, games, onRun, onClose }: Props = $props();

  const LIST_ID = "palette-list";
  const optionId = (index: number): string => `palette-option-${index}`;
  const KIND_WORD = { game: "Game", action: "Action", fitgirl: "FitGirl" } as const;

  let query = $state("");
  let activeRow = $state(0);
  let input: HTMLInputElement | undefined = $state();

  const items = $derived(paletteItems(query, games));
  /** The highlighted row, kept inside the list when the games change under an open palette. */
  const active = $derived(Math.min(activeRow, items.length - 1));

  // Every opening starts with an empty box and the first row highlighted.
  $effect(() => {
    if (!open) return;
    query = "";
    activeRow = 0;
    void tick().then(() => input?.focus());
  });

  // Keep the highlighted row visible when the arrow keys move past the edge of the list.
  $effect(() => {
    if (open) document.getElementById(optionId(active))?.scrollIntoView({ block: "nearest" });
  });

  function run(item: PaletteItem | undefined): void {
    if (item) onRun(item);
  }

  function onKeydown(event: KeyboardEvent): void {
    if ((event.ctrlKey || event.metaKey) && !event.altKey && event.key.toLowerCase() === "k") {
      // The page ignores shortcuts while a dialog is open, so the toggle is handled here.
      event.preventDefault();
      onClose();
      return;
    }
    if (event.isComposing) return;
    const last = items.length - 1;
    if (event.key === "ArrowDown") activeRow = active >= last ? 0 : active + 1;
    else if (event.key === "ArrowUp") activeRow = active <= 0 ? last : active - 1;
    else if (event.key === "Home") activeRow = 0;
    else if (event.key === "End") activeRow = last;
    else if (event.key === "Enter") run(items[active]);
    else return;
    event.preventDefault();
  }
</script>

<Modal {open} label="Search" {onClose}>
  <div class="palette">
    <input
      bind:this={input}
      bind:value={query}
      oninput={() => (activeRow = 0)}
      onkeydown={onKeydown}
      type="text"
      role="combobox"
      aria-label="Search games, actions and FitGirl"
      aria-expanded="true"
      aria-controls={LIST_ID}
      aria-activedescendant={optionId(active)}
      aria-autocomplete="list"
      placeholder="Search games, actions and FitGirl"
      autocomplete="off"
      spellcheck="false"
    />
    <!-- The list is driven from the input by keys; the mouse only hovers and clicks. -->
    <ul id={LIST_ID} role="listbox" aria-label="Results" onmousedown={(event) => event.preventDefault()}>
      {#each items as item, index (index)}
        <!-- svelte-ignore a11y_click_events_have_key_events -- keys run the row from the input (aria-activedescendant). -->
        <li
          id={optionId(index)}
          role="option"
          aria-selected={index === active}
          class:active={index === active}
          onmousemove={() => (activeRow = index)}
          onclick={() => run(item)}
        >
          <span class="label">{item.label}</span>
          <span class="kind">{KIND_WORD[item.kind]}</span>
        </li>
      {/each}
    </ul>
  </div>
</Modal>

<style>
  .palette {
    display: flex;
    flex-direction: column;
    gap: var(--sp-3);
  }

  input {
    width: 100%;
    min-height: 40px;
    padding: var(--sp-2) var(--sp-3);
    border: 1px solid var(--game-edge);
    border-radius: var(--radius);
    background: var(--bg);
    color: var(--text);
    font: inherit;
    font-size: var(--fs-body);
  }

  input::placeholder {
    color: var(--text-faint);
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
    max-height: min(60vh, 432px);
    overflow-y: auto;
  }

  li {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--sp-4);
    min-height: 36px;
    padding: var(--sp-2) var(--sp-3);
    border-left: 2px solid transparent;
    color: var(--text);
    font-size: var(--fs-body);
    cursor: pointer;
  }

  /* The highlight is a left bar and a lighter surface, so it does not rely on colour alone. */
  li.active {
    border-left-color: var(--game);
    background: var(--bg);
  }

  .label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .kind {
    flex: none;
    color: var(--text-muted);
    font-size: var(--fs-small);
  }
</style>
