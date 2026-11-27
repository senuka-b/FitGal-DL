// The Browse view's state: search results, the opened post and fetched images.
// It lives for the whole app run, so leaving and re-entering the view keeps it.

import * as api from "./api";
import type { PostCard, PostDetail } from "./api";
import { hasMore, ImageQueue, mergeHits, withoutFailed } from "./browse";

class BrowseStore {
  /** What the search box holds; applied only by `search()`. */
  draft = $state("");
  /** The query the shown results are for; empty means the latest posts. */
  query = $state("");
  hits = $state<PostCard[]>([]);
  page = $state(0);
  totalPages = $state(0);
  total = $state(0);
  loading = $state(false);
  /** Why the last results load failed; empty when it did not. */
  error = $state("");
  /** True while a post is being fetched. */
  opening = $state(false);
  /** Why the last post fetch failed. */
  openError = $state("");
  /** The post being read, if any. */
  detail = $state<PostDetail | null>(null);
  /** Image data URLs by address; `null` marks a failed load. */
  images = $state<Record<string, string | null>>({});

  private started = false;
  /** Bumped by every new search; an older answer arriving late is dropped. */
  private generation = 0;
  private openCount = 0;
  private readonly queue = new ImageQueue((url) => api.browseImage(url), 3);

  get canLoadMore(): boolean {
    return hasMore(this.page, this.totalPages);
  }

  /** Called when the view opens: loads the latest posts once per app run. */
  open(): void {
    if (this.started) return;
    this.started = true;
    void this.load(this.query, 1);
  }

  /** Runs a search for `query` (empty for the latest); ignored while loading. */
  search(query: string): void {
    if (this.loading) return;
    this.started = true;
    this.query = query.trim();
    this.draft = this.query;
    this.closePost();
    void this.load(this.query, 1);
  }

  /** Tries the current query again after an error. */
  retry(): void {
    if (this.loading) return;
    void this.load(this.query, this.hits.length === 0 ? 1 : this.page + 1);
  }

  /** Appends the next page of results. */
  loadMore(): void {
    if (this.loading || !this.canLoadMore) return;
    void this.load(this.query, this.page + 1);
  }

  private async load(query: string, page: number): Promise<void> {
    const mine = ++this.generation;
    this.loading = true;
    this.error = "";
    if (page === 1) {
      this.hits = [];
      this.page = 0;
      this.totalPages = 0;
      this.total = 0;
    }
    try {
      const result = await api.browseSearch(query, page);
      if (mine !== this.generation) return;
      this.hits = page === 1 ? mergeHits([], result.hits) : mergeHits(this.hits, result.hits);
      this.page = result.page;
      this.totalPages = result.total_pages;
      this.total = result.total;
    } catch (failure) {
      if (mine !== this.generation) return;
      this.error = api.errorMessage(failure);
    } finally {
      if (mine === this.generation) this.loading = false;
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

  /** Fetches an image through the shared queue; a failure leaves `null`. */
  async image(url: string): Promise<void> {
    if (url in this.images) return;
    const data = await this.queue.request(url);
    this.images[url] = data;
  }

  /** Forgets failed image loads so the cards ask for them again. */
  retryFailedImages(): void {
    this.queue.reset();
    this.images = withoutFailed(this.images);
  }
}

export const browseStore = new BrowseStore();
