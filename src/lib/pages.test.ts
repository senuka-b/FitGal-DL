import { describe, expect, it } from "vitest";
import type { BatchGroup, BatchRow, FetchedPage } from "./api";
import {
  forget,
  groupFolder,
  groupName,
  groupsSummary,
  isBusy,
  fileCount,
  linkCount,
  originForAdd,
  pageCountLine,
  originForGroup,
  pagesToFetch,
} from "./pages";

const POST = "https://fitgirl-repacks.site/the-last-of-us-part-1/";
const PASTE = "https://paste.fitgirl-repacks.site/?0123456789abcdef#abc";

function pageRow(raw: string, state: "fetching" | "failed" | "done"): BatchRow {
  const kind = raw.includes("paste.") ? "paste" : "post";
  if (state === "fetching") return { kind: "page", raw, page_kind: kind, state: { state } };
  if (state === "failed") {
    return { kind: "page", raw, page_kind: kind, state: { state, message: "boom" } };
  }
  return { kind: "page", raw, page_kind: kind, state: { state, count: 3 } };
}

function group(name: string | null, release: string | null, originUrl: string | null): BatchGroup {
  return { release, origin_url: originUrl, links: [], suggested_name: name };
}

describe("pagesToFetch", () => {
  it("fetches_each_page_once", () => {
    const known = new Map<string, FetchedPage>();
    const asked = new Set<string>();
    const rows = [pageRow(POST, "fetching"), pageRow(POST, "fetching"), pageRow(PASTE, "fetching")];

    expect(pagesToFetch(rows, known, asked)).toEqual([POST, PASTE]);

    asked.add(POST);
    asked.add(PASTE);
    expect(pagesToFetch(rows, known, asked)).toEqual([]);
  });

  it("skips pages that are already answered", () => {
    const known = new Map<string, FetchedPage>([[POST, { url: POST, links: [] }]]);
    expect(pagesToFetch([pageRow(POST, "fetching")], known, new Set())).toEqual([]);
  });

  it("retry_forgets_one_url", () => {
    const known = new Map<string, FetchedPage>([
      [POST, { url: POST, error: "boom" }],
      [PASTE, { url: PASTE, links: [] }],
    ]);
    const asked = new Set<string>([POST, PASTE]);
    const rows = [pageRow(POST, "failed"), pageRow(PASTE, "done")];

    forget(known, asked, POST);

    expect(known.has(POST)).toBe(false);
    expect(asked.has(POST)).toBe(false);
    expect(known.has(PASTE)).toBe(true);
    expect(asked.has(PASTE)).toBe(true);
    expect(pagesToFetch(rows, known, asked)).toEqual([POST]);
  });
});

describe("isBusy", () => {
  it("busy_while_any_current_page_row_is_fetching", () => {
    expect(isBusy([pageRow(POST, "done"), pageRow(PASTE, "fetching")])).toBe(true);
    expect(isBusy([pageRow(POST, "done"), pageRow(PASTE, "failed")])).toBe(false);
    expect(isBusy([])).toBe(false);
  });

  it("a_stale_answer_for_a_removed_url_does_not_make_it_busy", () => {
    // The map still holds an answer for PASTE, but the text no longer has that page.
    const rows = [pageRow(POST, "done")];
    expect(isBusy(rows)).toBe(false);
  });
});

describe("groupsSummary", () => {
  it("summary_lists_the_group_names", () => {
    const groups = [group("Game A", "Game A", null), group(null, "Game B", null)];
    expect(groupsSummary(groups)).toBe("These links are 2 games: Game A, Game B");
  });
});

describe("originForGroup", () => {
  const source = { kind: "text_file", name: "list.txt" } as const;

  it("group_with_page_gets_page_origin_else_source", () => {
    expect(originForGroup(group("A", null, POST), source)).toEqual({ kind: "page", url: POST });
    expect(originForGroup(group("B", null, null), source)).toEqual(source);
  });
});

describe("groupName and groupFolder", () => {
  it("falls back from suggested name to release", () => {
    expect(groupName(group("A", "R", null))).toBe("A");
    expect(groupName(group(null, "R", null))).toBe("R");
  });

  it("puts each game in its own folder next to the first one", () => {
    expect(groupFolder("/dl/Game A", "B")).toBe("/dl/B");
    expect(groupFolder("C:\\dl\\Game A", "B")).toBe("C:\\dl\\B");
    expect(groupFolder("", "B")).toBe("");
  });
});

describe("linkCount", () => {
  it("says_1_link_not_1_links", () => {
    expect(linkCount(1)).toBe("1 link");
    expect(linkCount(2)).toBe("2 links");
    expect(linkCount(12)).toBe("12 links");
  });
});

describe("fileCount", () => {
  it("says_1_file_not_1_files", () => {
    expect(fileCount(1)).toBe("1 file");
    expect(fileCount(3)).toBe("3 files");
  });
});

describe("pageCountLine", () => {
  it("counts accepted links, and says so when all were already listed", () => {
    expect(pageCountLine(5, 5)).toBe("5 links");
    expect(pageCountLine(1, 1)).toBe("1 link");
    expect(pageCountLine(4, 0)).toBe("all 4 already listed");
    expect(pageCountLine(0, 0)).toBe("0 links");
  });
});

describe("originForAdd", () => {
  const source = { kind: "pasted" } as const;

  it("a_single_group_from_a_page_gets_the_page_origin", () => {
    expect(originForAdd([group("A", null, POST)], source)).toEqual({ kind: "page", url: POST });
  });

  it("a_single_loose_group_or_no_group_keeps_the_source", () => {
    expect(originForAdd([group("A", null, null)], source)).toEqual(source);
    expect(originForAdd([], source)).toEqual(source);
  });
});
