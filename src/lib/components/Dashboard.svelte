<!-- The Dashboard: every game as a cover card, playable ones first. Scrolls
     inside the main area. -->
<script lang="ts">
  import type { GameId, GameView } from "../api";
  import { dashboardCards } from "../dashboard";
  import { coverCache, libraryStore } from "../library.svelte";
  import type { Speeds } from "../status";
  import type { Run } from "../ui";
  import DashboardCard from "./DashboardCard.svelte";

  interface Props {
    games: GameView[];
    speeds: Speeds;
    run: Run;
    onOpen: (id: GameId) => void;
    /** The game selected in the library, marked on its card. */
    selectedId?: GameId | null;
  }

  let { games, speeds, run, onOpen, selectedId = null }: Props = $props();

  const cards = $derived(dashboardCards(games, libraryStore.views, speeds, Math.floor(Date.now() / 1000)));
  const byId = $derived(new Map(games.map((game) => [game.id, game])));
</script>

{#if cards.length === 0}
  <div class="empty"><p>No games yet. Paste links to add one.</p></div>
{:else}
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
        />
      {/if}
    {/each}
  </div>
{/if}

<style>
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
    align-items: center;
    justify-content: center;
    padding: var(--sp-6) var(--sp-5);
  }

  .empty p {
    margin: 0;
    color: var(--text-muted);
  }
</style>
