import { describe, expect, it } from "vitest";
import type { LibraryView } from "./api";
import { bulkRemoveText, bulkDeleteSwitch, coversWholeGame, gamesOf, libraryHasState, removeText } from "./ui";

describe("bulkRemoveText", () => {
  it("names_the_game_count_and_has_no_note_when_none_are_in_the_library", () => {
    expect(bulkRemoveText(3, 0)).toEqual({ title: "Remove 3 games?", note: null });
  });

  it("notes_how_many_are_in_the_library", () => {
    expect(bulkRemoveText(3, 2)).toEqual({
      title: "Remove 3 games?",
      note: "2 of them are in the library: removing forgets their play time and chosen executable. Install folders are never touched.",
    });
  });

  it("uses_the_singular_for_one_game", () => {
    const text = bulkRemoveText(1, 1);
    expect(text.title).toBe("Remove 1 game?");
    expect(text.note?.startsWith("1 of them is in the library: ")).toBe(true);
  });
});

describe("local games in the remove dialog", () => {
  it("remove_text_for_a_local_game_says_the_folder_stays_and_has_no_delete_switch", () => {
    const text = removeText(0, true, "Alpha", "", true, true);
    expect(text.title).toBe("Remove Alpha from My games?");
    expect(text.note).toBe("Its folder and files stay on disk.");
    expect(text.deleteSwitch).toBe(false);
    expect(removeText(3, false, "Alpha", "").deleteSwitch).toBe(true);
  });

  it("bulk_delete_switch_is_hidden_for_all_local_and_labelled_for_a_mixed_set", () => {
    expect(bulkDeleteSwitch(3, 3)).toBeNull();
    expect(bulkDeleteSwitch(3, 0)).toBe("Also delete downloaded files");
    expect(bulkDeleteSwitch(3, 1)).toBe("Also delete downloaded files (applies only to downloaded games)");
  });

  it("bulk_note_for_all_local_says_the_folders_stay", () => {
    expect(bulkRemoveText(2, 2, 2)).toEqual({
      title: "Remove 2 games?",
      note: "Their folders and files stay on disk.",
    });
  });
});

describe("gamesOf", () => {
  it("returns_the_ids_of_a_game_set_and_null_for_other_targets", () => {
    expect(gamesOf({ games: ["a"] })).toEqual(["a"]);
    expect(gamesOf({ game: "a" })).toBeNull();
    expect(gamesOf({ files: ["f"] })).toBeNull();
    expect(gamesOf("all")).toBeNull();
  });
});

describe("coversWholeGame", () => {
  it("covers_the_game_only_when_every_file_is_removed", () => {
    expect(coversWholeGame(3, 3)).toBe(true);
    expect(coversWholeGame(2, 3)).toBe(false);
    expect(coversWholeGame(1, 1)).toBe(true);
  });
});

describe("removeText", () => {
  it("remove_text_names_the_file_count_and_warns_when_the_game_goes_too", () => {
    const some = removeText(3, false, "Alpha", "");
    expect(some.title).toBe("Remove 3 files from Alpha?");
    expect(some.warning).toBeNull();
    expect(removeText(1, false, "Alpha", "a.rar").title).toBe("Remove a.rar from Alpha?");
    expect(removeText(3, true, "Alpha", "").warning).toBe("This removes the game too.");
  });

  it("remove_text_says_only_the_removed_files_are_deleted_and_the_folder_and_unpacked_files_stay", () => {
    const text = removeText(3, false, "Alpha", "");
    expect(text.keeps).toBe("Keeps the downloaded bytes on disk.");
    expect(text.deletes).toBe(
      "Deletes the downloaded files of these 3 files. The game folder and unpacked files stay.",
    );
    expect(removeText(1, false, "Alpha", "a.rar").deletes).toBe(
      "Deletes the downloaded file. The game folder and unpacked files stay.",
    );
  });

  it("remove_text_says_the_library_entry_is_forgotten_when_the_game_goes_too", () => {
    expect(removeText(3, true, "Alpha", "", true).warning).toBe(
      "This removes the game too, and forgets it in the library (play time and the chosen executable).",
    );
    expect(removeText(3, false, "Alpha", "", true).warning).toBeNull();
  });
});

describe("libraryHasState", () => {
  const view = (over: Partial<LibraryView>): LibraryView =>
    ({ game: "g", install: { state: "not_checked" }, executable_chosen: false, play_seconds: 0, ...over }) as LibraryView;

  it("is_true_for_installed_chosen_executable_or_play_time_only", () => {
    expect(libraryHasState(undefined)).toBe(false);
    expect(libraryHasState(view({}))).toBe(false);
    expect(libraryHasState(view({ install: { state: "installed" } }))).toBe(true);
    expect(libraryHasState(view({ executable_chosen: true }))).toBe(true);
    expect(libraryHasState(view({ play_seconds: 5 }))).toBe(true);
  });
});
