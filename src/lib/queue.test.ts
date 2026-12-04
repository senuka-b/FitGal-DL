// Tests for the queue store: event ordering around a snapshot, resyncs, and unlistening.

import { describe, it, expect, vi } from "vitest";
import { Queue, type QueueSource } from "./queue.svelte";
import type { FileStatus, FileView, GameView, QueueEvent, QueueSnapshot } from "./api";

function file(id: string, status: FileStatus = "Queued"): FileView {
  return {
    id,
    game_id: "g1",
    filename: `${id}.bin`,
    link_id: id,
    status,
    bytes_done: 0,
    bytes_total: 100,
    attempts: 0,
    last_error: null,
  };
}

function game(id: string, files: FileView[]): GameView {
  return {
    id,
    name: id,
    folder: id,
    created_at: 0,
    status: "Queued",
    bytes_done: 0,
    bytes_total: null,
    files: files.map((f) => ({ ...f, game_id: id })),
    file_groups: [],
    origin: null,
    release: null,
    scheduled: false,
    extraction: { state: "not_started" },
    delete_archives: false,
    delete_mode: "after_all",
    moving: null,
    left_out: [],
    left_out_groups: [],
  };
}

function snap(games: GameView[], waiting: string | null = null): QueueSnapshot {
  return { games, max_concurrent: 3, resolver_waiting: waiting };
}

/** A fake source: each snapshot call waits for the test to resolve it by hand. */
function fakeSource() {
  const calls: string[] = [];
  const pending: { resolve: (s: QueueSnapshot) => void; reject: (e: unknown) => void }[] = [];
  let eventHandler: (event: QueueEvent) => void = () => {};
  let resyncHandler: () => void = () => {};
  const unlistenEvent = vi.fn();
  const unlistenResync = vi.fn();
  let releaseListeners: () => void = () => {};
  let holdListeners: Promise<void> | null = null;

  const source: QueueSource = {
    snapshot: () => {
      calls.push("snapshot");
      return new Promise<QueueSnapshot>((resolve, reject) => pending.push({ resolve, reject }));
    },
    onQueueEvent: async (handler) => {
      calls.push("onQueueEvent");
      eventHandler = handler;
      if (holdListeners) await holdListeners;
      return unlistenEvent;
    },
    onQueueResync: async (handler) => {
      calls.push("onQueueResync");
      resyncHandler = handler;
      if (holdListeners) await holdListeners;
      return unlistenResync;
    },
  };
  return {
    source,
    calls,
    pending,
    unlistenEvent,
    unlistenResync,
    emit: (event: QueueEvent) => eventHandler(event),
    resync: () => resyncHandler(),
    holdListeners: () => {
      holdListeners = new Promise<void>((resolve) => (releaseListeners = resolve));
    },
    releaseListeners: () => releaseListeners(),
  };
}

/** Lets queued promise callbacks run (microtasks only, no real timers). */
async function tick(): Promise<void> {
  for (let i = 0; i < 20; i++) await Promise.resolve();
}

describe("Queue", () => {
  it("applies events that arrive during a snapshot after it, in order", async () => {
    const fake = fakeSource();
    const queue = new Queue(fake.source, () => {});
    const connecting = queue.connect();
    await tick();
    fake.emit({ FileChanged: file("a", "Downloading") });
    fake.emit({ FileChanged: file("a", "Paused") });
    fake.pending[0].resolve(snap([game("g1", [file("a")])]));
    await connecting;
    expect(queue.games[0].files[0].status).toBe("Paused");
  });

  it("applies an event at once when no snapshot is in flight", async () => {
    const fake = fakeSource();
    const queue = new Queue(fake.source, () => {});
    const connecting = queue.connect();
    await tick();
    fake.pending[0].resolve(snap([game("g1", [file("a")])]));
    await connecting;
    fake.emit({ FileChanged: file("a", "Paused") });
    expect(queue.games[0].files[0].status).toBe("Paused");
  });

  it("keeps one copy of a game added during the snapshot", async () => {
    const fake = fakeSource();
    const queue = new Queue(fake.source, () => {});
    const connecting = queue.connect();
    await tick();
    const added = game("g1", [file("a")]);
    fake.emit({ GameAdded: added });
    fake.pending[0].resolve(snap([added]));
    await connecting;
    expect(queue.games.length).toBe(1);
  });

  it("game_changed_replaces_the_game", async () => {
    const fake = fakeSource();
    const queue = new Queue(fake.source, () => {});
    const connecting = queue.connect();
    await tick();
    const tagged = { ...game("g1", [file("a"), file("b")]), release: "The Game" };
    fake.pending[0].resolve(snap([tagged]));
    await connecting;
    fake.emit({ GameChanged: { ...game("g1", [file("a")]), release: null } });
    expect(queue.games.length).toBe(1);
    expect(queue.games[0].release).toBeNull();
    expect(queue.games[0].files.length).toBe(1);
  });

  it("game_changed_updates_the_scheduled_flag_and_waiting_file_status", async () => {
    const fake = fakeSource();
    const queue = new Queue(fake.source, () => {});
    const connecting = queue.connect();
    await tick();
    fake.pending[0].resolve(snap([game("g1", [file("a")])]));
    await connecting;
    const changed = {
      ...game("g1", [file("a", "WaitingForSchedule")]),
      scheduled: true,
      status: "WaitingForSchedule" as const,
    };
    fake.emit({ GameChanged: changed });
    expect(queue.games[0].scheduled).toBe(true);
    expect(queue.games[0].files[0].status).toBe("WaitingForSchedule");
  });

  it("runs one more round when a resync arrives during a refresh", async () => {
    const fake = fakeSource();
    const queue = new Queue(fake.source, () => {});
    const connecting = queue.connect();
    await tick();
    fake.resync();
    fake.pending[0].resolve(snap([game("old", [])]));
    await tick();
    expect(fake.pending.length).toBe(2);
    fake.pending[1].resolve(snap([game("new", [])]));
    await connecting;
    expect(fake.pending.length).toBe(2);
    expect(queue.games.map((g) => g.id)).toEqual(["new"]);
  });

  it("subscribes before it fetches", async () => {
    const fake = fakeSource();
    const queue = new Queue(fake.source, () => {});
    const connecting = queue.connect();
    await tick();
    expect(fake.calls).toEqual(["onQueueEvent", "onQueueResync", "snapshot"]);
    fake.pending[0].resolve(snap([]));
    await connecting;
  });

  it("tracks the file the resolver is waiting on", async () => {
    const fake = fakeSource();
    const queue = new Queue(fake.source, () => {});
    const connecting = queue.connect();
    await tick();
    fake.pending[0].resolve(snap([], "a"));
    await connecting;
    expect(queue.waitingFile).toBe("a");
    fake.emit({ ResolverWaiting: null });
    expect(queue.waitingFile).toBeNull();
  });

  it("forgets the speed of a file that stops downloading or is removed", async () => {
    const fake = fakeSource();
    const queue = new Queue(fake.source, () => {});
    const connecting = queue.connect();
    await tick();
    fake.pending[0].resolve(snap([game("g1", [file("a", "Downloading"), file("b", "Downloading")])]));
    await connecting;
    const progress = (id: string) => ({
      id,
      bytes_done: 10,
      bytes_total: 100,
      bytes_per_second: 5,
      seconds_left: null,
    });
    fake.emit({ Progress: [progress("a"), progress("b")] });
    expect(queue.speeds).toEqual({ a: 5, b: 5 });
    expect(queue.games[0].files[0].bytes_done).toBe(10);
    fake.emit({ FileChanged: file("a", "Paused") });
    expect(queue.speeds).toEqual({ b: 5 });
    fake.emit({ FileRemoved: "b" });
    expect(queue.speeds).toEqual({});
    expect(queue.games[0].files.length).toBe(1);
  });

  it("reports a failed snapshot and keeps listening", async () => {
    const fake = fakeSource();
    const onError = vi.fn();
    const queue = new Queue(fake.source, onError);
    const connecting = queue.connect();
    await tick();
    fake.pending[0].reject(new Error("boom"));
    await connecting;
    expect(onError).toHaveBeenCalledTimes(1);
    fake.emit({ GameAdded: game("g1", []) });
    expect(queue.games.length).toBe(1);
  });

  it("unlistens listeners that resolve after disconnect", async () => {
    const fake = fakeSource();
    fake.holdListeners();
    const queue = new Queue(fake.source, () => {});
    const connecting = queue.connect();
    await tick();
    queue.disconnect();
    fake.releaseListeners();
    await connecting;
    expect(fake.unlistenEvent).toHaveBeenCalledTimes(1);
    expect(fake.unlistenResync).toHaveBeenCalledTimes(1);
    expect(fake.pending.length).toBe(0);
  });

  it("unlistens both listeners on disconnect", async () => {
    const fake = fakeSource();
    const queue = new Queue(fake.source, () => {});
    const connecting = queue.connect();
    await tick();
    fake.pending[0].resolve(snap([]));
    await connecting;
    queue.disconnect();
    expect(fake.unlistenEvent).toHaveBeenCalledTimes(1);
    expect(fake.unlistenResync).toHaveBeenCalledTimes(1);
  });

  it("extract_progress_event_updates_percent", async () => {
    const fake = fakeSource();
    const queue = new Queue(fake.source, () => {});
    const connecting = queue.connect();
    await tick();
    const extracting = { ...game("g1", [file("a", "Done")]), extraction: { state: "extracting" as const, percent: 0 } };
    fake.pending[0].resolve(snap([extracting, game("g2", [])]));
    await connecting;
    fake.emit({ ExtractProgress: { game: "g1", percent: 42 } });
    expect(queue.games[0].extraction).toEqual({ state: "extracting", percent: 42 });
    // Late progress for a game that is no longer extracting, or is gone, changes nothing.
    fake.emit({ ExtractProgress: { game: "g2", percent: 10 } });
    expect(queue.games[1].extraction).toEqual({ state: "not_started" });
    fake.emit({ ExtractProgress: { game: "nope", percent: 10 } });
    expect(queue.games.length).toBe(2);
  });

  it("move_progress_event_updates_moving", async () => {
    const fake = fakeSource();
    const queue = new Queue(fake.source, () => {});
    const connecting = queue.connect();
    await tick();
    const moving = { ...game("g1", []), moving: { to: "/t", bytes_done: 0, bytes_total: 100 } };
    fake.pending[0].resolve(snap([moving, game("g2", [])]));
    await connecting;
    fake.emit({ MoveProgress: { game: "g1", bytes_done: 40, bytes_total: 100 } });
    expect(queue.games[0].moving).toEqual({ to: "/t", bytes_done: 40, bytes_total: 100 });
    // A game that is not moving, or is gone, is left alone.
    fake.emit({ MoveProgress: { game: "g2", bytes_done: 1, bytes_total: 2 } });
    expect(queue.games[1].moving).toBeNull();
    fake.emit({ MoveProgress: { game: "nope", bytes_done: 1, bytes_total: 2 } });
    expect(queue.games.length).toBe(2);
  });

  it("keeps how a move ended until it is cleared", async () => {
    const fake = fakeSource();
    const queue = new Queue(fake.source, () => {});
    const connecting = queue.connect();
    await tick();
    fake.pending[0].resolve(snap([game("g1", [])]));
    await connecting;
    fake.emit({ MoveFinished: { game: "g1", from: "/a", from_real: null, to: "/b" } });
    expect(queue.lastMove.g1).toEqual({ ok: true, from: "/a", to: "/b", warning: null });
    // The old copy is deleted after the move has ended; a failure comes as its own event.
    fake.emit({ MoveOldCopyLeft: { game: "g1", from: "/a", to: "/b", warning: "old copy left" } });
    expect(queue.lastMove.g1).toEqual({ ok: true, from: "/a", to: "/b", warning: "old copy left" });
    fake.emit({ MoveFailed: { game: "g1", from: "/a", left_at_target: true, reason: "no space" } });
    expect(queue.lastMove.g1).toEqual({ ok: false, from: "/a", leftAtTarget: true, reason: "no space" });
    queue.clearMove("g1");
    expect(queue.lastMove.g1).toBeUndefined();
  });
});
