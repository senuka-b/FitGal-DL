<!-- The Dashboard: every game as a cover card, playable ones first. Scrolls
     inside the main area. SELECT turns on select mode: cards tick instead of
     opening, and a bar at the bottom offers pause, resume and remove. -->
<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import * as api from "../api";
  import type { GameId, GameView } from "../api";
  import { allState, gameBulk } from "../checks";
  import { dashboardCards } from "../dashboard";
  import { coverCache, libraryStore } from "../library.svelte";
  import { selectStore } from "../select.svelte";
  import type { Speeds } from "../status";
  import type { RemoveRequest, Run } from "../ui";
  import DashboardCard from "./DashboardCard.svelte";

  interface Props {
    games: GameView[];
    speeds: Speeds;
    run: Run;
    onOpen: (id: GameId) => void;
    /** Asks the app to confirm removing the ticked games. */
    onRemove: (request: RemoveRequest) => void;
    /** The game selected in the library, marked on its card. */
    selectedId?: GameId | null;
    /** The empty state's Browse FitGirl button. */
    onBrowse: () => void;
    /** The empty state's Paste links button. */
    onPaste: () => void;
  }

  let { games, speeds, run, onOpen, onRemove, onBrowse, onPaste, selectedId = null }: Props = $props();

  const cards = $derived(dashboardCards(games, libraryStore.views, speeds, Math.floor(Date.now() / 1000)));
  const byId = $derived(new Map(games.map((game) => [game.id, game])));
  /** The cards' ids as drawn: the order a Shift-click range follows. */
  const order = $derived(cards.map((card) => card.id));
  /** The ticked games, in card order, so a command and its confirmation see only games that exist. */
  const ticked = $derived(order.filter((id) => selectStore.games.has(id)));
  const tickState = $derived(allState(order, selectStore.games));
  const bulk = $derived(gameBulk(ticked.flatMap((id) => byId.get(id) ?? [])));

  // A game that leaves the list (removed here or elsewhere) drops out of the selection; with none left the mode ends.
  $effect(() => {
    const present = order;
    untrack(() => {
      if (present.length === 0) selectStore.endGames();
      else selectStore.pruneGames(present);
    });
  });

  // Leaving the Dashboard ends select mode.
  onDestroy(() => selectStore.endGames());

  /** Pause or resume the ticked games. */
  function bulkRun(action: "pause" | "start"): void {
    const games = ticked;
    void run(() => api.bulkAction(action, { games }));
  }
</script>

{#if cards.length === 0}
  <div class="empty">
    <p>No games yet.</p>
    <div class="empty-actions">
      <button type="button" onclick={onBrowse}>Browse FitGirl</button>
      <button type="button" onclick={onPaste}>
        <span>+ Paste links</span>
        <kbd>Ctrl V</kbd>
      </button>
    </div>
  </div>
{:else}
  <div class="toolbar">
    <span class="count num">{cards.length} {cards.length === 1 ? "game" : "games"}</span>
    {#if selectStore.gamesOn}
      <button type="button" class="tool" onclick={() => selectStore.endGames()}>DONE</button>
    {:else}
      <button type="button" class="tool" onclick={() => selectStore.startGames()}>SELECT</button>
    {/if}
  </div>
  <div class="grid">
    {#each cards as card, index (card.id)}
      {@const game = byId.get(card.id)}
      {#if game}
        <DashboardCard
          {card}
          {game}
          cover={coverCache[card.id] ?? null}
          {index}
          {run}
          {onOpen}
          selected={card.id === selectedId}
          selecting={selectStore.gamesOn}
          ticked={selectStore.games.has(card.id)}
          onTick={(id, shift) => selectStore.clickGame(id, order, shift)}
        />
      {/if}
    {/each}
  </div>
  {#if selectStore.gamesOn}
    <div class="bar" role="group" aria-label="Selected games">
      <span class="picked num" aria-live="polite">
        {ticked.length === 0 ? "Nothing selected" : `${ticked.length} selected`}
      </span>
      <button type="button" class="tool" onclick={() => selectStore.setAllGames(order, tickState !== "all")}>
        {tickState === "all" ? "SELECT NONE" : "SELECT ALL"}
      </button>
      {#if bulk.pause}
        <button type="button" class="tool" onclick={() => bulkRun("pause")}>PAUSE</button>
      {/if}
      {#if bulk.start}
        <button type="button" class="tool" onclick={() => bulkRun("start")}>RESUME</button>
      {/if}
      <button
        type="button"
        class="tool danger"
        disabled={ticked.length === 0}
        onclick={() => onRemove({ target: { games: ticked }, name: "" })}
      >
        REMOVE…
      </button>
      <button type="button" class="tool" onclick={() => selectStore.endGames()}>DONE</button>
    </div>
  {/if}
{/if}

<style>
  .toolbar,
  .bar {
    display: flex;
    flex: none;
    align-items: center;
    gap: var(--sp-3);
    padding: var(--sp-2) var(--sp-5);
  }

  .toolbar {
    justify-content: space-between;
    border-bottom: 1px solid var(--rule);
  }

  .bar {
    border-top: 1px solid var(--rule-strong);
    background: var(--bg-sidebar);
  }

  .count,
  .picked {
    font-size: var(--fs-small);
    color: var(--text-muted);
  }

  .picked {
    flex: 1;
  }

  .tool {
    min-height: 32px;
    padding: var(--sp-1) var(--sp-3);
    border: 1px solid var(--rule-strong);
    border-radius: var(--radius);
    font-family: var(--font-display);
    font-size: var(--fs-small);
    letter-spacing: 0.08em;
    color: var(--text-muted);
    transition:
      color var(--dur-fast) linear,
      border-color var(--dur-fast) linear;
  }

  .tool:hover:not(:disabled) {
    color: var(--text);
    border-color: var(--text-faint);
  }

  .tool:disabled {
    color: var(--text-faint);
    cursor: default;
  }

  .tool.danger:not(:disabled) {
    border-color: var(--st-failed);
    color: var(--st-failed-text);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(168px, 1fr));
    align-content: start;
    gap: var(--sp-4);
    flex: 1;
    min-height: 0;
    padding: var(--sp-5);
    overflow-y: auto;
  }

  .empty {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--sp-5);
    padding: var(--sp-6) var(--sp-5);
    text-align: center;
  }

  .empty p {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--fs-stat);
    font-weight: 600;
    letter-spacing: 0.02em;
  }

  .empty-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: var(--sp-3);
  }

  .empty-actions button {
    display: flex;
    align-items: center;
    gap: var(--sp-5);
    min-height: 32px;
    padding: var(--sp-2) var(--sp-4);
    border: 1px dashed var(--text-faint);
    border-radius: var(--radius);
    color: var(--text-muted);
    transition:
      color var(--dur-fast) linear,
      border-color var(--dur-fast) linear;
  }

  .empty-actions button:hover {
    color: var(--text);
    border-color: var(--text-muted);
  }

  kbd {
    font-family: var(--font-body);
    font-size: var(--fs-small);
    color: var(--text-faint);
  }
</style>
