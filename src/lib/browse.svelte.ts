// The Browse view's state: one set of results per tab, the opened post and fetched images.
// It lives for the whole app run, so leaving and re-entering the view keeps it.

import * as api from "./api";
import { SvelteSet } from "svelte/reactivity";
import type { PostDetail, TopList } from "./api";
import {
  hasMore,
  ImageQueue,
  mergeRankedHits,
  withoutFailed,
  type BrowseTab,
  type RankedHit,
} from "./browse";

/** What one tab shows: its cards so far, paging, and the last load's outcome. */
class TabState {
  hits = $state<RankedHit[]>([]);
  page = $state(0);
  totalPages = $state(0);
  total = $state(0);
  loading = $state(false);
  /** Why the last load failed; empty when it did not. */
  error = $state("");
  /** Where the tab's list was scrolled to when it was left. */
  scrollTop = 0;
  /** True once page 1 was asked for, so a tab loads once per app run. */
  started = false;
  /** Bumped by every load or reset; an older answer arriving late is dropped. */
  generation = 0;

  /** Forgets everything and drops any answer still on its way. */
  reset(): void {
    this.generation++;
    this.hits = [];
    this.page = 0;
    this.totalPages = 0;
    this.total = 0;
    this.loading = false;
    this.error = "";
    this.scrollTop = 0;
    this.started = false;
  }
}

class BrowseStore {
  /** What the search box holds; applied only by `search()`. */
  draft = $state("");
  /** The query the results tab is for. */
  query = $state("");
  /** The tab being shown. */
  tab = $state<BrowseTab>("latest");
  /** True while a post is being fetched. */
  opening = $state(false);
  /** Why the last post fetch failed. */
  openError = $state("");
  /** The post being read, if any. */
  detail = $state<PostDetail | null>(null);
  /** Image data URLs by address; `null` marks a failed load. */
  images = $state<Record<string, string | null>>({});
  /** Addresses whose image is being fetched right now; reactive so a cover can shimmer. */
  private readonly loadingImages = new SvelteSet<string>();

  private readonly tabs: Record<BrowseTab, TabState> = {
    latest: new TabState(),
    today: new TabState(),
    week: new TabState(),
    month: new TabState(),
    year: new TabState(),
    results: new TabState(),
  };
  /** The tab to go back to when the search is closed. */
  private previous: BrowseTab = "latest";
  private openCount = 0;
  private readonly queue = new ImageQueue((url) => api.browseImage(url), 3);

  /** The state of the tab being shown. */
  private get current(): TabState {
    return this.tabs[this.tab];
  }

  get hits(): RankedHit[] {
    return this.current.hits;
  }
  get page(): number {
    return this.current.page;
  }
  get totalPages(): number {
    return this.current.totalPages;
  }
  get total(): number {
    return this.current.total;
  }
  get loading(): boolean {
    return this.current.loading;
  }
  get error(): string {
    return this.current.error;
  }
  /** Where the current tab's list was scrolled to. */
  get scrollTop(): number {
    return this.current.scrollTop;
  }
  set scrollTop(value: number) {
    this.current.scrollTop = value;
  }

  get canLoadMore(): boolean {
    return hasMore(this.page, this.totalPages);
  }

  /** Called when the view opens: loads the tab shown (the latest posts at first). */
  open(): void {
    this.selectTab(this.tab);
  }

  /** Shows `tab`, loading its first page the first time it is shown. */
  selectTab(tab: BrowseTab): void {
    this.tab = tab;
    if (!this.current.started) void this.load(tab, 1);
  }

  /** Searches for `query` on the results tab, remembering the tab it was opened from. */
  search(query: string): void {
    const text = query.trim();
    if (text === "") return;
    if (this.tab !== "results") this.previous = this.tab;
    this.query = text;
    this.draft = text;
    this.closePost();
    this.tabs.results.reset();
    this.tab = "results";
    void this.load("results", 1);
  }

  /** Closes the results tab and goes back to the tab the search was opened from. */
  clearSearch(): void {
    this.tabs.results.reset();
    this.query = "";
    this.draft = "";
    if (this.tab === "results") this.selectTab(this.previous);
  }

  /** Tries the current tab again after an error. */
  retry(): void {
    if (this.loading) return;
    void this.load(this.tab, this.hits.length === 0 ? 1 : this.page + 1);
  }

  /** Appends the next page of the current tab. */
  loadMore(): void {
    if (this.loading || !this.canLoadMore) return;
    void this.load(this.tab, this.page + 1);
  }

  private async fetchPage(
    tab: BrowseTab,
    query: string,
    page: number,
  ): Promise<{ hits: RankedHit[]; page: number; total_pages: number; total: number }> {
    if (tab === "latest" || tab === "results") {
      const result = await api.browseSearch(tab === "latest" ? "" : query, page);
      return { ...result, hits: result.hits.map((card) => ({ rank: null, card })) };
    }
    const list: TopList = tab;
    return api.browseList(list, page);
  }

  private async load(tab: BrowseTab, page: number): Promise<void> {
    const state = this.tabs[tab];
    const mine = ++state.generation;
    state.started = true;
    state.loading = true;
    state.error = "";
    if (page === 1) {
      state.hits = [];
      state.page = 0;
      state.totalPages = 0;
      state.total = 0;
    }
    try {
      const result = await this.fetchPage(tab, this.query, page);
      if (mine !== state.generation) return;
      state.hits = page === 1 ? mergeRankedHits([], result.hits) : mergeRankedHits(state.hits, result.hits);
      state.page = result.page;
      state.totalPages = result.total_pages;
      state.total = result.total;
    } catch (failure) {
      if (mine !== state.generation) return;
      state.error = api.errorMessage(failure);
    } finally {
      if (mine === state.generation) state.loading = false;
    }
  }

  /** Opens a post for reading. */
  async openPost(url: string): Promise<void> {
    const mine = ++this.openCount;
    this.opening = true;
    this.openError = "";
    try {
      const detail = await api.browsePost(url);
      if (mine === this.openCount) this.detail = detail;
    } catch (failure) {
      if (mine === this.openCount) this.openError = api.errorMessage(failure);
    } finally {
      if (mine === this.openCount) this.opening = false;
    }
  }

  /** Back to the results. */
  closePost(): void {
    this.openCount++;
    this.detail = null;
    this.opening = false;
    this.openError = "";
  }

  /** True while the image at `url` is being fetched. */
  imageLoading(url: string): boolean {
    return this.loadingImages.has(url);
  }

  /** Fetches an image through the shared queue; a failure leaves `null`. */
  async image(url: string): Promise<void> {
    if (url in this.images) return;
    this.loadingImages.add(url);
    try {
      this.images[url] = await this.queue.request(url);
    } finally {
      this.loadingImages.delete(url);
    }
  }

  /** Forgets failed image loads so the cards ask for them again. */
  retryFailedImages(): void {
    this.queue.reset();
    this.images = withoutFailed(this.images);
  }
}

export const browseStore = new BrowseStore();
