import tokens from "../styles/tokens.css?raw";
import { describe, it, expect } from "vitest";
import type { Extraction, FailReason, FileStatus, FileView, GameView } from "./api";
import {
  activeFileCount,
  barSegments,
  countSummary,
  extractAction,
  failReasonWord,
  fileActions,
  fileStatusKey,
  fileStatusText,
  gameBytes,
  gameExtraction,
  gamePercent,
  gameSecondsLeft,
  gameSpeed,
  gameStatus,
  gameStatusKey,
  hasArchive,
  isActive,
  primaryAction,
  gameSidebarLine,
  sidebarLine,
  totalSpeed,
  groupPercent,
  groupStatus,
  groupStatusText,
} from "./status";
import { formatSpeed } from "./format";

let counter = 0;
function file(
  status: FileStatus,
  done = 0,
  total: number | null = 100,
  lastError: string | null = null,
): FileView {
  counter += 1;
  return {
    id: `f${counter}`,
    game_id: "g",
    filename: `file${counter}.bin`,
    link_id: `l${counter}`,
    status,
    bytes_done: done,
    bytes_total: total,
    attempts: 0,
    last_error: lastError,
  };
}

const retrying: FileStatus = { Retrying: { attempt: 2 } };
const failed: FileStatus = { Failed: "network" };

describe("gameStatus", () => {
  it("is Done for a game with no files", () => {
    expect(gameStatus([])).toBe("Done");
  });
  it("puts WaitingForUser above Downloading", () => {
    expect(gameStatus([file("WaitingForUser"), file("Downloading")])).toBe("WaitingForUser");
  });
  it("puts Active above Retrying", () => {
    expect(gameStatus([file(retrying), file("Downloading")])).toBe("Active");
  });
  it("puts Retrying above Failed", () => {
    expect(gameStatus([file(retrying), file(failed)])).toBe("Retrying");
  });
  it("counts failed files and puts Failed above Paused", () => {
    expect(gameStatus([file(failed), file(failed), file("Paused")])).toEqual({
      Failed: { count: 2 },
    });
  });
  it("puts Paused above Queued", () => {
    expect(gameStatus([file("Paused"), file("Queued")])).toBe("Paused");
  });
  it("puts Queued above Done", () => {
    expect(gameStatus([file("Queued"), file("Done")])).toBe("Queued");
  });
});

describe("status keys", () => {
  it("maps file statuses to colour keys", () => {
    expect(fileStatusKey("Downloading")).toBe("downloading");
    expect(fileStatusKey("Verifying")).toBe("downloading");
    expect(fileStatusKey("Resolving")).toBe("resolving");
    expect(fileStatusKey(retrying)).toBe("resolving");
    expect(fileStatusKey("WaitingForUser")).toBe("waiting");
    expect(fileStatusKey(failed)).toBe("failed");
    expect(fileStatusKey("Queued")).toBe("queued");
    expect(fileStatusKey("Paused")).toBe("paused");
    expect(fileStatusKey("Done")).toBe("done");
  });
  it("maps game statuses to colour keys", () => {
    expect(gameStatusKey("Active")).toBe("downloading");
    expect(gameStatusKey("Retrying")).toBe("resolving");
    expect(gameStatusKey("WaitingForUser")).toBe("waiting");
    expect(gameStatusKey({ Failed: { count: 1 } })).toBe("failed");
    expect(gameStatusKey("Paused")).toBe("paused");
    expect(gameStatusKey("Queued")).toBe("queued");
    expect(gameStatusKey("Done")).toBe("done");
  });
  it("knows which file statuses are active", () => {
    for (const status of ["Resolving", "WaitingForUser", "Downloading", "Verifying", retrying] as FileStatus[]) {
      expect(isActive(status)).toBe(true);
    }
    for (const status of ["Queued", "Paused", "Done", failed] as FileStatus[]) {
      expect(isActive(status)).toBe(false);
    }
  });
});

describe("fileStatusText", () => {
  const speed = 3_200_000;
  it("words the simple statuses", () => {
    expect(fileStatusText(file("Queued"), speed)).toBe("queued");
    expect(fileStatusText(file("Resolving"), speed)).toBe("resolving");
    expect(fileStatusText(file("WaitingForUser"), speed)).toBe("waiting for you");
    expect(fileStatusText(file("Verifying"), speed)).toBe("verifying");
    expect(fileStatusText(file("Done"), speed)).toBe("done");
  });
  it("shows percent and speed while downloading", () => {
    expect(fileStatusText(file("Downloading", 45), speed)).toBe("downloading · 45% · 3.2 MB/s");
  });
  it("leaves out the percent when the total is unknown", () => {
    expect(fileStatusText(file("Downloading", 45, null), speed)).toBe("downloading · 3.2 MB/s");
  });
  it("leaves out the speed when there is none", () => {
    expect(fileStatusText(file("Downloading", 45), null)).toBe("downloading · 45%");
  });
  it("shows the attempt while retrying", () => {
    expect(fileStatusText(file(retrying), speed)).toBe("retrying, attempt 2");
  });
  it("shows kept progress while paused", () => {
    expect(fileStatusText(file("Paused", 45), speed)).toBe("paused · 45%");
    expect(fileStatusText(file("Paused", 0), speed)).toBe("paused");
  });
  it("shows the reason for a failure", () => {
    expect(fileStatusText(file(failed), speed)).toBe("failed · network");
  });
  it("shows untrusted domain as the reason for a failure", () => {
    expect(fileStatusText(file({ Failed: "untrusted_domain" }), speed)).toBe(
      "failed · untrusted domain",
    );
  });
});

describe("failReasonWord", () => {
  it("has a short word for every reason", () => {
    const words: [FailReason, string][] = [
      ["file_removed", "removed by host"],
      [{ http_status: 503 }, "HTTP 503"],
      ["size_mismatch", "size mismatch"],
      ["incomplete", "incomplete"],
      ["network", "network"],
      ["unexpected_body", "unexpected page"],
      ["destination_exists", "file already exists"],
      ["io", "disk error"],
      ["resolver_unavailable", "browser unavailable"],
      ["retries_exhausted", "retries exhausted"],
      ["untrusted_domain", "untrusted domain"],
    ];
    for (const [reason, word] of words) expect(failReasonWord(reason)).toBe(word);
  });
});

describe("countSummary", () => {
  it("groups files and leaves out empty groups", () => {
    const files = [
      ...Array.from({ length: 9 }, () => file("Done")),
      file("Downloading"),
      file("Resolving"),
      file(retrying),
      file("Queued"),
      file(failed),
    ];
    expect(countSummary(files)).toEqual([
      { key: "done", count: 9, word: "done" },
      { key: "downloading", count: 3, word: "active" },
      { key: "queued", count: 1, word: "queued" },
      { key: "failed", count: 1, word: "failed" },
    ]);
  });
});

describe("barSegments", () => {
  it("builds fractions per status group with a failed mark", () => {
    const files = [file("Done"), file("Downloading", 50), file("Queued"), file(failed, 0)];
    expect(barSegments(files)).toEqual([
      { key: "done", fraction: 0.25, minMark: false },
      { key: "downloading", fraction: 0.125, minMark: false },
      { key: "failed", fraction: 0, minMark: true },
    ]);
  });
  it("orders by status, not file order", () => {
    const keys = barSegments([file("Paused", 50), file("Done")]).map((s) => s.key);
    expect(keys).toEqual(["done", "paused"]);
  });
  it("adds nothing for a downloading file with unknown total", () => {
    expect(barSegments([file("Downloading", 50, null)])).toEqual([]);
  });
  it("is empty for no files", () => {
    expect(barSegments([])).toEqual([]);
  });
});

describe("game totals", () => {
  it("sums bytes and reports an unknown total", () => {
    expect(gameBytes([file("Done", 100), file("Downloading", 50, 300)])).toEqual({
      done: 150,
      total: 400,
    });
    expect(gameBytes([file("Done", 100), file("Downloading", 50, null)])).toEqual({
      done: 150,
      total: null,
    });
  });
  it("uses bytes for the percent when every total is known", () => {
    expect(gamePercent([file("Done", 100), file("Downloading", 50, 300)])).toBe(0.375);
  });
  it("falls back to file share when a total is unknown", () => {
    expect(gamePercent([file("Downloading", 50), file("Queued", 0, null)])).toBe(0.25);
  });
  it("is 0 for no files", () => {
    expect(gamePercent([])).toBe(0);
  });
});

describe("speed and time left", () => {
  it("sums speeds and divides the remaining bytes", () => {
    const a = file("Downloading", 100, 100);
    const b = file("Downloading", 100, 300);
    const files = [a, b];
    const speeds = { [a.id]: 50, [b.id]: 0 };
    expect(gameSpeed(files, speeds)).toBe(50);
    // remaining: 0 + 200 bytes at 50 B/s
    expect(gameSecondsLeft(files, speeds)).toBe(4);
  });
  it("is null when a total is unknown", () => {
    const a = file("Downloading", 10, null);
    expect(gameSecondsLeft([a], { [a.id]: 50 })).toBeNull();
  });
  it("is null when nothing moves", () => {
    const a = file("Downloading", 10);
    expect(gameSecondsLeft([a], { [a.id]: 0 })).toBeNull();
    expect(gameSecondsLeft([a], {})).toBeNull();
  });
  it("sums all speeds", () => {
    expect(totalSpeed({ a: 1, b: 2 })).toBe(3);
  });
});

describe("fileActions", () => {
  it("offers pause, remove and copyLink while downloading", () => {
    expect(fileActions(file("Downloading"))).toEqual(["pause", "remove", "copyLink"]);
  });
  it("offers start and replaceLink for a paused file", () => {
    expect(fileActions(file("Paused"))).toEqual([
      "start",
      "redownload",
      "remove",
      "copyLink",
      "replaceLink",
    ]);
  });
  it("offers retry, replaceLink and copyError for a failed file", () => {
    expect(fileActions(file(failed, 0, 100, "boom"))).toEqual([
      "retry",
      "redownload",
      "remove",
      "copyLink",
      "replaceLink",
      "copyError",
    ]);
  });
  it("offers redownload for a done file", () => {
    expect(fileActions(file("Done"))).toEqual(["redownload", "remove", "copyLink"]);
  });
  it("puts copyError last whenever there is an error", () => {
    const actions = fileActions(file("Paused", 0, 100, "boom"));
    expect(actions[actions.length - 1]).toBe("copyError");
  });
  it("file_actions_offer_replace_link_only_for_failed_and_paused_files", () => {
    const offered: FileStatus[] = [failed, { Failed: { http_status: 404 } }, "Paused"];
    const hidden: FileStatus[] = [
      "Queued",
      "Resolving",
      "WaitingForUser",
      "Downloading",
      "Verifying",
      retrying,
      "WaitingForSchedule",
      "Done",
    ];
    for (const status of offered) expect(fileActions(file(status))).toContain("replaceLink");
    for (const status of hidden) expect(fileActions(file(status))).not.toContain("replaceLink");
    for (const status of [...offered, ...hidden]) expect(fileActions(file(status))).toContain("copyLink");
  });
});

describe("primaryAction", () => {
  it("pauses when anything is active or queued", () => {
    expect(primaryAction([file("Queued"), file("Done")])).toBe("pause");
    expect(primaryAction([file("WaitingForUser")])).toBe("pause");
  });
  it("resumes when something is paused", () => {
    expect(primaryAction([file("Paused"), file(failed)])).toBe("resume");
  });
  it("retries when only failures remain", () => {
    expect(primaryAction([file(failed), file("Done")])).toBe("retry");
  });
  it("is null when nothing can be done", () => {
    expect(primaryAction([file("Done")])).toBeNull();
    expect(primaryAction([])).toBeNull();
  });
});

describe("scheduled statuses", () => {
  it("maps the file status to the scheduled colour key", () => {
    expect(fileStatusKey("WaitingForSchedule")).toBe("scheduled");
  });
  it("maps the game status to the scheduled colour key", () => {
    expect(gameStatusKey("WaitingForSchedule")).toBe("scheduled");
  });
  it("does not count a waiting file as active", () => {
    expect(isActive("WaitingForSchedule")).toBe(false);
  });
  it("puts WaitingForSchedule above Paused and Queued but below Failed", () => {
    expect(gameStatus([file("Paused"), file("WaitingForSchedule"), file("Queued")])).toBe(
      "WaitingForSchedule",
    );
    expect(gameStatus([file("WaitingForSchedule"), file(failed)])).toEqual({ Failed: { count: 1 } });
  });
  it("puts Retrying and Downloading above WaitingForSchedule", () => {
    expect(gameStatus([file("WaitingForSchedule"), file(retrying)])).toBe("Retrying");
    expect(gameStatus([file("WaitingForSchedule"), file("Downloading")])).toBe("Active");
  });
  it("words the file status, with the opening time when one is given", () => {
    const waiting = file("WaitingForSchedule", 45);
    expect(fileStatusText(waiting, null)).toBe("waiting for schedule");
    expect(fileStatusText(waiting, null, "05:00")).toBe("waiting for schedule · opens 05:00");
  });
  it("leaves out the word opens when the opening is on another day", () => {
    const waiting = file("WaitingForSchedule", 45);
    expect(fileStatusText(waiting, null, "Fri 01:26")).toBe("waiting for schedule · Fri 01:26");
    expect(sidebarLine([waiting], {}, "Fri 01:26").text).toBe("waiting for schedule · Fri 01:26");
  });
  it("counts waiting files after active and before queued", () => {
    const files = [file("Queued"), file("WaitingForSchedule"), file("WaitingForSchedule"), file("Downloading")];
    expect(countSummary(files)).toEqual([
      { key: "downloading", count: 1, word: "active" },
      { key: "scheduled", count: 2, word: "waiting for schedule" },
      { key: "queued", count: 1, word: "queued" },
    ]);
  });
  it("draws waiting files with the scheduled colour, after downloading and before paused", () => {
    const files = [file("Paused", 50), file("WaitingForSchedule", 50), file("Downloading", 50)];
    expect(barSegments(files).map((segment) => segment.key)).toEqual([
      "downloading",
      "scheduled",
      "paused",
    ]);
  });
  it("offers pause and copyLink for a waiting file", () => {
    expect(fileActions(file("WaitingForSchedule"))).toEqual(["pause", "copyLink"]);
  });
  it("keeps copyError last after pause and copyLink for a waiting file with an error", () => {
    expect(fileActions(file("WaitingForSchedule", 0, 100, "boom"))).toEqual(["pause", "copyLink", "copyError"]);
  });
  it("makes pause the primary action of a waiting game", () => {
    expect(primaryAction([file("WaitingForSchedule"), file("Done")])).toBe("pause");
  });
});

describe("sidebarLine", () => {
  // Two files of 100 bytes each: 62% by bytes when 124 are done.
  function pair(first: FileStatus, second: FileStatus = "Downloading") {
    return [file(first, 62), file(second, 62)];
  }

  it("shows percent and time while active", () => {
    const files = [file("Downloading", 62, 100)];
    const line = sidebarLine(files, { [files[0].id]: 1 });
    // 38 bytes left at 1 B/s -> 38 s
    expect(line).toEqual({ text: "62% · 38 s", key: "downloading", failedNote: null });
  });
  it("shows only the percent when the time is unknown", () => {
    const files = [file("Downloading", 62)];
    expect(sidebarLine(files, {}).text).toBe("62%");
  });
  it("adds a failed note while still active", () => {
    const files = [file("Downloading", 62), file(failed, 62), file(failed, 62)];
    expect(sidebarLine(files, {}).failedNote).toBe("2 failed");
  });
  it("says waiting for you", () => {
    expect(sidebarLine(pair("WaitingForUser"), {})).toMatchObject({
      text: "waiting for you",
      key: "waiting",
    });
  });
  it("says retrying with the percent", () => {
    expect(sidebarLine(pair(retrying, "Paused"), {})).toEqual({
      text: "retrying · 62%",
      key: "resolving",
      failedNote: null,
    });
  });
  it("counts failures when only failures are left", () => {
    const files = [file(failed), file(failed), file(failed)];
    expect(sidebarLine(files, {})).toEqual({ text: "3 failed", key: "failed", failedNote: null });
  });
  it("says paused with the percent", () => {
    expect(sidebarLine(pair("Paused", "Paused"), {})).toMatchObject({
      text: "paused · 62%",
      key: "paused",
    });
  });
  it("shows the size when done", () => {
    const files = [file("Done", 9_200_000_000, 9_200_000_000), file("Done", 9_200_000_000, 9_200_000_000)];
    expect(sidebarLine(files, {})).toMatchObject({ text: "done · 18.4 GB", key: "done" });
  });
  it("says done for no files", () => {
    expect(sidebarLine([], {}).text).toBe("done");
  });
  it("says queued", () => {
    expect(sidebarLine([file("Queued")], {})).toMatchObject({ text: "queued", key: "queued" });
  });
  it("says waiting for schedule with the opening time", () => {
    const files = pair("WaitingForSchedule", "WaitingForSchedule");
    expect(sidebarLine(files, {}, "05:00")).toEqual({
      text: "waiting for schedule · opens 05:00",
      key: "scheduled",
      failedNote: null,
    });
  });
  it("leaves out the opening time when the window is not enabled", () => {
    expect(sidebarLine(pair("WaitingForSchedule", "Queued"), {}).text).toBe("waiting for schedule");
  });
});

describe("activeFileCount", () => {
  it("counts active files across games but not queued or paused", () => {
    const game = (files: FileView[]) => ({ files }) as GameView;
    const games = [
      game([file("Resolving"), file("WaitingForUser"), file("Queued")]),
      game([file("Downloading"), file("Verifying"), file(retrying), file("Paused")]),
    ];
    expect(activeFileCount(games)).toBe(5);
  });
});

function named(filename: string, status: FileStatus = "Done"): FileView {
  return { ...file(status), filename };
}

function extractGame(
  extraction: Extraction,
  status: GameView["status"] = "Done",
  filenames: string[] = ["g.part1.rar", "g.part2.rar"],
): GameView {
  return {
    status,
    extraction,
    files: filenames.map((name) => named(name)),
  } as GameView;
}

describe("gameExtraction", () => {
  it("no_extraction_layer_while_files_are_still_downloading", () => {
    const game = extractGame({ state: "not_started" }, "Active");
    expect(gameExtraction(game)).toBeNull();
    expect(extractAction(game)).toBeNull();
  });
  it("done_game_with_archives_and_not_started_offers_extract", () => {
    const layer = gameExtraction(extractGame({ state: "not_started" }));
    expect(layer).toEqual({ key: "done", word: "done", percent: null, action: "extract" });
  });
  it("extracting_shows_percent_word_and_cancel", () => {
    const layer = gameExtraction(extractGame({ state: "extracting", percent: 42 }));
    expect(layer).toEqual({ key: "extracting", word: "extracting · 42%", percent: 42, action: "cancel" });
  });
  it("failed_needs_password_offers_password_dialog", () => {
    for (const reason of ["needs_password", "wrong_password"] as const) {
      const game = extractGame({ state: "failed", reason, message: "m" });
      expect(gameExtraction(game)).toEqual({
        key: "waiting",
        word: "needs password",
        percent: null,
        action: "password",
      });
      expect(extractAction(game)).toBe("password");
    }
  });
  it("failed_other_offers_retry_with_short_reason_word", () => {
    const layer = gameExtraction(extractGame({ state: "failed", reason: "missing_parts", message: "m" }));
    expect(layer).toEqual({
      key: "failed",
      word: "extraction failed: missing parts",
      percent: null,
      action: "retry",
    });
    const none = gameExtraction(extractGame({ state: "failed", reason: "no_extractor", message: "m" }));
    expect(none?.word).toBe("no extractor found");
    expect(none?.action).toBe("retry");
  });
  it("interrupted_offers_extract_and_says_interrupted", () => {
    const layer = gameExtraction(extractGame({ state: "interrupted" }));
    expect(layer).toEqual({
      key: "failed",
      word: "extraction interrupted",
      percent: null,
      action: "extract",
    });
  });
  it("extracted_done_offers_nothing_and_says_extracted", () => {
    const layer = gameExtraction(extractGame({ state: "done", archives_removed: false }));
    expect(layer).toEqual({ key: "done", word: "extracted", percent: null, action: null });
  });
  it("archives_removed_done_offers_nothing", () => {
    const layer = gameExtraction(extractGame({ state: "done", archives_removed: true }));
    expect(layer?.action).toBeNull();
    expect(layer?.word).toBe("extracted");
  });
  it("game_without_archives_has_no_layer", () => {
    const game = extractGame({ state: "not_started" }, "Done", ["setup.exe", "fg-optional-a.bin"]);
    expect(gameExtraction(game)).toBeNull();
    expect(extractAction(game)).toBeNull();
  });
});

describe("hasArchive", () => {
  const has = (...names: string[]) => hasArchive(names.map((name) => named(name)));
  it("has_archive_matches_part_rar_7z_001_zip_and_ignores_bin", () => {
    expect(has("g.part01.rar")).toBe(true);
    expect(has("G.PART1.RAR")).toBe(true);
    expect(has("g.rar", "g.r00")).toBe(true);
    expect(has("g.7z.001")).toBe(true);
    expect(has("a.zip")).toBe(true);
    expect(has("b.7z")).toBe(true);
    expect(has("fg-optional-a.bin", "setup.exe")).toBe(false);
    expect(has()).toBe(false);
  });
  it("ignores_names_with_path_separators_and_bad_numbers", () => {
    expect(has("../evil.zip", "a/b.zip", "a\\b.7z", "..x.rar")).toBe(false);
    expect(has("g.part0.rar", "g.partx.rar", "g.7z.000", "g.7z.abc", "g.r0")).toBe(false);
  });
});

describe("gameSidebarLine", () => {
  it("keeps_the_download_word_when_extraction_has_not_started", () => {
    const line = gameSidebarLine(extractGame({ state: "not_started" }), {});
    expect(line.key).toBe("done");
    expect(line.text.startsWith("done")).toBe(true);
  });
  it("shows_the_extraction_word_and_colour", () => {
    const line = gameSidebarLine(extractGame({ state: "extracting", percent: 42 }), {});
    expect(line).toEqual({ text: "extracting · 42%", key: "extracting", failedNote: null });
    expect(gameSidebarLine(extractGame({ state: "done", archives_removed: false }), {}).text).toBe("extracted");
    const password = extractGame({ state: "failed", reason: "needs_password", message: "m" });
    expect(gameSidebarLine(password, {}).key).toBe("waiting");
  });
  it("falls_back_to_the_download_line_while_downloading", () => {
    const game = extractGame({ state: "extracting", percent: 5 }, "Active");
    expect(gameSidebarLine(game, {})).toEqual(sidebarLine(game.files, {}));
  });
  it("moving_game_shows_moving_percent", () => {
    const game = {
      ...extractGame({ state: "not_started" }),
      moving: { to: "/d/G", bytes_done: 250, bytes_total: 1000 },
    };
    expect(gameSidebarLine(game, {})).toEqual({ text: "Moving 25%", key: "extracting", failedNote: null });
    const rename = { ...game, moving: { to: "/d/G", bytes_done: 0, bytes_total: 0 } };
    expect(gameSidebarLine(rename, {}).text).toBe("Moving…");
  });
});

describe("tile edge tokens", () => {
  const hasToken = (key: string) => new RegExp(`--st-${key}:`).test(tokens);
  it("has an --st-<key> token for every status key a game line or file can return", () => {
    const keys = new Set<string>();
    const fileStatuses: FileStatus[] = [
      "Queued",
      "Resolving",
      "WaitingForUser",
      "Downloading",
      "Verifying",
      retrying,
      "Paused",
      "WaitingForSchedule",
      failed,
      "Done",
    ];
    for (const status of fileStatuses) {
      keys.add(fileStatusKey(status));
      keys.add(gameSidebarLine({ files: [file(status)], status: "Active" } as GameView, {}).key);
    }
    const extractions: Extraction[] = [
      { state: "not_started" },
      { state: "extracting", percent: 1 },
      { state: "interrupted" },
      { state: "done", archives_removed: false },
      { state: "failed", reason: "needs_password", message: "m" },
      { state: "failed", reason: "corrupt", message: "m" },
    ];
    for (const extraction of extractions) keys.add(gameSidebarLine(extractGame(extraction), {}).key);
    expect(keys.has("extracting")).toBe(true);
    expect(keys.has("scheduled")).toBe(true);
    for (const key of keys) expect(hasToken(key), `--st-${key}`).toBe(true);
  });
});

describe("groups", () => {
  it("groupStatus: a failed piece makes the group failed", () => {
    const files = [file("Done"), file(failed), file("Done")];
    expect(gameStatusKey(groupStatus(files))).toBe("failed");
    expect(groupStatus(files)).toEqual({ Failed: { count: 1 } });
  });
  it("groupStatus: a failed piece beats an active one on the collapsed group", () => {
    expect(groupStatus([file("Downloading"), file(failed)])).toEqual({ Failed: { count: 1 } });
  });
  it("groupStatus: without failures it matches gameStatus", () => {
    const files = [file("Done"), file("Paused")];
    expect(groupStatus(files)).toEqual(gameStatus(files));
    const active = [file("Done"), file("Downloading")];
    expect(groupStatus(active)).toEqual(gameStatus(active));
  });
  it("groupPercent is null when any total is unknown", () => {
    expect(groupPercent([file("Paused", 50, 100), file("Paused", 0, null)])).toBeNull();
  });
  it("groupPercent is the whole percent of the summed bytes", () => {
    expect(groupPercent([file("Paused", 50, 100), file("Paused", 25, 100)])).toBe(37);
    expect(groupPercent([file("Done", 100, 100), file("Done", 100, 100)])).toBe(100);
  });
  it("groupStatusText says how many pieces failed, else the percent and speed", () => {
    expect(groupStatusText([file(failed), file("Done")], 0)).toBe("1 failed");
    const files = [file("Downloading", 50, 100), file("Queued", 0, 100)];
    expect(groupStatusText(files, 2_000_000)).toBe(`downloading · 25% · ${formatSpeed(2_000_000)}`);
    expect(groupStatusText([file("Done"), file("Done")], 0)).toBe("done");
  });
});
