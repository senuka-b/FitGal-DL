// Pure helpers for the Browse view: card text, status line, download rule, image queue.

import type { PostCard, PostDetail } from "./api";

/** One-line summary for a card: repack size, up to two genres, then `Selective`. */
export function cardMeta(card: PostCard): string {
  const parts: string[] = [];
  if (card.repack_size) parts.push(card.repack_size);
  if (card.genres.length > 0) parts.push(card.genres.slice(0, 2).join(", "));
  if (card.selective) parts.push("Selective");
  return parts.join(" · ");
}

/** The labelled facts shown on a post, leaving out the ones the post lacks. */
export function factRows(card: PostCard): { label: string; value: string }[] {
  const rows: { label: string; value: string }[] = [];
  if (card.genres.length > 0) rows.push({ label: "Genres", value: card.genres.join(", ") });
  if (card.company) rows.push({ label: "Company", value: card.company });
  if (card.languages) rows.push({ label: "Languages", value: card.languages });
  if (card.original_size) rows.push({ label: "Original size", value: card.original_size });
  if (card.repack_size) rows.push({ label: "Repack size", value: card.repack_size });
  return rows;
}

/** A post can be downloaded when it has direct links or a paste link. */
export function canDownload(detail: PostDetail): boolean {
  return detail.files.length > 0 || detail.has_paste;
}

/** The line above the results: what is shown and how many there are. */
export function statusLine(state: {
  query: string;
  total: number;
  loading: boolean;
  error: string;
}): string {
  if (state.query === "") return "Latest repacks";
  if (state.error) return `Results for "${state.query}"`;
  if (state.loading && state.total === 0) return "Searching…";
  const noun = state.total === 1 ? "result" : "results";
  return `${state.total} ${noun} for "${state.query}"`;
}

/** The images that loaded, without the failed (`null`) ones, so those are tried again. */
export function withoutFailed(images: Record<string, string | null>): Record<string, string | null> {
  return Object.fromEntries(Object.entries(images).filter(([, data]) => data !== null));
}

/** The cards of `more` that are not already in `shown`, appended in order. */
export function mergeHits(shown: PostCard[], more: PostCard[]): PostCard[] {
  const seen = new Set(shown.map((card) => card.url));
  const merged = [...shown];
  for (const card of more) {
    if (seen.has(card.url)) continue;
    seen.add(card.url);
    merged.push(card);
  }
  return merged;
}

/** Whether another page of results can be loaded. */
export function hasMore(page: number, totalPages: number): boolean {
  return page < totalPages;
}

/**
 * Loads images with a cap on how many load at once. Asking for the same URL
 * again returns the first request; a failed load resolves `null`.
 */
export class ImageQueue {
  private readonly load: (url: string) => Promise<string>;
  private readonly limit: number;
  private inFlight = 0;
  private waiting: (() => void)[] = [];
  private requests = new Map<string, Promise<string | null>>();

  constructor(load: (url: string) => Promise<string>, limit = 3) {
    this.load = load;
    this.limit = limit;
  }

  /** Loads `url` once, waiting for a free slot first. */
  request(url: string): Promise<string | null> {
    const existing = this.requests.get(url);
    if (existing) return existing;
    const started = this.run(url);
    this.requests.set(url, started);
    return started;
  }

  /** Forgets finished and queued requests so every URL can be tried again. */
  reset(): void {
    this.requests.clear();
  }

  private async run(url: string): Promise<string | null> {
    if (this.inFlight >= this.limit) {
      await new Promise<void>((resolve) => this.waiting.push(resolve));
    } else {
      this.inFlight += 1;
    }
    try {
      return await this.load(url);
    } catch {
      return null;
    } finally {
      const next = this.waiting.shift();
      if (next) next();
      else this.inFlight -= 1;
    }
  }
}
