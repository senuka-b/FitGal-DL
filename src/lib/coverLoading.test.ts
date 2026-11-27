import { beforeEach, describe, expect, it, vi } from "vitest";

// A request the test settles by hand.
interface Pending<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (reason: unknown) => void;
}

function pending<T>(): Pending<T> {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((ok, fail) => {
    resolve = ok;
    reject = fail;
  });
  return { promise, resolve, reject };
}

const api = vi.hoisted(() => ({
  browseImage: vi.fn(),
  libraryCover: vi.fn(),
  errorMessage: (failure: unknown) => String(failure),
}));

vi.mock("./api", () => api);

import { browseStore } from "./browse.svelte";
import { coverCache, coverLoading, loadCover } from "./library.svelte";

beforeEach(() => {
  api.browseImage.mockReset();
  api.libraryCover.mockReset();
  browseStore.retryFailedImages();
  browseStore.images = {};
});

describe("browseStore.imageLoading", () => {
  it("is true only while the request is pending", async () => {
    const request = pending<string>();
    api.browseImage.mockReturnValue(request.promise);
    expect(browseStore.imageLoading("a")).toBe(false);
    const done = browseStore.image("a");
    expect(browseStore.imageLoading("a")).toBe(true);
    request.resolve("data:a");
    await done;
    expect(browseStore.imageLoading("a")).toBe(false);
    expect(browseStore.images["a"]).toBe("data:a");
  });

  it("is false again after the request fails", async () => {
    const request = pending<string>();
    api.browseImage.mockReturnValue(request.promise);
    const done = browseStore.image("b");
    expect(browseStore.imageLoading("b")).toBe(true);
    request.reject(new Error("offline"));
    await done;
    expect(browseStore.imageLoading("b")).toBe(false);
  });

  it("does not start a second request while one is pending", async () => {
    const request = pending<string>();
    api.browseImage.mockReturnValue(request.promise);
    const first = browseStore.image("c");
    const second = browseStore.image("c");
    request.resolve("data:c");
    await Promise.all([first, second]);
    expect(api.browseImage).toHaveBeenCalledTimes(1);
    expect(browseStore.imageLoading("c")).toBe(false);
  });
});

describe("coverLoading", () => {
  it("is true only while the cover fetch is pending", async () => {
    const request = pending<string | null>();
    api.libraryCover.mockReturnValue(request.promise);
    expect(coverLoading("g1")).toBe(false);
    const done = loadCover("g1");
    expect(coverLoading("g1")).toBe(true);
    request.resolve("data:g1");
    await done;
    expect(coverLoading("g1")).toBe(false);
    expect(coverCache["g1"]).toBe("data:g1");
  });

  it("is false again after the fetch fails", async () => {
    const request = pending<string | null>();
    api.libraryCover.mockReturnValue(request.promise);
    const done = loadCover("g2");
    expect(coverLoading("g2")).toBe(true);
    request.reject(new Error("gone"));
    await done;
    expect(coverLoading("g2")).toBe(false);
  });

  it("does not start a second fetch while one is pending", async () => {
    const request = pending<string | null>();
    api.libraryCover.mockReturnValue(request.promise);
    const first = loadCover("g3");
    const second = loadCover("g3");
    request.resolve("data:g3");
    await Promise.all([first, second]);
    // The second call only marks the cover stale, so it is fetched once more after.
    expect(api.libraryCover).toHaveBeenCalledTimes(2);
    expect(coverLoading("g3")).toBe(false);
  });
});
