<!-- Library sidebar: brand row, one entry per game, and the paste button. -->
<script lang="ts">
  import type { GameId, GameView } from "../api";
  import { gameAccent } from "../color";
  import { barSegments, gamePercent, gameSidebarLine, type Speeds } from "../status";
  import Cover from "./Cover.svelte";
  import ProgressBar from "./ProgressBar.svelte";

  interface Props {
    games: GameView[];
    selectedId: GameId | null;
    speeds: Speeds;
    /** Opening time of the download window (`HH:MM`), or null when it is off. */
    opensAt: string | null;
    onSelect: (id: GameId) => void;
    onPaste: () => void;
  }

  let { games, selectedId, speeds, opensAt, onSelect, onPaste }: Props = $props();
</script>

<aside aria-label="Library">
  <div class="brand">
    <span class="logo">FITGAL</span>
    <span class="count num">{games.length} {games.length === 1 ? "game" : "games"}</span>
  </div>

  <ul aria-label="Games">
    {#each games as game (game.id)}
      {@const line = gameSidebarLine(game, speeds, opensAt)}
      {@const accent = gameAccent(game)}
      <li>
        <button
          type="button"
          class="entry"
          class:selected={game.id === selectedId}
          class:waiting={line.key === "waiting"}
          aria-current={game.id === selectedId ? "true" : undefined}
          data-game-id={game.id}
          style="--game: {accent}; --tile-edge: var(--st-{line.key})"
          onclick={() => onSelect(game.id)}
        >
          <Cover name={game.name} variant="tile" />
          <span class="text">
            <span class="name" title={game.name}>{game.name}</span>
            <span class="line num">
              <span style="color: var(--st-{line.key}-text)">{line.text}</span>
              {#if line.failedNote}
                <span style="color: var(--st-failed-text)"> · {line.failedNote}</span>
              {/if}
            </span>
            <ProgressBar
              segments={barSegments(game.files)}
              {accent}
              size="thin"
              percent={gamePercent(game.files) * 100}
              label="{game.name} progress"
            />
          </span>
        </button>
      </li>
    {/each}
  </ul>

  <button type="button" class="paste" onclick={onPaste}>
    <span>+ Paste links</span>
    <kbd>Ctrl V</kbd>
  </button>
</aside>

<style>
  aside {
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--bg-sidebar);
    border-right: 1px solid var(--rule);
  }

  .brand {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    padding: var(--sp-4) var(--sp-4) var(--sp-3);
  }

  .logo {
    font-family: var(--font-display);
    font-weight: 700;
    font-size: 20px;
    letter-spacing: 0.08em;
  }

  .count {
    font-size: var(--fs-small);
    color: var(--text-muted);
  }

  ul {
    flex: 1;
    min-height: 0;
    margin: 0;
    padding: 0;
    list-style: none;
    overflow-y: auto;
  }

  .entry {
    position: relative;
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    width: 100%;
    padding: var(--sp-2) var(--sp-4);
    transition: background-color var(--dur-fast) linear;
  }

  .entry:hover {
    background: var(--bg-selected);
  }

  .entry.waiting {
    background: color-mix(in srgb, var(--st-waiting) 10%, transparent);
  }

  /* Selected: a 1px frame in the game edge colour (inset, so the list's scroll clip keeps it). */
  .entry.selected {
    background: var(--bg-selected);
    box-shadow: inset 0 0 0 1px var(--game-edge);
  }

  /* A waiting entry is amber, so its frame is too: never a game-colour edge on amber. */
  .entry.selected.waiting {
    background: color-mix(in srgb, var(--st-waiting) 14%, var(--bg-selected));
    box-shadow: inset 0 0 0 1px var(--st-waiting);
  }

  /* Selection stripe in the game colour; amber on a waiting entry. */
  .entry.selected::before {
    content: "";
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: 3px;
    background: var(--game);
  }

  .entry.selected.waiting::before {
    background: var(--st-waiting);
  }

  /* The cover tile's outline is the game's status colour; dimmer when not selected. */
  .entry :global(.tile) {
    flex: none;
    box-shadow: 0 0 0 1px color-mix(in srgb, var(--tile-edge) 70%, transparent);
  }

  .entry.selected :global(.tile) {
    box-shadow: 0 0 0 1px var(--tile-edge);
  }

  .text {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
    flex: 1;
  }

  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text);
  }

  /* Wraps rather than clipping: "waiting for schedule · Fri 01:26" must keep its time. */
  .line {
    font-size: var(--fs-small);
    overflow-wrap: anywhere;
  }

  .paste {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin: var(--sp-3) var(--sp-4) var(--sp-4);
    padding: var(--sp-3);
    border: 1px dashed var(--text-faint);
    border-radius: var(--radius);
    color: var(--text-muted);
    transition: color var(--dur-fast) linear, border-color var(--dur-fast) linear;
  }

  .paste:hover {
    color: var(--text);
    border-color: var(--text-muted);
  }

  kbd {
    font-family: var(--font-body);
    font-size: var(--fs-small);
    color: var(--text-faint);
  }
</style>
