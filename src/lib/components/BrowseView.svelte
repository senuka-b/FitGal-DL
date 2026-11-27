<!-- The Browse view: a search box over a grid of FitGirl posts (the latest ones
     until a search is made) and, once a card is opened, that post for reading.
     The results stay mounted while a post is open, so the scroll position and
     the focused card survive going back. -->
<script lang="ts">
  import { onMount, tick } from "svelte";
  import { browseStore as store } from "../browse.svelte";
  import { statusLine } from "../browse";
  import BrowseCard from "./BrowseCard.svelte";
  import BrowseDetail from "./BrowseDetail.svelte";

  interface Props {
    /** Opens the add dialog with a post's address. */
    onDownload: (url: string) => void;
  }

  let { onDownload }: Props = $props();

  const SKELETONS = 8;
  /** The card that opened the post, so focus can return to it. */
  let lastOpened: string | null = null;
  let hadDetail = false;

  onMount(() => {
    store.retryFailedImages();
    store.open();
  });

  // Back from a post: focus returns to the card that opened it.
  $effect(() => {
    const open = store.detail !== null;
    if (hadDetail && !open && lastOpened !== null) {
      const url = lastOpened;
      void tick().then(() => {
        for (const button of document.querySelectorAll<HTMLElement>("[data-post]")) {
          if (button.dataset.post === url) button.focus();
        }
      });
    }
    hadDetail = open;
  });

  function openPost(url: string): void {
    lastOpened = url;
    void store.openPost(url);
  }

  function submit(event: SubmitEvent): void {
    event.preventDefault();
    store.search(store.draft);
  }

  const status = $derived(
    store.opening
      ? "Opening post…"
      : statusLine({
          query: store.query,
          total: store.total,
          loading: store.loading,
          error: store.error,
        }),
  );
  const empty = $derived(
    store.error === "" &&
      store.page > 0 &&
      store.hits.length === 0 &&
      !store.loading &&
      !store.canLoadMore,
  );
</script>

<section class="browse" aria-label="Browse FitGirl repacks">
  {#if store.detail}
    <BrowseDetail detail={store.detail} onBack={() => store.closePost()} {onDownload} />
  {/if}

  <div class="results" hidden={store.detail !== null}>
    <form class="search" role="search" onsubmit={submit}>
      <input
        type="text"
        bind:value={store.draft}
        placeholder="Search FitGirl repacks"
        aria-label="Search FitGirl repacks"
        autocomplete="off"
        spellcheck="false"
      />
      <button type="submit" class="secondary" disabled={store.loading}>Search</button>
    </form>

    <p class="status num" role="status">{status}</p>
    {#if store.openError}
      <p class="problem" role="alert">{store.openError}</p>
    {/if}

    <div class="scroll">
      {#if store.loading && store.hits.length === 0}
        <div class="grid" aria-busy="true">
          {#each { length: SKELETONS } as _, index (index)}
            <div class="skeleton" aria-hidden="true">
              <div class="media"></div>
              <div class="strip"><span></span><span></span></div>
            </div>
          {/each}
        </div>
      {:else if store.error && store.hits.length === 0}
        <div class="note">
          <p class="problem" role="alert">{store.error}</p>
          <button type="button" class="secondary" onclick={() => store.retry()}>Try again</button>
        </div>
      {:else if empty}
        <div class="note">
          <p>{store.query === "" ? "Nothing new right now." : `Nothing found for "${store.query}".`}</p>
        </div>
      {:else}
        <div class="grid" aria-busy={store.loading}>
          {#each store.hits as card (card.url)}
            <BrowseCard
              {card}
              image={card.cover ? (store.images[card.cover] ?? null) : null}
              onVisible={() => card.cover && void store.image(card.cover)}
              onOpen={openPost}
            />
          {/each}
        </div>
        {#if store.error}
          <div class="foot">
            <p class="problem" role="alert">{store.error}</p>
            <button type="button" class="secondary" onclick={() => store.retry()}>Try again</button>
          </div>
        {:else if store.canLoadMore}
          <div class="foot">
            <button
              type="button"
              class="secondary"
              disabled={store.loading}
              onclick={() => store.loadMore()}
            >
              {store.loading ? "Loading…" : "Load more"}
            </button>
          </div>
        {/if}
      {/if}
    </div>
  </div>
</section>

<style>
  .browse {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;
  }

  .results {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;
  }

  .results[hidden] {
    display: none;
  }

  .search {
    display: flex;
    gap: var(--sp-2);
    padding: var(--sp-4) var(--sp-5) var(--sp-2);
  }

  .search input {
    flex: 1;
    min-width: 0;
    max-width: 480px;
    min-height: 32px;
    padding: var(--sp-1) var(--sp-3);
    border: 1px solid var(--game-edge);
    border-radius: var(--radius);
    background: var(--bg-sidebar);
    color: var(--text);
    font: inherit;
  }

  .search input::placeholder {
    color: var(--text-faint);
  }

  .search button,
  .foot button,
  .note button {
    min-height: 32px;
  }

  .status {
    margin: 0;
    padding: 0 var(--sp-5) var(--sp-2);
    font-size: var(--fs-small);
    color: var(--text-muted);
  }

  .problem {
    margin: 0;
    padding: 0 var(--sp-5) var(--sp-2);
    color: var(--st-failed-text);
  }

  .note .problem {
    padding: 0;
  }

  .scroll {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;
    overflow-y: auto;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(168px, 1fr));
    align-content: start;
    gap: var(--sp-4);
    padding: var(--sp-5);
  }

  .foot,
  .note {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--sp-3);
    padding: var(--sp-3) var(--sp-5) var(--sp-5);
  }

  .note {
    padding-top: var(--sp-6);
  }

  .note p:not(.problem) {
    margin: 0;
    color: var(--text-muted);
  }

  .foot .problem {
    padding: 0;
  }

  /* Placeholder cards: the same 2:3 cover and strip, flat, no shimmer. */
  .skeleton {
    background: var(--bg-sidebar);
  }

  .skeleton .media {
    aspect-ratio: 2 / 3;
    background: var(--bg-selected);
  }

  .skeleton .strip {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
    padding: var(--sp-3);
  }

  .skeleton .strip span {
    height: 10px;
    background: var(--bg-selected);
  }

  .skeleton .strip span:last-child {
    width: 60%;
  }
</style>
