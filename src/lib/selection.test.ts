import { describe, expect, it } from "vitest";
import { pickSelection } from "./selection";

const ids = ["a", "b", "c"];

describe("pickSelection", () => {
  it("prefers the pending game, even with another selected", () => {
    expect(pickSelection(ids, { selected: "a", pending: "c", lastIndex: 0 })).toBe("c");
  });

  it("keeps the selected game when pending is absent from the list", () => {
    expect(pickSelection(ids, { selected: "b", pending: "zzz", lastIndex: 0 })).toBe("b");
    expect(pickSelection(ids, { selected: "b", pending: null, lastIndex: 0 })).toBe("b");
  });

  it("takes the game now at lastIndex when the selected one left the middle", () => {
    expect(pickSelection(["a", "c"], { selected: "b", pending: null, lastIndex: 1 })).toBe("c");
  });

  it("takes the new last game when the selected last one was removed", () => {
    expect(pickSelection(["a", "b"], { selected: "c", pending: null, lastIndex: 2 })).toBe("b");
  });

  it("returns null for an empty list", () => {
    expect(pickSelection([], { selected: "a", pending: "b", lastIndex: 3 })).toBeNull();
  });

  it("selects the first game when nothing is selected and lastIndex is 0", () => {
    expect(pickSelection(ids, { selected: null, pending: null, lastIndex: 0 })).toBe("a");
  });
});
