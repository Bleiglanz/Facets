import { describe, expect, it } from "vitest";
import { TYPES, enterTarget, groups, moveSelection, openHow, ownClick, resultCount, resultsUrl } from "./palette";

describe("result grouping", () => {
  it("puts results under the heading before them and numbers them through", () => {
    const g = groups([{ heading: "Recently changed" }, { id: "a", facet: "document" }, { id: "b", facet: "channel" }, { heading: "Results" }, { id: "c" }]);
    expect(g).toEqual([
      { heading: "Recently changed", items: [{ id: "a", facet: "document", index: 0 }, { id: "b", facet: "channel", index: 1 }] },
      { heading: "Results", items: [{ id: "c", index: 2 }] },
    ]);
    expect(resultCount(g)).toBe(3);
  });
  it("keeps a heading without results: it is the empty text", () => {
    const g = groups([{ heading: "Nothing changed recently" }]);
    expect(g).toEqual([{ heading: "Nothing changed recently", items: [] }]);
    expect(resultCount(g)).toBe(0);
  });
  it("lists the search action under 'No results'", () => {
    const g = groups([{ heading: "No results" }, { id: "palette-opt-0" }]);
    expect(g[0].items).toEqual([{ id: "palette-opt-0", index: 0 }]);
  });
  it("groups results that come before any heading", () => {
    expect(groups([{ id: "a" }, { heading: "More" }, { id: "b" }])).toEqual([
      { heading: "", items: [{ id: "a", index: 0 }] },
      { heading: "More", items: [{ id: "b", index: 1 }] },
    ]);
  });
  it("is empty for nothing", () => {
    expect(groups([])).toEqual([]);
    expect(resultCount([])).toBe(0);
  });
});

describe("keyboard movement", () => {
  it("moves down and up", () => {
    expect(moveSelection(0, 4, 1)).toBe(1);
    expect(moveSelection(2, 4, -1)).toBe(1);
  });
  it("goes round at the ends, across the groups", () => {
    expect(moveSelection(3, 4, 1)).toBe(0);
    expect(moveSelection(0, 4, -1)).toBe(3);
  });
  it("starts at the first or the last result when none is selected", () => {
    expect(moveSelection(-1, 4, 1)).toBe(0);
    expect(moveSelection(-1, 4, -1)).toBe(3);
  });
  it("selects nothing in an empty list", () => {
    expect(moveSelection(-1, 0, 1)).toBe(-1);
    expect(moveSelection(0, 0, -1)).toBe(-1);
  });
  it("Enter opens the selected result, or the first", () => {
    expect(enterTarget(2, 4)).toBe(2);
    expect(enterTarget(-1, 4)).toBe(0);
    expect(enterTarget(9, 4)).toBe(3);
    expect(enterTarget(-1, 0)).toBe(-1);
  });
});

describe("opening a result", () => {
  it("opens in the app", () => {
    expect(openHow("document", false)).toBe("in-app");
    expect(openHow(undefined, false)).toBe("in-app");
  });
  it("navigates fully to a message", () => {
    expect(openHow("message", false)).toBe("full");
  });
  it("opens a new tab with Ctrl or Cmd, whatever the kind", () => {
    expect(openHow("document", true)).toBe("tab");
    expect(openHow("message", true)).toBe("tab");
  });
  it("leaves modified and middle clicks to the browser", () => {
    const plain = { ctrlKey: false, metaKey: false, shiftKey: false, button: 0 };
    expect(ownClick(plain)).toBe(true);
    expect(ownClick({ ...plain, ctrlKey: true })).toBe(false);
    expect(ownClick({ ...plain, metaKey: true })).toBe(false);
    expect(ownClick({ ...plain, shiftKey: true })).toBe(false);
    expect(ownClick({ ...plain, button: 1 })).toBe(false);
  });
});

describe("the request", () => {
  it("carries the query and the type filter, encoded", () => {
    expect(resultsUrl("", "")).toBe("/ui/palette?q=&type=");
    expect(resultsUrl("  a&b c ", "ticket")).toBe("/ui/palette?q=a%26b%20c&type=ticket");
  });
  it("offers every kind once, 'All' first", () => {
    expect(TYPES[0]).toEqual(["", "All"]);
    expect(new Set(TYPES.map((t) => t[0])).size).toBe(TYPES.length);
  });
});
