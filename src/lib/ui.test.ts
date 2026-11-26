import { describe, expect, it } from "vitest";
import { coversWholeGame, removeText } from "./ui";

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
});
