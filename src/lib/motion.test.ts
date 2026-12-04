import { describe, it, expect } from "vitest";
import type { Extraction, GameStatus, GameView } from "./api";
import { becameDone, completionStage, gameCompleted, staggerDelayMs } from "./motion";

function game(status: GameStatus, extraction: Extraction, filename = "a.rar"): GameView {
  return {
    id: "g",
    name: "G",
    folder: "/g",
    created_at: 0,
    status,
    bytes_done: 0,
    bytes_total: null,
    files: [
      {
        id: "f",
        game_id: "g",
        filename,
        link_id: "l",
        status: status === "Done" ? "Done" : "Queued",
        bytes_done: 0,
        bytes_total: null,
        attempts: 0,
        last_error: null,
      },
    ],
    file_groups: [],
    origin: null,
    release: null,
    scheduled: false,
    extraction,
    delete_archives: false,
    delete_mode: "after_all",
    moving: null,
    left_out: [],
    left_out_groups: [],
  };
}

describe("completionStage", () => {
  it("is 0 until the game is Done", () => {
    expect(completionStage(game("Active", { state: "not_started" }))).toBe(0);
  });
  it("is 1 when downloaded and not extracted", () => {
    expect(completionStage(game("Done", { state: "not_started" }))).toBe(1);
    expect(completionStage(game("Done", { state: "extracting", percent: 40 }))).toBe(1);
  });
  it("is 2 when extraction is done", () => {
    expect(completionStage(game("Done", { state: "done", archives_removed: false }))).toBe(2);
  });
  it("ignores extraction for a game without an archive", () => {
    const extracted: Extraction = { state: "done", archives_removed: false };
    expect(completionStage(game("Done", extracted, "a.bin"))).toBe(1);
  });
});

describe("gameCompleted", () => {
  it("is false on first render", () => {
    expect(gameCompleted(null, 1)).toBe(false);
    expect(gameCompleted(null, 2)).toBe(false);
  });
  it("is true when the stage goes up", () => {
    expect(gameCompleted(0, 1)).toBe(true);
    expect(gameCompleted(1, 2)).toBe(true);
  });
  it("is false when the stage stays or drops", () => {
    expect(gameCompleted(1, 1)).toBe(false);
    expect(gameCompleted(2, 1)).toBe(false);
    expect(gameCompleted(1, 0)).toBe(false);
  });
});

describe("staggerDelayMs", () => {
  it("steps 18 ms per index", () => {
    expect(staggerDelayMs(0)).toBe(0);
    expect(staggerDelayMs(1)).toBe(18);
    expect(staggerDelayMs(3)).toBe(54);
  });
  it("caps at index 8", () => {
    expect(staggerDelayMs(8)).toBe(144);
    expect(staggerDelayMs(9)).toBe(144);
    expect(staggerDelayMs(1000)).toBe(144);
    expect(staggerDelayMs(Infinity)).toBe(144);
  });
  it("is never negative or NaN", () => {
    expect(staggerDelayMs(-1)).toBe(0);
    expect(staggerDelayMs(-Infinity)).toBe(0);
    expect(staggerDelayMs(NaN)).toBe(0);
  });
  it("floors fractions", () => {
    expect(staggerDelayMs(2.9)).toBe(36);
    expect(staggerDelayMs(0.5)).toBe(0);
  });
});

describe("becameDone", () => {
  it("is false on first render", () => {
    expect(becameDone(null, "Done")).toBe(false);
  });
  it("is true on a transition into Done", () => {
    expect(becameDone("Queued", "Done")).toBe(true);
    expect(becameDone("Downloading", "Done")).toBe(true);
    expect(becameDone({ Retrying: { attempt: 1 } }, "Done")).toBe(true);
  });
  it("is false from Done to Done", () => {
    expect(becameDone("Done", "Done")).toBe(false);
  });
  it("is false for any other target", () => {
    expect(becameDone("Downloading", { Failed: "network" })).toBe(false);
    expect(becameDone("Queued", "Paused")).toBe(false);
    expect(becameDone("Done", "Queued")).toBe(false);
  });
});
