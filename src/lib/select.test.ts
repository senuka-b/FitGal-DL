import { beforeEach, describe, expect, it } from "vitest";
import { selectStore } from "./select.svelte";

beforeEach(() => selectStore.end());

describe("selectStore games", () => {
  const order = ["a", "b", "c", "d"];

  it("start_games_turns_the_mode_on_with_the_first_game_ticked", () => {
    selectStore.startGames("a");
    expect(selectStore.gamesOn).toBe(true);
    expect([...selectStore.games]).toEqual(["a"]);
  });

  it("start_games_without_a_game_ticks_nothing", () => {
    selectStore.startGames();
    expect(selectStore.gamesOn).toBe(true);
    expect(selectStore.games.size).toBe(0);
  });

  it("click_toggles_and_shift_ranges", () => {
    selectStore.startGames();
    selectStore.clickGame("b", order, false);
    expect([...selectStore.games]).toEqual(["b"]);
    selectStore.clickGame("d", order, true);
    expect([...selectStore.games].sort()).toEqual(["b", "c", "d"]);
    selectStore.clickGame("c", order, false);
    expect([...selectStore.games].sort()).toEqual(["b", "d"]);
  });

  it("set_all_ticks_every_game_or_none", () => {
    selectStore.startGames();
    selectStore.setAllGames(order, true);
    expect(selectStore.games.size).toBe(4);
    selectStore.setAllGames(order, false);
    expect(selectStore.games.size).toBe(0);
  });

  it("prune_drops_gone_games_and_the_count_follows", () => {
    selectStore.startGames("a");
    selectStore.clickGame("b", order, false);
    selectStore.pruneGames(["a"]);
    expect([...selectStore.games]).toEqual(["a"]);
  });

  it("end_games_clears_and_turns_off", () => {
    selectStore.startGames("a");
    selectStore.endGames();
    expect(selectStore.gamesOn).toBe(false);
    expect(selectStore.games.size).toBe(0);
  });
});

describe("selectStore files", () => {
  const order = ["f1", "f2", "f3", "f4"];

  it("start_files_turns_the_mode_on_empty", () => {
    selectStore.startFiles();
    expect(selectStore.filesOn).toBe(true);
    expect(selectStore.files.size).toBe(0);
  });

  it("click_toggles_and_shift_ranges", () => {
    selectStore.startFiles();
    selectStore.clickFile("f2", order, false);
    selectStore.clickFile("f4", order, true);
    expect([...selectStore.files].sort()).toEqual(["f2", "f3", "f4"]);
    selectStore.clickFile("f3", order, false);
    expect([...selectStore.files].sort()).toEqual(["f2", "f4"]);
  });

  it("set_all_ticks_every_file_or_none", () => {
    selectStore.startFiles();
    selectStore.setAllFiles(order, true);
    expect(selectStore.files.size).toBe(4);
    selectStore.setAllFiles(order, false);
    expect(selectStore.files.size).toBe(0);
  });

  it("prune_drops_gone_files_and_the_count_follows", () => {
    selectStore.startFiles();
    selectStore.clickFile("f1", order, false);
    selectStore.clickFile("f2", order, false);
    selectStore.pruneFiles(["f1"]);
    expect([...selectStore.files]).toEqual(["f1"]);
  });

  it("end_files_clears_and_turns_off", () => {
    selectStore.startFiles();
    selectStore.clickFile("f1", order, false);
    selectStore.endFiles();
    expect(selectStore.filesOn).toBe(false);
    expect(selectStore.files.size).toBe(0);
  });
});

describe("selectStore active", () => {
  it("follows_either_mode_and_end_turns_both_off", () => {
    expect(selectStore.active).toBe(false);
    selectStore.startGames();
    expect(selectStore.active).toBe(true);
    selectStore.endGames();
    expect(selectStore.active).toBe(false);
    selectStore.startFiles();
    expect(selectStore.active).toBe(true);
    selectStore.startGames();
    selectStore.end();
    expect(selectStore.active).toBe(false);
    expect(selectStore.gamesOn).toBe(false);
    expect(selectStore.filesOn).toBe(false);
  });
});
