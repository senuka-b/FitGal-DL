import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { addGame, editFiles } from "./api";

describe("command payload keys", () => {
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockResolvedValue(undefined);
  });

  it("add_game_sends_camel_case_keys", async () => {
    await addGame("G", "/dl/G", ["https://fuckingfast.co/a"], { kind: "pasted" }, false, ["https://fuckingfast.co/b"]);
    expect(invoke).toHaveBeenCalledTimes(1);
    const [command, args] = invoke.mock.calls[0];
    expect(command).toBe("add_game");
    expect(Object.keys(args).sort()).toEqual(["folder", "leftOut", "links", "name", "origin", "scheduled"]);
    expect(args.leftOut).toEqual(["https://fuckingfast.co/b"]);
  });

  it("edit_files_sends_camel_case_keys", async () => {
    await editFiles("g1", ["a"], ["f1"], ["b"]);
    const [command, args] = invoke.mock.calls[0];
    expect(command).toBe("edit_files");
    expect(Object.keys(args).sort()).toEqual(["add", "gameId", "leftOut", "remove"]);
  });
});
