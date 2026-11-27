import { describe, it, expect } from "vitest";
import type { FileStatus, FileView, GameView } from "./api";
import {
  allState,
  applyClick,
  fileBulk,
  gameBulk,
  linkCopyText,
  linksText,
  linkUrl,
  prune,
  rangeTo,
  setAll,
  setSome,
  toggle,
} from "./checks";

let counter = 0;
function file(status: FileStatus, linkId = "abc123", filename = "a.rar"): FileView {
  counter += 1;
  return {
    id: `f${counter}`,
    game_id: "g",
    filename,
    link_id: linkId,
    status,
    bytes_done: 0,
    bytes_total: 100,
    attempts: 0,
    last_error: null,
  };
}

function game(files: FileView[]): GameView {
  counter += 1;
  return { id: `g${counter}`, name: "Game", files } as unknown as GameView;
}

const order = ["a", "b", "c", "d", "e"];
const failed: FileStatus = { Failed: "network" };

describe("rangeTo", () => {
  it("range_selects_between_anchor_and_clicked_row_in_both_directions", () => {
    expect([...rangeTo(order, "b", "d")].sort()).toEqual(["b", "c", "d"]);
    expect([...rangeTo(order, "d", "b")].sort()).toEqual(["b", "c", "d"]);
  });

  it("range_with_no_anchor_acts_on_the_single_row", () => {
    expect([...rangeTo(order, null, "c")]).toEqual(["c"]);
  });

  it("acts on the single row when the anchor left the list", () => {
    expect([...rangeTo(order, "gone", "c")]).toEqual(["c"]);
  });
});

describe("applyClick", () => {
  it("a_plain_click_toggles_and_moves_the_anchor", () => {
    const first = applyClick(new Set(), null, order, "b", false);
    expect([...first.checked]).toEqual(["b"]);
    expect(first.anchor).toBe("b");
    const second = applyClick(first.checked, first.anchor, order, "d", false);
    expect([...second.checked].sort()).toEqual(["b", "d"]);
    expect(second.anchor).toBe("d");
  });

  it("a_shift_click_checks_the_range_and_keeps_the_anchor", () => {
    const first = applyClick(new Set(), null, order, "b", false);
    const next = applyClick(first.checked, first.anchor, order, "d", true);
    expect([...next.checked].sort()).toEqual(["b", "c", "d"]);
    expect(next.anchor).toBe("b");
    // A second Shift-click extends from the same anchor, in the other direction.
    const again = applyClick(next.checked, next.anchor, order, "a", true);
    expect([...again.checked].sort()).toEqual(["a", "b", "c", "d"]);
    expect(again.anchor).toBe("b");
  });

  it("a_shift_click_on_a_checked_row_unchecks_the_range", () => {
    const checked = new Set(["a", "b", "c", "d"]);
    const next = applyClick(checked, "a", order, "c", true);
    expect([...next.checked]).toEqual(["d"]);
    expect(next.anchor).toBe("a");
  });

  it("a_shift_click_with_no_anchor_acts_on_the_row_and_becomes_the_anchor", () => {
    const next = applyClick(new Set(), null, order, "c", true);
    expect([...next.checked]).toEqual(["c"]);
    expect(next.anchor).toBe("c");
  });
});

describe("toggle", () => {
  it("removes an id that is already checked and leaves the input alone", () => {
    const input = new Set(["a", "b"]);
    const next = toggle(input, "a");
    expect([...next]).toEqual(["b"]);
    expect([...input].sort()).toEqual(["a", "b"]);
  });
});

describe("allState", () => {
  it("is none when nothing is checked or the list is empty", () => {
    expect(allState(order, new Set())).toBe("none");
    expect(allState([], new Set())).toBe("none");
  });

  it("all_state_is_indeterminate_for_some", () => {
    expect(allState(order, new Set(["a"]))).toBe("some");
  });

  it("is all when every row is checked, ignoring ids not in the list", () => {
    expect(allState(order, new Set([...order, "gone"]))).toBe("all");
  });
});

describe("setSome", () => {
  it("ticks or clears only the given ids and keeps the other ticks", () => {
    expect([...setSome(new Set(["x"]), ["a", "b"], true)].sort()).toEqual(["a", "b", "x"]);
    expect([...setSome(new Set(["a", "b", "x"]), ["a", "b"], false)]).toEqual(["x"]);
  });
});

describe("setAll and prune", () => {
  it("checks every row or none", () => {
    expect([...setAll(order, true)]).toEqual(order);
    expect(setAll(order, false).size).toBe(0);
  });

  it("prune_drops_ids_that_left_the_list", () => {
    expect([...prune(new Set(["a", "x", "c"]), ["a", "b", "c"])].sort()).toEqual(["a", "c"]);
  });
});

describe("fileBulk", () => {
  it("file_bulk_counts_each_action_by_status", () => {
    const files = [
      file("Queued"),
      file("Downloading"),
      file("WaitingForSchedule"),
      file("Paused"),
      file(failed),
      file(failed),
      file("Done"),
    ];
    expect(fileBulk(files)).toEqual([
      { action: "pause", count: 3 },
      { action: "start", count: 1 },
      { action: "retry", count: 2 },
      { action: "remove", count: 7 },
    ]);
  });

  it("omits actions with a zero count", () => {
    expect(fileBulk([file("Done"), file("Done")])).toEqual([{ action: "remove", count: 2 }]);
    expect(fileBulk([])).toEqual([]);
  });
});

describe("gameBulk", () => {
  it("game_bulk_offers_resume_when_any_game_has_a_paused_or_failed_file", () => {
    expect(gameBulk([game([file("Done"), file("Paused")])])).toEqual({ pause: false, start: true });
    expect(gameBulk([game([file(failed)])])).toEqual({ pause: false, start: true });
  });

  it("offers pause when any game has a pausable file", () => {
    expect(gameBulk([game([file("Done")]), game([file("Queued")])])).toEqual({ pause: true, start: false });
    expect(gameBulk([game([file("Downloading"), file("Paused")])])).toEqual({ pause: true, start: true });
  });

  it("offers nothing for finished games", () => {
    expect(gameBulk([game([file("Done")])])).toEqual({ pause: false, start: false });
  });
});

describe("links", () => {
  it("link_url_uses_the_canonical_host_even_for_www_links", () => {
    // The view only carries the link id, so the host is always the canonical one.
    expect(linkUrl(file("Queued", "abc123"))).toBe("https://fuckingfast.co/abc123");
  });

  it("link_copy_text_appends_the_percent_encoded_file_name_as_a_fragment", () => {
    expect(linkCopyText(file("Queued", "abc123", "My Game [FitGirl].part01.rar"))).toBe(
      "https://fuckingfast.co/abc123#My%20Game%20%5BFitGirl%5D.part01.rar",
    );
  });

  // The link parser is Rust-only (`parse_link` in fitgal-core). Its test
  // `copied_link_text_parses_back_to_the_same_file_name` reads these same fixtures.
  it("link_copy_text_round_trips_through_the_link_parser_for_spaces_hash_percent_and_non_ascii_names", () => {
    const fixtures: [string, string][] = [
      ["a b.rar", "a%20b.rar"],
      ["Game #2.rar", "Game%20%232.rar"],
      ["100% Orange Juice.rar", "100%25%20Orange%20Juice.rar"],
      ["Café 日本.rar", "Caf%C3%A9%20%E6%97%A5%E6%9C%AC.rar"],
    ];
    for (const [name, encoded] of fixtures) {
      const text = linkCopyText(file("Queued", "abc123", name));
      expect(text).toBe(`https://fuckingfast.co/abc123#${encoded}`);
      expect(decodeURIComponent(text.split("#").slice(1).join("#"))).toBe(name);
    }
  });

  it("links_text_is_one_copy_text_per_line", () => {
    const files = [file("Queued", "aaa", "one.rar"), file("Queued", "bbb", "two.rar")];
    expect(linksText(files)).toBe("https://fuckingfast.co/aaa#one.rar\nhttps://fuckingfast.co/bbb#two.rar");
    expect(linksText([])).toBe("");
  });
});
