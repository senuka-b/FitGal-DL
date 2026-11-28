<!-- One Browse card: the post's cover in 2:3 portrait, a VIEW bar that rises from
     the bottom edge, and a strip with the title and a one-line summary.
     The title button covers the whole card, so the card is a single tab stop.
     The cover image is requested once the card scrolls into view. -->
<script lang="ts">
  import type { PostCard } from "../api";
  import { cardMeta } from "../browse";
  import { gameAccent } from "../color";
  import { whenVisible } from "../visible";
  import Cover from "./Cover.svelte";

  interface Props {
    card: PostCard;
    /** Its place in a top list; `null` outside the lists. */
    rank: number | null;
    /** The cover image as a data URL; none draws the generated cover. */
    image: string | null;
    /** True while the cover image is being fetched; the generated cover shimmers. */
    loading: boolean;
    /** Called once when the card first scrolls into view. */
    onVisible: () => void;
    onOpen: (url: string) => void;
  }

  let { card, rank, image, loading, onVisible, onOpen }: Props = $props();

  const accent = $derived(gameAccent({ name: card.title }));
  const meta = $derived(cardMeta(card));
</script>

<article
  class="card"
  style="--game: {accent}"
  data-menu="browse-card"
  data-menu-id={card.url}
  use:whenVisible={onVisible}
>
  <div class="media">
    <Cover name={card.title} variant="card" src={image} {loading} />
    {#if rank !== null}<span class="chip rank num">#{rank}</span>{/if}
    {#if card.repack_size}<span class="chip size num">{card.repack_size}</span>{/if}
    <span class="view" aria-hidden="true">VIEW</span>
  </div>
  <div class="strip">
    <button
      type="button"
      class="open"
      data-post={card.url}
      title={card.title}
      onclick={() => onOpen(card.url)}
    >
      <span class="name">{card.title}</span>
    </button>
    {#if meta}
      <span class="meta num">{meta}</span>
    {/if}
    {#if card.company}
      <span class="meta">{card.company}</span>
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

  .strip {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    padding: var(--sp-2) var(--sp-3) var(--sp-3);
  }

  /* The title button is stretched over the whole card by its ::after. */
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
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
    font-family: var(--font-display);
    font-size: 17px;
    font-weight: 700;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    text-align: left;
    color: var(--text);
  }

  .meta {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--fs-small);
    color: var(--text-muted);
  }

  .view {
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
    line-height: 24px;
    color: var(--bg);
    background: var(--game);
    opacity: 0;
    transform: translateY(100%);
    transition:
      transform var(--dur-slow) var(--ease-out),
      opacity var(--dur-slow) var(--ease-out);
    pointer-events: none;
  }

  .chip {
    position: absolute;
    left: var(--sp-2);
    z-index: 3;
    padding: 2px var(--sp-2);
    background: var(--bg);
    color: var(--text);
    font-size: var(--fs-small);
    line-height: 1.4;
    font-variant-numeric: tabular-nums;
    pointer-events: none;
  }

  .rank {
    top: var(--sp-2);
    font-family: var(--font-display);
    font-weight: 700;
    letter-spacing: 0.06em;
  }

  .size {
    bottom: var(--sp-2);
    transition: bottom var(--dur-slow) var(--ease-out);
  }

  .card:hover,
  .card:focus-within {
    transform: translateY(-4px);
    box-shadow:
      0 0 0 1px var(--game-edge),
      0 8px 24px color-mix(in srgb, var(--game) 25%, transparent);
  }

  .card:hover :global(.cover img),
  .card:focus-within :global(.cover img) {
    transform: scale(1.04);
  }

  .card:hover .view,
  .card:focus-within .view {
    opacity: 1;
    transform: none;
  }

  .card:hover .size,
  .card:focus-within .size {
    bottom: calc(40px + var(--sp-2));
  }

  @media (hover: none), (prefers-reduced-motion: reduce) {
    .view {
      opacity: 1;
      transform: none;
    }

    .size {
      bottom: calc(40px + var(--sp-2));
    }

    .card:hover,
    .card:focus-within {
      transform: none;
    }

    .card:hover :global(.cover img),
    .card:focus-within :global(.cover img) {
      transform: none;
    }
  }
</style>
