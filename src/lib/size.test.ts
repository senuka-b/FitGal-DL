import { describe, expect, it } from "vitest";
import type { PostCard } from "./api";
import { factsLine, parseSize, sizeTotal, totalLine } from "./size";

function card(repack: string | null, original: string | null): PostCard {
  return {
    url: "https://fitgirl-repacks.site/x/",
    title: "X",
    date: "",
    cover: null,
    genres: [],
    company: null,
    languages: null,
    original_size: original,
    repack_size: repack,
    selective: false,
  };
}

describe("parseSize", () => {
  it("reads_from_sizes_as_at_least", () => {
    expect(parseSize("from 37.3 GB")).toEqual({ bytes: 37.3e9, atLeast: true });
  });
  it("reads_units", () => {
    expect(parseSize("850 MB")?.bytes).toBe(850e6);
    expect(parseSize("1.2 TB")?.bytes).toBe(1.2e12);
  });
  it("reads_a_decimal_comma_and_a_tilde", () => {
    expect(parseSize("37,3 GB")?.bytes).toBe(37.3e9);
    expect(parseSize("~4 GB")?.bytes).toBe(4e9);
  });
  it("takes_the_first_size", () => {
    expect(parseSize("37.3 GB (31 GB with selective)")?.bytes).toBe(37.3e9);
    expect(parseSize("from 2 GB up to 3 GB")).toEqual({ bytes: 2e9, atLeast: true });
  });
  it("gives_null_without_a_size", () => {
    expect(parseSize("")).toBeNull();
    expect(parseSize(null)).toBeNull();
    expect(parseSize("big")).toBeNull();
    expect(parseSize("0 GB")).toBeNull();
  });
});

describe("sizeTotal", () => {
  it("adds_sizes_and_counts_unknown", () => {
    expect(sizeTotal(["from 37.3 GB", "14.8 GB", null])).toEqual({
      bytes: 52.1e9,
      atLeast: true,
      unknown: 1,
    });
  });
});

describe("totalLine", () => {
  const exact = { bytes: 52.1e9, atLeast: false, unknown: 0 };
  it("says_about_or_at_least", () => {
    expect(totalLine(exact, 0)).toBe("About 52.1 GB to download");
    expect(totalLine({ ...exact, atLeast: true }, 0)).toBe("At least 52.1 GB to download");
  });
  it("notes_games_of_unknown_size", () => {
    expect(totalLine({ ...exact, unknown: 1 }, 0)).toBe(
      "About 52.1 GB to download plus 1 game of unknown size",
    );
    expect(totalLine({ ...exact, unknown: 2 }, 0)).toBe(
      "About 52.1 GB to download plus 2 games of unknown size",
    );
  });
  it("gives_null_when_all_are_unknown", () => {
    expect(totalLine({ bytes: 0, atLeast: false, unknown: 2 }, 0)).toBeNull();
  });
  it("notes_files_left_out", () => {
    expect(totalLine(exact, 3)).toBe("About 52.1 GB to download (3 files left out, so less than this)");
  });
});

describe("factsLine", () => {
  it("lists_repack_original_and_files", () => {
    expect(factsLine(card("from 37.3 GB", "65.4 GB"), 63)).toBe(
      "Repack from 37.3 GB · Original 65.4 GB · 63 files",
    );
  });
  it("says_size_unknown_without_sizes", () => {
    expect(factsLine(card(null, null), 63)).toBe("Size unknown · 63 files");
    expect(factsLine(null, 63)).toBe("Size unknown · 63 files");
  });
  it("uses_the_singular_for_one_file", () => {
    expect(factsLine(null, 1)).toBe("Size unknown · 1 file");
  });
});
