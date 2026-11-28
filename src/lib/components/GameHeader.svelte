<!-- A game's header in the add dialogs: its cover, title and a facts line (sizes
     and file count). The cover is requested once the header scrolls into view;
     without a post card the generated cover is drawn. -->
<script lang="ts">
  import type { PostCard } from "../api";
  import { browseStore } from "../browse.svelte";
  import { factsLine } from "../size";
  import { whenVisible } from "../visible";
  import Cover from "./Cover.svelte";

  interface Props {
    /** The post's card, or `null` when the game has no post page. */
    card: PostCard | null;
    /** The name shown as the title. */
    title: string;
    /** How many files the game holds. */
    files: number;
  }

  let { card, title, files }: Props = $props();

  const image = $derived(card?.cover ? (browseStore.images[card.cover] ?? null) : null);
  const loading = $derived(!!card?.cover && browseStore.imageLoading(card.cover));

  function load(): void {
    if (card?.cover) void browseStore.image(card.cover);
  }
</script>

<div class="header" use:whenVisible={load}>
  <div class="thumb"><Cover name={title} variant="card" src={image} {loading} /></div>
  <div class="text">
    <h3>{title}</h3>
    <p>{factsLine(card, files)}</p>
  </div>
</div>

<style>
  .header {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    min-width: 0;
  }

  .thumb {
    position: relative;
    flex: none;
    width: 56px;
    aspect-ratio: 2 / 3;
    overflow: hidden;
  }

  .text {
    min-width: 0;
  }

  h3 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 18px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    overflow-wrap: anywhere;
  }

  p {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--fs-small);
    overflow-wrap: anywhere;
  }
</style>
