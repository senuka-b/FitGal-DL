<!-- The Browse view: a search box over a grid of FitGirl posts (the latest ones
     until a search is made) and, once a card is opened, that post for reading.
     The results stay mounted while a post is open, so the scroll position and
     the focused card survive going back. -->
<script lang="ts">
  import { onMount, tick } from "svelte";
  import { browseStore as store } from "../browse.svelte";
  import { nextTab, statusLine, TAB_TITLES, type BrowseTab } from "../browse";
  import BrowseCard from "./BrowseCard.svelte";
  import BrowseDetail from "./BrowseDetail.svelte";

  interface Props {
    /** Opens the add dialog with a post's address. */
    onDownload: (url: string) => void;
  }

  let { onDownload }: Props = $props();

  const SKELETONS = 8;
  const MORE_SKELETONS = 4;
  let scroller: HTMLElement | undefined = $state();
  /** The card that opened the post, so focus can return to it. */
  let lastOpened: string | null = null;
  let hadDetail = false;

  onMount(() => {
    store.retryFailedImages();
    store.open();
  });

  // Back from a post: focus returns to the card that opened it.
  $effect(() => {
    const open = store.detail !== null || store.opening;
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
    void switching(() => store.search(store.draft), true);
  }

  const tabs = $derived<BrowseTab[]>([
    "latest",
    "today",
    "week",
    "month",
    "year",
    ...(store.query === "" ? [] : (["results"] as const)),
  ]);

  const status = $derived(
    statusLine({
      tab: store.tab,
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
  const loadingMore = $derived(store.loading && store.hits.length > 0);

  /** Runs `change` (a tab switch), saving this tab's scroll position and restoring the next one's. */
  async function switching(change: () => void, fresh = false): Promise<void> {
    if (scroller) store.scrollTop = scroller.scrollTop;
    change();
    await tick();
    if (scroller) scroller.scrollTop = fresh ? 0 : store.scrollTop;
  }

  function pick(tab: BrowseTab): void {
    if (tab !== store.tab) void switching(() => store.selectTab(tab));
  }

  function tabKey(event: KeyboardEvent): void {
    const target = nextTab(tabs, store.tab, event.key);
    if (target === null) return;
    event.preventDefault();
    pick(target);
    void tick().then(() => document.querySelector<HTMLElement>(`[data-tab="${target}"]`)?.focus());
  }
</script>

{#snippet skeleton()}
  <div class="skeleton" aria-hidden="true">
    <div class="media"></div>
    <div class="strip"><span></span><span></span></div>
  </div>
{/snippet}
<section class="browse" aria-label="Browse FitGirl repacks">
  {#if store.detail || store.opening}
    <BrowseDetail detail={store.detail} onBack={() => store.closePost()} {onDownload} />
  {/if}

  <div class="results" hidden={store.detail !== null || store.opening}>
    <div class="bar">
      <div class="tabs" role="tablist" aria-label="Browse lists">
        {#each tabs as tab (tab)}
          {#snippet button()}
            <button
              type="button"
              role="tab"
              class="tab"
              data-tab={tab}
              aria-selected={store.tab === tab}
              tabindex={store.tab === tab ? 0 : -1}
              onclick={() => pick(tab)}
              onkeydown={tabKey}
            >
              {tab === "results" ? "RESULTS" : TAB_TITLES[tab]}
            </button>
          {/snippet}
          {#if tab === "results"}
            <span class="rtab">
              {@render button()}
              <button
                type="button"
                class="close"
                aria-label="Close search results"
                onclick={() => void switching(() => store.clearSearch())}
              >
                <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true" focusable="false">
                  <path d="M3.5 3.5l9 9M12.5 3.5l-9 9" fill="none" stroke="currentColor" stroke-width="1.5" />
                </svg>
              </button>
            </span>
          {:else}
            {@render button()}
          {/if}
        {/each}
      </div>
      <form class="search" role="search" onsubmit={submit}>
        <input
          type="text"
          bind:value={store.draft}
          placeholder="Search FitGirl repacks"
          aria-label="Search FitGirl repacks"
          autocomplete="off"
          spellcheck="false"
        />
        <button type="submit" class="secondary">Search</button>
      </form>
    </div>

    <p class="status num" role="status">{status}</p>
    {#if store.openError}
      <p class="problem" role="alert">{store.openError}</p>
    {/if}

    <div class="scroll" role="tabpanel" aria-label={status} bind:this={scroller}>
      {#if store.loading && store.hits.length === 0}
        <div class="grid" aria-busy="true">
          {#each { length: SKELETONS } as _, index (index)}
            {@render skeleton()}
          {/each}
        </div>
      {:else if store.error && store.hits.length === 0}
        <div class="note">
          <p class="problem" role="alert">{store.error}</p>
          <button type="button" class="secondary" onclick={() => store.retry()}>Try again</button>
        </div>
      {:else if empty}
        <div class="note">
          <p>
            {store.tab === "results"
              ? `Nothing found for "${store.query}".`
              : "This list is empty right now."}
          </p>
        </div>
      {:else}
        <div class="grid" aria-busy={store.loading}>
          {#each store.hits as { rank, card } (card.url)}
            <BrowseCard
              {card}
              {rank}
              image={card.cover ? (store.images[card.cover] ?? null) : null}
              onVisible={() => card.cover && void store.image(card.cover)}
              onOpen={openPost}
            />
          {/each}
          {#if loadingMore}
            {#each { length: MORE_SKELETONS } as _, index (index)}
              {@render skeleton()}
            {/each}
          {/if}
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

  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--sp-2) var(--sp-5);
    padding: var(--sp-4) var(--sp-5) var(--sp-2);
  }

  .bar .tabs {
    flex-wrap: wrap;
    gap: var(--sp-2) var(--sp-4);
  }

  .rtab {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-1);
  }

  .close {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    color: var(--text-muted);
  }

  .close:hover {
    color: var(--text);
  }

  .search {
    display: flex;
    flex: 1;
    gap: var(--sp-2);
    justify-content: flex-end;
    min-width: 240px;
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

  /* Placeholder cards: the same 2:3 cover and strip, with a soft highlight
     sweeping across them. */
  .skeleton {
    position: relative;
    overflow: hidden;
    background: var(--bg-sidebar);
  }

  .skeleton::after {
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
    .skeleton::after {
      animation: none;
      display: none;
    }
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
