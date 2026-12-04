import { describe, expect, it } from "vitest";
import type { BatchGroup, BatchRow, FileKind, FileView, GameView } from "./api";
import type { ReviewFile } from "./choose";
import {
  applyLabel,
  buildEditList,
  editApplyLabel,
  canApply,
  changedFiles,
  confirmText,
  editPlan,
  mergeReread,
  removedBytes,
  startingUnchecked,
} from "./editFiles";

function fileView(id: string, filename: string, bytes = 0): FileView {
  return {
    id,
    game_id: "g",
    filename,
    link_id: id,
    status: "Queued",
    bytes_done: bytes,
    bytes_total: null,
    attempts: 0,
    last_error: null,
  };
}

interface HeldSpec {
  name: string;
  kind?: FileKind;
  ids: string[];
}
interface LeftSpec {
  name: string;
  kind?: FileKind;
  linkIds: string[];
}

const url = (linkId: string) => `https://fuckingfast.co/${linkId}`;

function game(held: HeldSpec[], left: LeftSpec[] = [], bytes: Record<string, number> = {}): GameView {
  const files = held.flatMap((h) => h.ids.map((id) => fileView(id, `${h.name}-${id}.rar`, bytes[id] ?? 0)));
  return {
    id: "g",
    name: "G",
    folder: "G",
    created_at: 0,
    status: "Queued",
    bytes_done: 0,
    bytes_total: null,
    files,
    file_groups: held.map((h) => ({ name: h.name, kind: h.kind ?? "main", file_ids: h.ids })),
    origin: null,
    release: null,
    scheduled: false,
    extraction: { state: "not_started" },
    delete_archives: false,
    delete_mode: "after_all",
    moving: null,
    left_out: left.flatMap((l) =>
      l.linkIds.map((id) => ({ link: url(id), link_id: id, filename: `${l.name}-${id}.rar` })),
    ),
    left_out_groups: left.map((l) => ({ name: l.name, kind: l.kind ?? "optional", links: l.linkIds.map(url) })),
  };
}

function accepted(fileId: string, filename: string): BatchRow {
  return { kind: "accepted", raw: url(fileId), file_id: fileId, filename, from_page: null };
}

function group(files: { name: string; ids: string[] }[]): BatchGroup {
  return {
    release: null,
    origin_url: null,
    links: files.flatMap((f) => f.ids.map(url)),
    files: files.map((f) => ({ name: f.name, kind: "optional", links: f.ids.map(url) })),
    suggested_name: null,
  };
}

const base = () => game([{ name: "Main", ids: ["a", "b", "c"] }, { name: "Extra", ids: ["d"] }], [
  { name: "Opt", linkIds: ["x", "y"] },
]);

describe("buildEditList", () => {
  it("builds_held_files_ticked_and_left_out_files_unticked", () => {
    const list = buildEditList(base());
    expect(list.files.map((f) => f.name)).toEqual(["Main", "Extra", "Opt"]);
    expect(list.files[0].links).toEqual(["a", "b", "c"]);
    expect(list.files[2].links).toEqual(["x", "y"]);
    expect(list.files[2].optional).toBe(true);
    expect(list.files[0].optional).toBe(false);
    expect(list.links.get("a")?.held).toBe("a");
    expect(list.links.get("x")).toMatchObject({ held: null, link: url("x"), linkId: "x" });
    expect(list.links.get("a")?.link).toContain("#Main-a.rar");
    const unchecked = startingUnchecked(list);
    expect(list.files.map((f) => f.links.filter((l) => !unchecked.has(l)).length)).toEqual([3, 1, 0]);
  });

  it("starting_unchecked_is_every_left_out_link", () => {
    expect([...startingUnchecked(buildEditList(base()))].sort()).toEqual(["x", "y"]);
  });
});

describe("editPlan", () => {
  it("ticking_a_left_out_file_adds_its_link", () => {
    const list = buildEditList(base());
    const unchecked = startingUnchecked(list);
    unchecked.delete("x");
    expect(editPlan(list, unchecked)).toEqual({ add: [url("x")], remove: [], leftOut: [url("y")] });
  });

  it("unticking_a_held_file_removes_its_ids", () => {
    const list = buildEditList(base());
    const unchecked = startingUnchecked(list);
    unchecked.add("d");
    const plan = editPlan(list, unchecked);
    expect(plan.remove).toEqual(["d"]);
    expect(plan.add).toEqual([]);
  });

  it("a_half_ticked_file_removes_only_its_unticked_pieces", () => {
    const list = buildEditList(base());
    const unchecked = startingUnchecked(list);
    unchecked.add("b");
    const plan = editPlan(list, unchecked);
    expect(plan.remove).toEqual(["b"]);
    expect(plan.add).toEqual([]);
  });

  it("add_and_remove_together_keep_left_out_exact", () => {
    const list = buildEditList(base());
    const unchecked = startingUnchecked(list);
    unchecked.delete("y");
    unchecked.add("a");
    unchecked.add("d");
    expect(editPlan(list, unchecked)).toEqual({ add: [url("y")], remove: ["a", "d"], leftOut: [url("x")] });
  });
});

describe("canApply", () => {
  it("cannot_apply_when_nothing_changed", () => {
    const list = buildEditList(base());
    expect(canApply(list, startingUnchecked(list))).toEqual({ ok: false, reason: null });
  });

  it("reread_only_findings_do_not_enable_apply", () => {
    const list = mergeReread(buildEditList(base()), [group([{ name: "New", ids: ["n1"] }])], [accepted("n1", "n1.rar")]);
    const unchecked = startingUnchecked(list);
    expect(unchecked.has("n1")).toBe(true);
    expect(canApply(list, unchecked)).toEqual({ ok: false, reason: null });
    expect(editPlan(list, unchecked).leftOut).toContain(url("n1"));
  });

  it("cannot_apply_when_no_file_would_remain", () => {
    const list = buildEditList(game([{ name: "Main", ids: ["a", "b"] }], [{ name: "Opt", linkIds: ["x"] }]));
    const unchecked = startingUnchecked(list);
    unchecked.add("a");
    unchecked.add("b");
    expect(canApply(list, unchecked)).toEqual({
      ok: false,
      reason: "At least one file must stay. To remove the game, use Remove.",
    });
  });

  it("can_apply_when_an_untick_is_paired_with_a_tick", () => {
    const list = buildEditList(game([{ name: "Main", ids: ["a", "b"] }], [{ name: "Opt", linkIds: ["x"] }]));
    const unchecked = startingUnchecked(list);
    unchecked.add("a");
    unchecked.add("b");
    unchecked.delete("x");
    expect(canApply(list, unchecked)).toEqual({ ok: true });
  });
});

describe("labels and confirmation", () => {
  it("apply_label_states_the_change", () => {
    expect(applyLabel(2, 0)).toBe("Add 2 files");
    expect(applyLabel(1, 0)).toBe("Add 1 file");
    expect(applyLabel(0, 3)).toBe("Remove 3 files");
    expect(applyLabel(2, 3)).toBe("Add 2 · Remove 3 files");
  });

  it("apply_label_counts_real_files_not_link_pieces", () => {
    const list = buildEditList(game([{ name: "Main", ids: ["a", "b", "c", "d", "e"] }, { name: "E", ids: ["f"] }]));
    const unchecked = startingUnchecked(list);
    for (const id of ["a", "b", "c", "d", "e"]) unchecked.add(id);
    expect(editApplyLabel(list, unchecked)).toBe("Remove 1 file");
    expect(editApplyLabel(list, startingUnchecked(list))).toBe("Apply");
  });

  const rows = (n: number): ReviewFile[] =>
    Array.from({ length: n }, (_, i) => ({ name: `f${i}`, kind: "main", links: [`l${i}`], optional: false }));

  it("confirm_text_lists_up_to_eight_names_then_and_n_more", () => {
    const nine = confirmText(rows(9), 0);
    expect(nine.names).toEqual(["f0", "f1", "f2", "f3", "f4", "f5", "f6", "f7"]);
    expect(nine.more).toBe("and 1 more");
    expect(nine.title).toBe("Remove 9 files?");
    expect(nine.body).toBe("They will be deleted from disk permanently.");
    const three = confirmText(rows(3), 0);
    expect(three.title).toBe("Remove 3 files?");
    expect(three.more).toBeNull();
    expect(confirmText(rows(1), 0).title).toBe("Remove 1 file?");
  });

  it("confirm_text_shows_downloaded_size_only_when_known", () => {
    expect(confirmText(rows(2), 0).downloaded).toBeNull();
    expect(confirmText(rows(2), 1_200_000_000).downloaded).toBe("1.2 GB already downloaded");
  });

  it("changed_files_and_removed_bytes_count_real_files", () => {
    const list = buildEditList(game([{ name: "Main", ids: ["a", "b"] }, { name: "E", ids: ["d"] }], [{ name: "O", linkIds: ["x", "y"] }], { b: 50, d: 7 }));
    const unchecked = startingUnchecked(list);
    unchecked.add("b");
    unchecked.delete("x");
    const { added, removed } = changedFiles(list, unchecked);
    expect(added.map((f) => f.name)).toEqual(["O"]);
    expect(removed.map((f) => f.name)).toEqual(["Main"]);
    expect(removedBytes(list, unchecked)).toBe(50);
  });
});

describe("mergeReread", () => {
  it("reread_adds_unknown_files_unticked", () => {
    const list = mergeReread(
      buildEditList(base()),
      [group([{ name: "Fresh", ids: ["n1", "n2"] }])],
      [accepted("n1", "fresh-1.rar"), accepted("n2", "fresh-2.rar")],
    );
    expect(list.files.map((f) => f.name)).toEqual(["Main", "Extra", "Opt", "Fresh"]);
    const fresh = list.files[3];
    expect(fresh.links).toEqual(["n1", "n2"]);
    expect(fresh.optional).toBe(true);
    expect(startingUnchecked(list).has("n1")).toBe(true);
    expect(list.links.get("n1")).toMatchObject({ held: null, link: url("n1"), filename: "fresh-1.rar" });
  });

  it("reread_keeps_held_files_ticked_and_does_not_double_known_left_out", () => {
    const before = buildEditList(base());
    const list = mergeReread(
      before,
      [group([{ name: "Main", ids: ["a", "b"] }, { name: "Opt", ids: ["x", "y"] }])],
      [accepted("a", "a.rar"), accepted("b", "b.rar"), accepted("x", "x.rar"), accepted("y", "y.rar")],
    );
    expect(list.files).toHaveLength(before.files.length);
    expect(list.links.get("a")?.held).toBe("a");
    expect(startingUnchecked(list)).toEqual(startingUnchecked(before));
  });

  it("rereading_twice_does_not_double_rows", () => {
    const groups = [group([{ name: "Fresh", ids: ["n1"] }])];
    const rows = [accepted("n1", "n1.rar")];
    const once = mergeReread(buildEditList(base()), groups, rows);
    const twice = mergeReread(once, groups, rows);
    expect(twice.files).toEqual(once.files);
    expect([...twice.links.keys()]).toEqual([...once.links.keys()]);
  });

  it("a_half_known_file_adds_only_its_unknown_pieces", () => {
    const list = mergeReread(
      buildEditList(base()),
      [group([{ name: "Opt", ids: ["y", "z"] }])],
      [accepted("y", "y.rar"), accepted("z", "z.rar")],
    );
    expect(list.files.filter((f) => f.links.includes("y"))).toHaveLength(1);
    expect(list.files[3].links).toEqual(["z"]);
  });

  it("reread_matches_by_file_id_not_filename", () => {
    const g = game([{ name: "Main", ids: ["a"] }]);
    const list = mergeReread(
      buildEditList(g),
      [group([{ name: "Main", ids: ["other"] }])],
      [accepted("other", "Main-a.rar")],
    );
    expect(list.files).toHaveLength(2);
    expect(list.links.get("other")?.held).toBeNull();
  });
});
