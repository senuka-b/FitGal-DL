import { describe, expect, it } from "vitest";
import type { BatchGroup, BatchRow } from "./api";
import {
  addLabel,
  buildReview,
  chosen,
  count,
  isOptional,
  plan,
  selectAll,
  selectNone,
  selectedLine,
  fileState,
  skipOptional,
  toggleFile,
  type ReviewFile,
  type ReviewGame,
} from "./choose";

const SOURCE = { kind: "pasted" } as const;

function accepted(raw: string, filename: string): BatchRow {
  return { kind: "accepted", raw, file_id: raw, filename, from_page: null };
}

function group(name: string | null, links: string[], originUrl: string | null = null): BatchGroup {
  return { release: null, origin_url: originUrl, links, files: [], suggested_name: name };
}

function piece(name: string, links: string[], optional = false): ReviewFile {
  return { name, kind: optional ? "optional" : "main", links, optional };
}

function file(link: string, optional = false): ReviewFile {
  return piece(`${link}.rar`, [link], optional);
}

function game(name: string, folder: string, files: ReviewFile[], g: BatchGroup): ReviewGame {
  return { name, folder, files, group: g };
}

describe("isOptional", () => {
  it("detects_the_fg_optional_prefix_in_any_case", () => {
    expect(isOptional("fg-optional-bonus-content.bin")).toBe(true);
    expect(isOptional("FG-Optional-x.rar")).toBe(true);
  });

  it("ignores_names_that_only_contain_the_prefix_or_look_similar", () => {
    expect(isOptional("my-fg-optional-x")).toBe(false);
    expect(isOptional("setup-FIXED.exe")).toBe(false);
    expect(isOptional("fg-01.bin")).toBe(false);
  });
});

describe("buildReview", () => {
  it("builds_one_game_with_the_given_folder_and_files_in_group_order", () => {
    const g = group("Game", ["l1", "l2"]);
    g.files = [
      { name: "a", kind: "optional", links: ["l1"] },
      { name: "b", kind: "other", links: ["l2"] },
    ];
    const games = buildReview([g], [], "/games/Game");

    expect(games).toHaveLength(1);
    expect(games[0].name).toBe("Game");
    expect(games[0].folder).toBe("/games/Game");
    expect(games[0].files.map((f) => f.name)).toEqual(["a", "b"]);
  });

  it("gives_several_games_their_own_names_and_sibling_folders", () => {
    const groups = [group("One", ["a"]), group("Two", ["b"]), group(null, ["c"])];
    const rows = [accepted("a", "a.rar"), accepted("b", "b.rar"), accepted("c", "c.rar")];
    const games = buildReview(groups, rows, "/games/One");

    expect(games.map((g) => g.name)).toEqual(["One", "Two", "Untitled"]);
    expect(games.map((g) => g.folder)).toEqual(["/games/One", "/games/Two", "/games/Untitled"]);
    expect(games[1].group).toBe(groups[1]);
  });

  it("makes_a_file_of_its_own_for_a_link_without_a_batch_file", () => {
    const links = ["https://fuckingfast.co/abc#data.part1.rar", "https://fuckingfast.co/def"];
    const games = buildReview([group("Game", links)], [], "/games/Game");

    expect(games[0].files.map((f) => f.name)).toEqual(["data.part1.rar", links[1]]);
    expect(games[0].files.map((f) => f.links)).toEqual([[links[0]], [links[1]]]);
  });

  it("makes_one_review_file_per_batch_file", () => {
    const g = group("Game", ["l1", "l2", "l3"]);
    g.files = [
      { name: "Game", kind: "main", links: ["l1", "l2"] },
      { name: "bonus", kind: "optional", links: ["l3"] },
    ];
    const games = buildReview([g], [], "/games/Game");

    expect(games[0].files).toEqual([
      { name: "Game", kind: "main", links: ["l1", "l2"], optional: false },
      { name: "bonus", kind: "optional", links: ["l3"], optional: true },
    ]);
  });
});

describe("selection helpers", () => {
  const files = [file("a"), file("b", true), file("c", true), file("d")];

  it("select_all_clears_the_unchecked_set", () => {
    expect(selectAll().size).toBe(0);
  });

  it("select_none_unchecks_every_given_link", () => {
    const next = selectNone(files.flatMap((f) => f.links));
    expect([...next]).toEqual(["a", "b", "c", "d"]);
  });

  it("skip_optional_unchecks_all_links_of_optional_files_and_keeps_other_choices", () => {
    const before: ReadonlySet<string> = new Set(["a"]);
    const next = skipOptional(files, before);

    expect([...next].sort()).toEqual(["a", "b", "c"]);
    expect([...before]).toEqual(["a"]);

    const multi = [piece("m", ["m1", "m2"], true)];
    expect([...skipOptional(multi, new Set())].sort()).toEqual(["m1", "m2"]);
  });

  it("chosen_lists_checked_links_and_count_counts_real_files", () => {
    const unchecked = new Set(["b", "x"]);
    expect(chosen(files, unchecked)).toEqual(["a", "c", "d"]);
    expect(count(files, unchecked)).toBe(3);

    const multi = [piece("m", ["m1", "m2"]), piece("n", ["n1", "n2"])];
    expect(chosen(multi, new Set(["m1", "n1", "n2"]))).toEqual(["m2"]);
    expect(count(multi, new Set(["m1", "n1", "n2"]))).toBe(1);
  });

  it("file_state_is_all_some_or_none", () => {
    const f = piece("m", ["m1", "m2"]);
    expect(fileState(f, new Set())).toBe("all");
    expect(fileState(f, new Set(["m1"]))).toBe("some");
    expect(fileState(f, new Set(["m1", "m2"]))).toBe("none");
  });

  it("toggle_file_checks_a_some_file_whole_and_unchecks_an_all_file", () => {
    const f = piece("m", ["m1", "m2"]);
    expect([...toggleFile(f, new Set(["m1"]))]).toEqual([]);
    expect([...toggleFile(f, new Set(["m1", "m2"]))]).toEqual([]);
    expect([...toggleFile(f, new Set(["z"])).values()].sort()).toEqual(["m1", "m2", "z"]);
  });
});

describe("plan", () => {
  const ga = group("A", ["a1", "a2"], "https://fitgirl-repacks.site/a/");
  const gb = group("B", ["b1"]);
  const gc = group("C", ["c1", "c2"]);
  const games = [
    game("A", "/g/A", [file("a1"), file("a2")], ga),
    game("B", "/g/B", [file("b1")], gb),
    game("C", "/g/C", [file("c1"), file("c2")], gc),
  ];

  it("drops_games_with_nothing_checked_and_keeps_order_names_folders_and_origins", () => {
    const result = plan(games, new Set(["b1", "a2"]), true, "ignored", "/ignored", SOURCE);

    expect(result).toEqual([
      {
        name: "A",
        folder: "/g/A",
        links: ["a1"],
        leftOut: ["a2"],
        origin: { kind: "page", url: "https://fitgirl-repacks.site/a/" },
      },
      { name: "C", folder: "/g/C", links: ["c1", "c2"], leftOut: [], origin: SOURCE },
    ]);
  });

  it("uses_the_typed_name_and_folder_and_add_origin_for_one_game", () => {
    const result = plan([games[0]], new Set(["a1"]), false, "Typed", "/typed", SOURCE);

    expect(result).toEqual([
      {
        name: "Typed",
        folder: "/typed",
        links: ["a2"],
        leftOut: ["a1"],
        origin: { kind: "page", url: "https://fitgirl-repacks.site/a/" },
      },
    ]);
  });

  it("returns_nothing_when_no_link_is_checked", () => {
    const all = new Set(["a1", "a2", "b1", "c1", "c2"]);
    expect(plan(games, all, true, "", "", SOURCE)).toEqual([]);
  });

  it("plan_carries_each_games_unchecked_links_as_left_out", () => {
    const result = plan(games, new Set(["a2", "c1", "b1"]), true, "", "", SOURCE);

    expect(result.map((call) => [call.name, call.links, call.leftOut])).toEqual([
      ["A", ["a1"], ["a2"]],
      ["C", ["c2"], ["c1"]],
    ]);
  });
});

describe("labels", () => {
  it("selected_line_counts_chosen_of_total", () => {
    expect(selectedLine(37, 40)).toBe("37 of 40 files selected");
    expect(selectedLine(1, 1)).toBe("1 of 1 file selected");
    expect(selectedLine(0, 3)).toBe("0 of 3 files selected");
  });

  it("add_label_names_files_and_games_with_singular_forms", () => {
    expect(addLabel(1, 37)).toBe("Add 37 files");
    expect(addLabel(1, 1)).toBe("Add 1 file");
    expect(addLabel(2, 80)).toBe("Add 2 games · 80 files");
    expect(addLabel(2, 2)).toBe("Add 2 games · 2 files");
  });
});
