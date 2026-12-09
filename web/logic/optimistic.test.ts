import { describe, expect, it } from "vitest";
import { Edits } from "./optimistic";

describe("one edit", () => {
  it("is confirmed with the row of the server", () => {
    const e = new Edits();
    const t = e.start("r1", "c1", "new", "old");
    expect(e.pending()).toBe(1);
    expect(e.confirmed(t, { id: "r1", c1: "new", c2: 5 })).toEqual({ id: "r1", c1: "new", c2: 5 });
    expect(e.pending()).toBe(0);
  });
  it("shows what the server made of the value", () => {
    const e = new Edits();
    const t = e.start("r1", "c1", " padded ", "old");
    expect(e.confirmed(t, { c1: "padded" })).toEqual({ c1: "padded" });
  });
  it("goes back to the value before when it is refused", () => {
    const e = new Edits();
    const t = e.start("r1", "c1", "new", "old");
    expect(e.failed(t)).toEqual({ field: "c1", value: "old" });
    expect(e.pending()).toBe(0);
  });
  it("goes back to an empty cell", () => {
    const e = new Edits();
    expect(e.failed(e.start("r1", "c1", 5, null))).toEqual({ field: "c1", value: null });
  });
  it("is answered once only", () => {
    const e = new Edits();
    const t = e.start("r1", "c1", "new", "old");
    e.confirmed(t, { c1: "new" });
    expect(e.confirmed(t, { c1: "new" })).toBeNull();
    expect(e.failed(t)).toBeNull();
    expect(e.failed(999)).toBeNull();
  });
});

describe("a second edit while the first is pending", () => {
  it("in another cell is not overwritten by the first answer", () => {
    const e = new Edits();
    const a = e.start("r1", "c1", "A", "a0");
    const b = e.start("r1", "c2", "B", "b0");
    // The first answer was computed before the second edit arrived.
    expect(e.confirmed(a, { c1: "A", c2: "b0" })).toEqual({ c1: "A", c2: "B" });
    expect(e.pending("r1")).toBe(1);
    expect(e.confirmed(b, { c1: "A", c2: "B" })).toEqual({ c1: "A", c2: "B" });
  });
  it("in the same cell keeps showing while the first is confirmed", () => {
    const e = new Edits();
    const a = e.start("r1", "c1", "first", "old");
    const b = e.start("r1", "c1", "second", "first");
    expect(e.confirmed(a, { c1: "first" })).toEqual({ c1: "second" });
    expect(e.confirmed(b, { c1: "second" })).toEqual({ c1: "second" });
  });
  it("in the same cell goes back to what the server confirmed, not to what was typed", () => {
    const e = new Edits();
    const a = e.start("r1", "c1", " first ", "old");
    const b = e.start("r1", "c1", "second", " first ");
    e.confirmed(a, { c1: "first" });
    expect(e.failed(b)).toEqual({ field: "c1", value: "first" });
  });
  it("in the same cell stays when the first is refused, and then goes back past it", () => {
    const e = new Edits();
    const a = e.start("r1", "c1", "first", "old");
    const b = e.start("r1", "c1", "second", "first");
    expect(e.failed(a)).toBeNull();
    expect(e.failed(b)).toEqual({ field: "c1", value: "old" });
  });
  it("refused first shows the first again, which still waits", () => {
    const e = new Edits();
    const a = e.start("r1", "c1", "first", "old");
    const b = e.start("r1", "c1", "second", "first");
    expect(e.failed(b)).toEqual({ field: "c1", value: "first" });
    expect(e.failed(a)).toEqual({ field: "c1", value: "old" });
  });
  it("answers out of order are both applied", () => {
    const e = new Edits();
    const a = e.start("r1", "c1", "A", "a0");
    const b = e.start("r1", "c2", "B", "b0");
    expect(e.confirmed(b, { c1: "A", c2: "B" })).toEqual({ c1: "A", c2: "B" });
    expect(e.confirmed(a, { c1: "A", c2: "b0" })).toEqual({ c1: "A", c2: "b0" });
  });
  it("three edits of one cell: the middle one refused changes nothing on screen", () => {
    const e = new Edits();
    const a = e.start("r1", "c1", 1, 0);
    const b = e.start("r1", "c1", 2, 1);
    const c = e.start("r1", "c1", 3, 2);
    expect(e.failed(b)).toBeNull();
    expect(e.confirmed(a, { c1: 1 })).toEqual({ c1: 3 });
    expect(e.failed(c)).toEqual({ field: "c1", value: 1 });
  });
  it("of another row is left alone", () => {
    const e = new Edits();
    const a = e.start("r1", "c1", "A", "a0");
    const b = e.start("r2", "c1", "B", "b0");
    expect(e.confirmed(a, { c1: "A" })).toEqual({ c1: "A" });
    expect(e.pending("r2")).toBe(1);
    expect(e.failed(b)).toEqual({ field: "c1", value: "b0" });
  });
  it("a cell the server did not send keeps its return value", () => {
    const e = new Edits();
    const a = e.start("r1", "c1", "A", "a0");
    const b = e.start("r1", "c9", "B", "b0");
    expect(e.confirmed(a, { c1: "A" })).toEqual({ c1: "A", c9: "B" });
    expect(e.failed(b)).toEqual({ field: "c9", value: "b0" });
  });
});

describe("a row that is gone", () => {
  it("forgets its edits, and their answers show nothing", () => {
    const e = new Edits();
    const a = e.start("r1", "c1", "A", "a0");
    const b = e.start("r1", "c2", "B", "b0");
    const c = e.start("r2", "c1", "C", "c0");
    e.drop("r1");
    expect(e.pending()).toBe(1);
    expect(e.confirmed(a, { c1: "A" })).toBeNull();
    expect(e.failed(b)).toBeNull();
    expect(e.failed(c)).toEqual({ field: "c1", value: "c0" });
  });
});
