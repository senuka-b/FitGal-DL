<!-- One Dashboard card: the cover in 2:3 portrait, a play button that rises from
     the bottom edge, and a strip with the name and the one-line status.
     The name button covers the whole card (it opens the game); the play button
     sits above it, so they never nest. In select mode the same button ticks the
     card instead (Enter, Space and Shift-click included), and Play and the lift go. -->
<script lang="ts">
  import * as api from "../api";
  import type { GameId, GameView } from "../api";
  import { gameAccent } from "../color";
  import type { DashboardCard } from "../dashboard";
  import { staggerDelayMs } from "../motion";
  import { coverLoading } from "../library.svelte";
  import type { Run } from "../ui";
  import Cover from "./Cover.svelte";

  interface Props {
    card: DashboardCard;
    game: GameView;
    /** The cover image as a data URL; none draws the generated cover. */
    cover: string | null;
    index: number;
    run: Run;
    onOpen: (id: GameId) => void;
    /** The game selected in the library gets the colour stripe on top. */
    selected?: boolean;
    /** Select mode: the card shows a box and a click ticks it instead of opening the game. */
    selecting?: boolean;
    /** Whether the card is ticked; only drawn in select mode. */
    ticked?: boolean;
    /** The card was clicked in select mode; `shift` extends the range. */
    onTick?: (id: GameId, shift: boolean) => void;
  }

  let {
    card,
    game,
    cover,
    index,
    run,
    onOpen,
    selected = false,
    selecting = false,
    ticked = false,
    onTick,
  }: Props = $props();

  const accent = $derived(gameAccent(game));
  const badgeColor = $derived(
    card.tone === "amber"
      ? "var(--st-waiting-text)"
      : card.tone === "error"
        ? "var(--st-failed-text)"
        : "var(--text-muted)",
  );
</script>

<article
  data-menu="game"
  data-menu-id={card.id}
  class="card fade-up {card.kind}"
  class:selected
  class:selecting
  class:ticked={selecting && ticked}
  style="--game: {accent}; --delay: {staggerDelayMs(index)}ms"
>
  <div class="media">
    <Cover name={card.name} variant="card" src={cover} loading={coverLoading(card.id)} />
    {#if selecting}
      <span class="box" aria-hidden="true">
        {#if ticked}
          <svg viewBox="0 0 12 12" width="12" height="12" focusable="false" aria-hidden="true">
            <path d="M2 6.5 L5 9.5 L10 3" fill="none" stroke="currentColor" stroke-width="2" />
          </svg>
        {/if}
      </span>
    {:else if card.kind !== "locked"}
      <button
        type="button"
        class="play"
        disabled={card.kind === "playing"}
        onclick={() => run(() => api.libraryPlay(card.id))}
      >
        {card.kind === "playing" ? "PLAYING" : "PLAY"}
      </button>
    {/if}
  </div>
  {#if card.percent !== null}
    <div class="bar" aria-hidden="true"><span style="width: {card.percent}%"></span></div>
  {/if}
  <div class="strip">
    <button
      type="button"
      class="open"
      title={card.name}
      aria-describedby={card.error ? `error-${card.id}` : undefined}
      aria-pressed={selecting ? ticked : undefined}
      onclick={(event) => (selecting ? onTick?.(card.id, event.shiftKey) : onOpen(card.id))}
    >
      <span class="name">{card.name}</span>
    </button>
    <span class="badge num" style="color: {badgeColor}">{card.badge}</span>
    {#if card.error}
      <span class="error" id="error-{card.id}" title={card.error}>{card.error}</span>
    {/if}
  </div>
</article>

<style>
  .card {
    position: relative;
    display: flex;
    flex-direction: column;
    min-width: 0;
    background: color-mix(in srgb, var(--game) 22%, var(--bg-sidebar));
    transition:
      transform var(--dur-slow) var(--ease-out),
      box-shadow var(--dur-slow) var(--ease-out);
  }

  /* The selected game's stripe, like the sidebar selection. */
  .card.selected::before {
    content: "";
    position: absolute;
    left: 0;
    right: 0;
    top: 0;
    height: 2px;
    z-index: 3;
    background: var(--game);
  }

  .card.locked {
    opacity: 0.55;
  }

  .media {
    position: relative;
    aspect-ratio: 2 / 3;
    overflow: hidden;
    background: var(--bg-sidebar);
  }

  .media :global(.cover) {
    position: absolute;
    inset: 0;
  }

  .media :global(.cover img),
  .media :global(.cover svg) {
    width: 100%;
    height: 100%;
    transition: transform var(--dur-slow) var(--ease-out);
  }

  .bar {
    height: 2px;
    background: var(--rule);
  }

  .bar span {
    display: block;
    height: 100%;
    background: var(--game);
  }

  .strip {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    padding: var(--sp-2) var(--sp-3) var(--sp-3);
  }

  /* The name button is stretched over the whole card by its ::after. */
  .open {
    display: block;
    min-height: 32px;
    min-width: 0;
    width: 100%;
    margin: calc(var(--sp-1) * -1) 0 calc(var(--sp-2) * -1);
    padding: var(--sp-1) 0;
  }

  .open::after {
    content: "";
    position: absolute;
    inset: 0;
    z-index: 1;
  }

  /* The ring is drawn around the card, where the stretched button reaches. */
  .open:focus-visible {
    outline-color: transparent;
  }

  .card:has(.open:focus-visible) {
    outline: 2px solid var(--focus);
    outline-offset: 2px;
  }

  .name {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--font-display);
    font-size: 17px;
    font-weight: 700;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text);
  }

  .badge,
  .error {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--fs-small);
  }

  .error {
    position: relative;
    z-index: 2;
    color: var(--st-failed-text);
  }

  .play {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    z-index: 2;
    min-height: 40px;
    padding: var(--sp-2) var(--sp-3);
    text-align: center;
    font-family: var(--font-display);
    font-size: 16px;
    font-weight: 700;
    letter-spacing: 0.12em;
    color: var(--bg);
    background: var(--game);
    opacity: 0;
    transform: translateY(100%);
    transition:
      transform var(--dur-slow) var(--ease-out),
      opacity var(--dur-slow) var(--ease-out);
  }

  /* Inset: .media clips anything drawn outside the button. */
  .play:focus-visible {
    outline-offset: -4px;
  }

  .play:disabled {
    color: var(--text);
    background: color-mix(in srgb, var(--game) 40%, var(--bg-sidebar));
  }

  .card:not(.locked):not(.selecting):hover,
  .card:not(.locked):not(.selecting):focus-within {
    transform: translateY(-4px);
    box-shadow:
      0 0 0 1px var(--game-edge),
      0 8px 24px color-mix(in srgb, var(--game) 25%, transparent);
  }

  .card:not(.locked):not(.selecting):hover :global(.cover img),
  .card:not(.locked):not(.selecting):focus-within :global(.cover img) {
    transform: scale(1.04);
  }

  .card:hover .play,
  .card:focus-within .play {
    opacity: 1;
    transform: none;
  }

  .card.locked .open {
    cursor: default;
  }

  /* Select mode: no lift, no text selection while Shift-clicking a range. */
  .card.selecting {
    user-select: none;
  }

  .card.selecting .open {
    cursor: pointer;
  }

  .card.ticked {
    box-shadow: 0 0 0 2px var(--text);
  }

  /* The 20 px tick box at the cover's top-left. Clicks pass through to the stretched button. */
  .box {
    position: absolute;
    left: var(--sp-2);
    top: var(--sp-2);
    z-index: 2;
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    border: 2px solid var(--text);
    border-radius: 2px;
    background: color-mix(in srgb, var(--bg) 70%, transparent);
    color: var(--bg);
    pointer-events: none;
  }

  .card.ticked .box {
    background: var(--text);
  }

  @media (hover: none), (prefers-reduced-motion: reduce) {
    .play {
      opacity: 1;
      transform: none;
    }
  }
</style>
