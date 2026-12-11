import { describe, expect, it } from "vitest";
import { applyControl, changedSinceSaved, chartKeys, complete, dateColumns, defaultGroup, gridSpec, groupable, numberColumns, parseKey, saved, snapshot, track, viewSpec, type Config, type ViewColumn } from "./viewconfig";

const columns: ViewColumn[] = [
  { id: 1, name: "Title", kind: "text", primary: true },
  { id: 2, name: "Priority", kind: "text" },
  { id: 3, name: "Done", kind: "boolean" },
  { id: 4, name: "Owner", kind: "relation" },
  { id: 5, name: "Attachment", kind: "file", file: true, multi: true },
  { id: 6, name: "Due", kind: "date" },
  { id: 7, name: "Seen", kind: "timestamp" },
  { id: 8, name: "Size", kind: "integer" },
  { id: 9, name: "Cost", kind: "numeric" },
  { id: 10, name: "Notes", kind: "richtext" },
];

describe("what a view can use", () => {
  it("groups by state first, then text, checkbox and relation columns", () => {
    expect(groupable(columns, true).map((g) => g.key)).toEqual(["state", 2, 3, 4]);
    expect(groupable(columns, false).map((g) => g.key)).toEqual([2, 3, 4]);
    expect(defaultGroup(columns, true)).toBe("state");
    expect(defaultGroup(columns, false)).toBe(2);
    expect(defaultGroup([columns[0]], false)).toBeNull();
  });
  it("groups by select columns before the others, and never by a relation with several targets", () => {
    const more: ViewColumn[] = [...columns, { id: 11, name: "Stage", kind: "choice" }, { id: 12, name: "Reviewers", kind: "relation", multi: true }];
    expect(groupable(more, true).map((g) => g.key)).toEqual(["state", 11, 2, 3, 4]);
    expect(defaultGroup(more, false)).toBe(11);
    expect(chartKeys(more, false).map((k) => k.key)).toEqual([1, 2, 3, 4, 6, 7, 8, 9, 11, "created_by", "created_at"]);
    // A board that was grouped by a column that since holds several targets starts over.
    expect(complete("board", { group_by: 12 }, more, false).group_by).toBe(11);
    expect(complete("chart", { chart: { type: "bar", x: 12, series: 5 } }, more, false).chart).toMatchObject({ x: 1, series: null });
  });
  it("knows date and number columns", () => {
    expect(dateColumns(columns).map((c) => c.id)).toEqual([6, 7]);
    expect(numberColumns(columns).map((c) => c.id)).toEqual([8, 9]);
  });
  it("draws charts by anything but rich text and files, and by who and when", () => {
    expect(chartKeys(columns, true).map((k) => k.key)).toEqual(["state", 1, 2, 3, 4, 6, 7, 8, 9, "created_by", "created_at"]);
    expect(chartKeys([], false).map((k) => k.key)).toEqual(["created_by", "created_at"]);
  });
  it("reads keys from select values", () => {
    expect(parseKey("")).toBeNull();
    expect(parseKey("12")).toBe(12);
    expect(parseKey("state")).toBe("state");
    expect(parseKey("created_at")).toBe("created_at");
  });
});

describe("complete", () => {
  it("gives a board its grouping, and replaces one that is not possible", () => {
    expect(complete("board", {}, columns, true).group_by).toBe("state");
    expect(complete("board", { group_by: 3 }, columns, true).group_by).toBe(3);
    expect(complete("board", { group_by: 8 }, columns, true).group_by).toBe("state");
    expect(complete("board", { group_by: "state" }, columns, false).group_by).toBe(2);
    expect(complete("board", {}, [], false).group_by).toBeNull();
  });
  it("gives a calendar its date column", () => {
    expect(complete("calendar", {}, columns, false).date).toBe(6);
    expect(complete("calendar", { date: 7 }, columns, false).date).toBe(7);
    expect(complete("calendar", { date: 2 }, columns, false).date).toBe(6);
    expect(complete("calendar", { date: 6 }, [columns[0]], false).date).toBeNull();
  });
  it("gives a chart bars, a first key and a count", () => {
    expect(complete("chart", {}, columns, true).chart).toEqual({ type: "bar", x: "state", y: { agg: "count" } });
    expect(complete("chart", { chart: null }, columns, false).chart).toEqual({ type: "bar", x: 1, y: { agg: "count" } });
  });
  it("repairs a chart that names what does not exist", () => {
    const c = complete("chart", { chart: { type: "radar", x: 99, y: { agg: "median" }, series: 77 } }, columns, true).chart!;
    expect(c).toEqual({ type: "bar", x: "state", y: { agg: "count" }, series: null });
  });
  it("gives a sum its number column, or counts when there is none", () => {
    expect(complete("chart", { chart: { type: "bar", x: 2, y: { agg: "sum" } } }, columns, false).chart!.y).toEqual({ agg: "sum", column: 8 });
    expect(complete("chart", { chart: { type: "bar", x: 2, y: { agg: "avg", column: 9 } } }, columns, false).chart!.y).toEqual({ agg: "avg", column: 9 });
    expect(complete("chart", { chart: { type: "bar", x: 2, y: { agg: "sum", column: 2 } } }, columns, false).chart!.y).toEqual({ agg: "sum", column: 8 });
    expect(complete("chart", { chart: { type: "bar", x: 2, y: { agg: "max" } } }, columns.slice(0, 4), false).chart!.y).toEqual({ agg: "count" });
  });
  it("lets a single number go without a key, and keeps a valid series", () => {
    expect(complete("chart", { chart: { type: "number" } }, columns, false).chart).toEqual({ type: "number", y: { agg: "count" } });
    expect(complete("chart", { chart: { type: "line", x: "created_at", series: 2 } }, columns, false).chart!.series).toBe(2);
  });
  it("leaves a grid alone", () => {
    expect(complete("grid", { columns: [1] }, columns, true)).toEqual({ columns: [1] });
  });
});

describe("controls", () => {
  const chart = (): Config => ({ chart: { type: "bar", x: 2, y: { agg: "count" }, series: 3 } });
  it("group by", () => {
    expect(applyControl({}, "group_by", "4").group_by).toBe(4);
    expect(applyControl({}, "group_by", "state").group_by).toBe("state");
  });
  it("sort, and no sort", () => {
    expect(applyControl({}, "sort", "8:desc").sorts).toEqual([{ column: 8, dir: "desc" }]);
    expect(applyControl({}, "sort", "2:asc").sorts).toEqual([{ column: 2, dir: "asc" }]);
    expect(applyControl({ sorts: [{ column: 8 }] }, "sort", "").sorts).toEqual([]);
  });
  it("date column", () => {
    expect(applyControl({}, "date", "7").date).toBe(7);
  });
  it("chart type, key, value and series", () => {
    expect(applyControl(chart(), "type", "pie").chart!.type).toBe("pie");
    expect(applyControl(chart(), "x", "created_by").chart!.x).toBe("created_by");
    expect(applyControl(chart(), "agg", "sum").chart!.y).toEqual({ agg: "sum", column: null });
    expect(applyControl(chart(), "y", "9").chart!.y).toEqual({ agg: "count", column: 9 });
    expect(applyControl({ chart: { type: "bar" } }, "y", "9").chart!.y).toEqual({ agg: "sum", column: 9 });
    expect(applyControl(chart(), "series", "").chart!.series).toBeNull();
    expect(applyControl(chart(), "series", "4").chart!.series).toBe(4);
  });
  it("a key that is also the series ends the series", () => {
    expect(applyControl(chart(), "x", "3").chart).toMatchObject({ x: 3, series: null });
  });
  it("chart controls do nothing without a chart, unknown controls nothing at all", () => {
    for (const control of ["type", "x", "agg", "y", "series", "nonsense"]) expect(applyControl({}, control, "1")).toEqual({});
  });
  it("a sum chosen with a control gets its column when completed", () => {
    const c = complete("chart", applyControl(chart(), "agg", "sum"), columns, false);
    expect(c.chart!.y).toEqual({ agg: "sum", column: 8 });
  });
});

describe("the specification of a view", () => {
  const filters = [{ col: 2, op: "equals", value: "High" }];
  it("of a board has grouping, sorting and filters", () => {
    expect(viewSpec("board", { group_by: 3, sorts: [{ column: 8, dir: "asc" }], date: 6 }, filters, "state")).toEqual({
      filters: [{ column: 2, op: "equals", value: "High" }],
      sorts: [{ column: 8, dir: "asc" }],
      group_by: 3,
    });
    expect(viewSpec("board", {}, [], "state")).toEqual({ group_by: "state" });
    expect(viewSpec("board", {}, [], null)).toEqual({ group_by: null });
  });
  it("of a calendar has its date column", () => {
    expect(viewSpec("calendar", { date: 6, group_by: 3 }, [], null)).toEqual({ date: 6 });
    expect(viewSpec("calendar", { date: null }, [], null)).toEqual({});
  });
  it("of a chart has the chart", () => {
    const chart = { type: "pie", x: 2 as const, y: { agg: "count" } };
    expect(viewSpec("chart", { chart, sorts: [] }, [], null)).toEqual({ chart });
    expect(viewSpec("chart", {}, [], null)).toEqual({});
  });
});

describe("the specification of a grid", () => {
  const none = { order: [], hidden: [] };
  it("is empty when nothing was changed", () => {
    expect(gridSpec([], [], none, columns)).toEqual({});
  });
  it("has filters and sorting", () => {
    expect(gridSpec([{ col: "state", op: "is", value: "Open" }], [{ col: 8, dir: "desc" }, { col: "state", dir: "asc" }], none, columns)).toEqual({
      filters: [{ column: "state", op: "is", value: "Open" }],
      sorts: [{ column: 8, dir: "desc" }, { column: "state", dir: "asc" }],
    });
  });
  it("lists the visible columns when some are hidden", () => {
    expect(gridSpec([], [], { order: [], hidden: ["c3", "c10"] }, columns).columns).toEqual([1, 2, 4, 5, 6, 7, 8, 9]);
  });
  it("lists them in the order they were arranged, the primary column first", () => {
    const spec = gridSpec([], [], { order: ["c9", "c2", "c1", "c4"], hidden: ["c3", "c5", "c6", "c7", "c10"] }, columns);
    expect(spec.columns).toEqual([1, 9, 2, 4, 8]);
  });
  it("does not list columns for an order alone, or before the catalog is known", () => {
    expect(gridSpec([], [], { order: ["c9", "c2"], hidden: [] }, columns).columns).toBeUndefined();
    expect(gridSpec([], [], { order: [], hidden: ["c3"] }, []).columns).toBeUndefined();
  });
});

describe("changed since saved", () => {
  it("is false for the first word of a view", () => {
    const t = track(undefined, { group_by: "state" }, true, "board");
    expect(t.renderer).toBe("board");
    expect(changedSinceSaved(t)).toBe(false);
  });
  it("is true after a change and false again when it is undone", () => {
    let t = track(undefined, { group_by: "state" }, true, "board");
    t = track(t, { group_by: 3 }, false, "board");
    expect(changedSinceSaved(t)).toBe(true);
    t = track(t, { group_by: "state" }, false, "board");
    expect(changedSinceSaved(t)).toBe(false);
  });
  it("compares values, not objects", () => {
    let t = track(undefined, { filters: [{ column: 1, op: "empty" }] }, true, "grid");
    t = track(t, { filters: [{ column: 1, op: "empty" }] }, false, "grid");
    expect(changedSinceSaved(t)).toBe(false);
    t = track(t, { filters: [{ column: 1, op: "empty" }, { column: 2, op: "empty" }] }, false, "grid");
    expect(changedSinceSaved(t)).toBe(true);
  });
  it("is false after saving, and true again after the next change", () => {
    let t = track(undefined, {}, true, "grid");
    t = track(t, { sorts: [{ column: 8, dir: "asc" }] }, false, "grid");
    t = saved(t);
    expect(changedSinceSaved(t)).toBe(false);
    t = track(t, {}, false, "grid");
    expect(changedSinceSaved(t)).toBe(true);
  });
  it("starts over when a view announces itself again, and when nothing was tracked", () => {
    let t = track(undefined, { a: 1 }, false, "grid");
    expect(changedSinceSaved(t)).toBe(false);
    t = track(t, { a: 2 }, false, "grid");
    t = track(t, { a: 2 }, true, "chart");
    expect(changedSinceSaved(t)).toBe(false);
    expect(t.renderer).toBe("chart");
  });
  it("treats no configuration as an empty one", () => {
    expect(snapshot(undefined)).toBe("{}");
    expect(snapshot(null)).toBe("{}");
  });
});
