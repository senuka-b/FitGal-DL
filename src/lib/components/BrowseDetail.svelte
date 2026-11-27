<!-- One FitGirl post opened for reading: cover and facts beside the title, the
     Download button, the post's text, its screenshots and the file names.
     Everything from the post is shown as text nodes, never as HTML. -->
<script lang="ts">
  import { onMount } from "svelte";
  import type { Block, PostDetail, Run } from "../api";
  import { browseStore as store } from "../browse.svelte";
  import { canDownload, factRows } from "../browse";
  import { gameAccent } from "../color";
  import { whenVisible } from "../visible";
  import Cover from "./Cover.svelte";

  interface Props {
    /** The post once it arrived; `null` while it is being fetched. */
    detail: PostDetail | null;
    onBack: () => void;
    /** Opens the add dialog with this post's address. */
    onDownload: (url: string) => void;
  }

  let { detail, onBack, onDownload }: Props = $props();

  const accent = $derived(gameAccent({ name: detail?.card.title ?? "" }));
  const facts = $derived(detail ? factRows(detail.card) : []);
  const cover = $derived(detail?.card.cover ? (store.images[detail.card.cover] ?? null) : null);
  /** The repack size, with a leading `from` split off to show on its own line. */
  const size = $derived.by(() => {
    const text = detail?.card.repack_size;
    if (!text) return null;
    const match = /^from\s+(.+)$/i.exec(text);
    return match ? { from: true, text: match[1] } : { from: false, text };
  });

  let back: HTMLButtonElement | undefined = $state();

  onMount(() => back?.focus());

  $effect(() => {
    const url = detail?.card.cover;
    if (url) void store.image(url);
  });
</script>

{#snippet runs(list: Run[])}{#each list as run}{#if run.bold}<strong>{run.text}</strong>{:else}{run.text}{/if}{/each}{/snippet}

{#snippet blocks(list: Block[])}
  {#each list as block}
    {#if block.kind === "paragraph"}
      <p class="para">{@render runs(block.runs)}</p>
    {:else if block.kind === "list"}
      {#if block.ordered}
        <ol>
          {#each block.items as item}<li>{@render runs(item)}</li>{/each}
        </ol>
      {:else}
        <ul>
          {#each block.items as item}<li>{@render runs(item)}</li>{/each}
        </ul>
      {/if}
    {:else}
      <details class="spoiler">
        <summary>{block.title}</summary>
        {@render blocks(block.blocks)}
      </details>
    {/if}
  {/each}
{/snippet}

<article class="detail" style="--game: {accent}" data-menu="browse-post">
  <div class="bar">
    <button type="button" class="secondary back" bind:this={back} onclick={onBack}>
      <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false">
        <path d="M13 8H3M7.5 3.5L3 8l4.5 4.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square" />
      </svg>
      Back to results
    </button>
  </div>

  {#if detail === null}
    <div class="scroll" aria-busy="true">
      <header class="head" aria-hidden="true">
        <div class="cover ghost"></div>
        <div class="lines">
          <div class="ghost line title"></div>
          <div class="ghost line"></div>
          <div class="ghost line"></div>
          <div class="ghost line"></div>
        </div>
      </header>
      <p class="sr-only" role="status">Opening post…</p>
    </div>
  {:else}
  {@const card = detail.card}
  <div class="scroll">
    <header class="head">
      <div class="cover"><Cover name={card.title} variant="card" src={cover} /></div>
      <div class="info">
        <h1>{card.title}</h1>
        {#if card.date}<p class="date num">{card.date}</p>{/if}
        {#if facts.length > 0}
          <dl class="facts">
            {#each facts as fact (fact.label)}
              <div><dt>{fact.label}</dt><dd>{fact.value}</dd></div>
            {/each}
          </dl>
        {/if}
        {#if canDownload(detail)}
          <div class="buy">
            {#if size}
              <span class="size num">
                {#if size.from}<small>from</small>{/if}
                {size.text}
              </span>
            {/if}
            <button type="button" class="download" onclick={() => onDownload(card.url)}>Download</button>
          </div>
        {:else}
          <p class="nolinks" role="status">
            This post has no FuckingFast links, so it cannot be downloaded here.
          </p>
        {/if}
      </div>
    </header>

    <div class="text">
      {#each detail.sections as section, index (index)}
        <section>
          {#if section.heading}<h2>{section.heading}</h2>{/if}
          {@render blocks(section.blocks)}
        </section>
      {/each}
    </div>

    {#if detail.screenshots.length > 0}
      <section>
        <h2>Screenshots</h2>
        <div class="shots">
          {#each detail.screenshots as url, index (url)}
            {@const data = store.images[url] ?? null}
            <div class="shot" use:whenVisible={() => void store.image(url)}>
              {#if data}
                <img src={data} alt="Screenshot {index + 1}" draggable="false" />
              {:else}
                <Cover name="Screenshot {index + 1}" variant="card" />
                <span class="sr-only">Screenshot {index + 1}</span>
              {/if}
            </div>
          {/each}
        </div>
      </section>
    {/if}

    {#if detail.files.length > 0}
      <div class="text">
        <details class="files">
          <summary>Files ({detail.files.length})</summary>
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <div class="names" role="region" aria-label="File names" tabindex="0">
            <ul>
              {#each detail.files as file, index (index)}<li>{file}</li>{/each}
            </ul>
          </div>
        </details>
      </div>
    {/if}
  </div>
  {/if}
</article>

<style>
  .detail {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;
  }

  .bar {
    padding: var(--sp-4) var(--sp-5) var(--sp-2);
  }

  .bar button {
    min-height: 32px;
  }

  .back {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-2);
  }

  .back svg {
    flex: none;
  }

  .scroll {
    flex: 1;
    min-height: 0;
    padding: var(--sp-3) var(--sp-5) var(--sp-6);
    overflow-y: auto;
    font-family: var(--font-body);
  }

  .head {
    display: flex;
    gap: var(--sp-5);
    align-items: flex-start;
    margin-bottom: var(--sp-5);
  }

  .cover {
    flex: none;
    width: 200px;
    aspect-ratio: 2 / 3;
    background: var(--bg-sidebar);
  }

  .info {
    min-width: 0;
    max-width: 72ch;
  }

  h1 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 32px;
    font-weight: 700;
    letter-spacing: 0.04em;
    line-height: 1.1;
    color: var(--text);
  }

  .date {
    margin: var(--sp-1) 0 var(--sp-3);
    font-size: var(--fs-small);
    color: var(--text-muted);
  }

  .facts {
    display: grid;
    gap: var(--sp-1);
    margin: 0 0 var(--sp-4);
  }

  .facts div {
    display: flex;
    gap: var(--sp-3);
  }

  dt {
    flex: none;
    width: 7.5em;
    color: var(--text-muted);
  }

  dd {
    margin: 0;
    min-width: 0;
    color: var(--text);
  }

  .buy {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--sp-4);
  }

  .size {
    display: flex;
    flex-direction: column;
    font-family: var(--font-display);
    font-size: 24px;
    font-weight: 700;
    letter-spacing: 0.04em;
    line-height: 1.1;
    color: var(--text);
  }

  .size small {
    font-size: var(--fs-small);
    font-weight: 400;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--text-muted);
  }

  .download {
    min-height: 40px;
    padding: var(--sp-2) var(--sp-5);
    border-radius: var(--radius);
    font-family: var(--font-display);
    font-size: 16px;
    font-weight: 700;
    letter-spacing: 0.12em;
    text-transform: uppercase;
    color: var(--bg);
    background: var(--game);
  }

  /* Header placeholder while the post is fetched: a soft highlight sweeps across. */
  .ghost {
    position: relative;
    overflow: hidden;
    background: var(--bg-selected);
  }

  .ghost::after {
    content: "";
    position: absolute;
    inset: 0;
    background: linear-gradient(
      100deg,
      transparent 30%,
      color-mix(in srgb, var(--text) 8%, transparent) 50%,
      transparent 70%
    );
    transform: translateX(-100%);
    animation: shimmer 1.2s linear infinite;
  }

  @keyframes shimmer {
    to {
      transform: translateX(100%);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .ghost::after {
      animation: none;
      display: none;
    }
  }

  .lines {
    display: grid;
    gap: var(--sp-3);
  }

  .line {
    height: 14px;
    max-width: 40ch;
  }

  .line.title {
    height: 32px;
    max-width: 28ch;
  }

  .nolinks {
    margin: 0;
    color: var(--st-failed-text);
  }

  .text {
    max-width: 72ch;
  }

  h2 {
    margin: var(--sp-5) 0 var(--sp-2);
    font-family: var(--font-display);
    font-size: 20px;
    font-weight: 700;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text);
  }

  .para {
    margin: 0 0 var(--sp-3);
    white-space: pre-line;
    line-height: 1.55;
    color: var(--text);
  }

  ol,
  ul {
    margin: 0 0 var(--sp-3);
    padding-left: 1.4em;
    line-height: 1.55;
  }

  strong {
    font-weight: 600;
  }

  summary {
    min-height: 32px;
    padding: var(--sp-1) 0;
    cursor: pointer;
    color: var(--text);
  }

  .spoiler {
    margin: 0 0 var(--sp-3);
    padding-left: var(--sp-3);
    border-left: 2px solid var(--game-faint);
  }

  .shots {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-3);
    margin: 0 0 var(--sp-5);
  }

  .shot {
    position: relative;
    width: 200px;
    aspect-ratio: 16 / 9;
    overflow: hidden;
    background: var(--bg-sidebar);
  }

  .shot img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .shot :global(.cover) {
    position: absolute;
    inset: 0;
  }

  .names {
    max-height: 320px;
    padding: var(--sp-2) var(--sp-3);
    overflow-y: auto;
    border: 1px solid var(--rule-strong);
    font-size: var(--fs-small);
    overflow-wrap: anywhere;
  }

  .names ul {
    margin: 0;
    padding: 0 0 0 1.8em;
  }
</style>
