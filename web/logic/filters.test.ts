import { describe, expect, it } from "vitest";
import { OPS, buildFilter, chipText, filtersFromConfig, filtersToConfig, stateColumn, typedValue, valueControl, type Filter, type FilterColumn } from "./filters";

const col = (kind: string, extra: Partial<FilterColumn> = {}): FilterColumn => ({ id: 4, name: "Col", kind, ...extra });
const state = stateColumn([{ name: "Open" }, { name: "Done" }])[0];

/** A usable field value for each kind, and its JSON form. */
const SAMPLE: Record<string, [unknown, unknown]> = {
  text: ["abc", "abc"],
  richtext: ["abc", "abc"],
  integer: ["42", 42],
  numeric: ["1.5", 1.5],
  date: ["5.3.2024", "2024-03-05"],
  // Local time in Europe/Berlin (vitest.config.ts).
  timestamp: ["2024-03-05 10:30", "2024-03-05T09:30:00.000Z"],
};

describe("every operator of every kind", () => {
  it("is covered by this table", () => {
    expect(Object.keys(OPS).sort()).toEqual(["boolean", "date", "integer", "numeric", "relation", "richtext", "state", "text", "timestamp"]);
  });
  for (const kind of Object.keys(SAMPLE)) {
    for (const [op] of OPS[kind]) {
      it(`${kind} ${op}`, () => {
        const [typed, json] = SAMPLE[kind];
        const built = buildFilter(col(kind), op, { value: typed, value2: typed });
        expect("filter" in built).toBe(true);
        const config = filtersToConfig([(built as { filter: Filter }).filter]);
        if (op === "empty") expect(config).toEqual([{ column: 4, op }]);
        else if (op === "between") expect(config).toEqual([{ column: 4, op, value: json, value2: json }]);
        else expect(config).toEqual([{ column: 4, op, value: json }]);
      });
    }
  }
  it("boolean is", () => {
    expect(filtersToConfig([(buildFilter(col("boolean"), "is", { value: "true" }) as any).filter])).toEqual([{ column: 4, op: "is", value: true }]);
    expect(filtersToConfig([(buildFilter(col("boolean"), "is", { value: "false" }) as any).filter])).toEqual([{ column: 4, op: "is", value: false }]);
    expect((buildFilter(col("boolean"), "is", { value: true }) as any).filter.value).toBe(true);
  });
  it("relation is", () => {
    const picked = buildFilter(col("relation"), "is", { relation: { id: "row-1", title: "Row one" } });
    expect(filtersToConfig([(picked as any).filter])).toEqual([{ column: 4, op: "is", value: "row-1", label: "Row one" }]);
    const untitled = buildFilter(col("relation"), "is", { relation: { id: "row-2", title: "" } });
    expect((untitled as any).filter.label).toBe("Untitled");
    const none = buildFilter(col("relation"), "is", { relation: null });
    expect(filtersToConfig([(none as any).filter])).toEqual([{ column: 4, op: "is", label: "empty" }]);
  });
  it("state is and is not", () => {
    for (const [op] of OPS.state) {
      const built = buildFilter(state, op, { value: "Done" });
      expect(filtersToConfig([(built as any).filter])).toEqual([{ column: "state", op, value: "Done" }]);
    }
    expect((buildFilter(state, "is", {}) as any).filter.value).toBe("");
  });
});

describe("fields without a usable value", () => {
  it("name the first field", () => {
    expect(buildFilter(col("integer"), "=", { value: "" })).toEqual({ missing: 0 });
    expect(buildFilter(col("integer"), "=", { value: "abc" })).toEqual({ missing: 0 });
    expect(buildFilter(col("date"), "=", { value: "2023-02-29" })).toEqual({ missing: 0 });
    expect(buildFilter(col("timestamp"), "<", { value: "soon" })).toEqual({ missing: 0 });
    expect(buildFilter(col("text"), "contains", { value: "" })).toEqual({ missing: 0 });
    expect(buildFilter(col("text"), "contains", {})).toEqual({ missing: 0 });
  });
  it("name the second field of between", () => {
    expect(buildFilter(col("integer"), "between", { value: "1", value2: "" })).toEqual({ missing: 1 });
    expect(buildFilter(col("date"), "between", { value: "2024-01-01", value2: "x" })).toEqual({ missing: 1 });
    expect(buildFilter(col("integer"), "between", { value: "", value2: "5" })).toEqual({ missing: 0 });
  });
  it("do not matter for 'is empty'", () => {
    expect(buildFilter(col("text"), "empty", {})).toEqual({ filter: { col: 4, op: "empty" } });
  });
});

describe("typedValue", () => {
  it("parses numbers and refuses what is none", () => {
    expect(typedValue(col("integer"), "0")).toBe(0);
    expect(typedValue(col("numeric"), "-2.5")).toBe(-2.5);
    expect(typedValue(col("numeric"), "Infinity")).toBeNull();
    expect(typedValue(col("numeric"), "1,5")).toBeNull();
  });
  it("writes dates in ISO form", () => {
    expect(typedValue(col("date"), "2024-3-5")).toBe("2024-03-05");
    expect(typedValue(col("date"), "2024-03-05 10:00")).toBeNull();
  });
  it("turns local date-times into instants, also in summer", () => {
    expect(typedValue(col("timestamp"), "2024-07-05 10:30")).toBe("2024-07-05T08:30:00.000Z");
    expect(typedValue(col("timestamp"), "2024-07-05")).toBe("2024-07-04T22:00:00.000Z");
  });
  it("is null for nothing", () => {
    for (const kind of Object.keys(OPS)) {
      expect(typedValue(col(kind), "")).toBeNull();
      expect(typedValue(col(kind), null)).toBeNull();
      expect(typedValue(col(kind), undefined)).toBeNull();
    }
  });
});

describe("valueControl", () => {
  it("shows no field for 'is empty'", () => {
    expect(valueControl(col("text"), "empty")).toBe("none");
    expect(valueControl(col("richtext"), "empty")).toBe("none");
  });
  it("shows two fields for between", () => {
    expect(valueControl(col("integer"), "between")).toBe("between");
    expect(valueControl(col("date"), "between")).toBe("between");
  });
  it("shows the choices of a limited text column for 'is' only", () => {
    const c = col("text", { choices: ["Low", "High"] });
    expect(valueControl(c, "equals")).toBe("choice");
    expect(valueControl(c, "contains")).toBe("single");
    expect(valueControl(col("text", { choices: [] }), "equals")).toBe("single");
    expect(valueControl(col("text"), "equals")).toBe("single");
  });
  it("has its own control for checkboxes, relations and the state", () => {
    expect(valueControl(col("boolean"), "is")).toBe("boolean");
    expect(valueControl(col("relation"), "is")).toBe("relation");
    expect(valueControl(state, "is_not")).toBe("choice");
  });
});

describe("the state column", () => {
  it("exists when the source has states", () => {
    expect(state).toEqual({ id: "state", name: "State", kind: "state", choices: ["Open", "Done"] });
    expect(stateColumn([])).toEqual([]);
    expect(stateColumn(undefined)).toEqual([]);
  });
});

describe("configuration", () => {
  it("round-trips", () => {
    const filters: Filter[] = [
      { col: 1, op: "contains", value: "x" },
      { col: 2, op: "between", value: 1, value2: 9 },
      { col: 3, op: "is", value: "id", label: "Row" },
      { col: "state", op: "is_not", value: "Done" },
      { col: 5, op: "empty" },
      { col: 6, op: "is", value: false },
      { col: 7, op: "=", value: 0 },
    ];
    const back = filtersFromConfig(JSON.parse(JSON.stringify(filtersToConfig(filters))));
    expect(filtersToConfig(back)).toEqual(filtersToConfig(filters));
    expect(back.map((f) => f.col)).toEqual([1, 2, 3, "state", 5, 6, 7]);
  });
  it("keeps false and zero, drops null", () => {
    expect(filtersToConfig([{ col: 1, op: "is", value: false }, { col: 2, op: "=", value: 0 }, { col: 3, op: "is", value: null, value2: null }])).toEqual([
      { column: 1, op: "is", value: false },
      { column: 2, op: "=", value: 0 },
      { column: 3, op: "is" },
    ]);
  });
  it("reads the older key 'col'", () => {
    expect(filtersFromConfig([{ col: 3, op: "empty" }])[0].col).toBe(3);
  });
  it("is empty for anything that is not a list", () => {
    for (const raw of [undefined, null, {}, "x", 3]) expect(filtersFromConfig(raw)).toEqual([]);
    expect(filtersFromConfig([null, "x", { column: 1, op: "empty" }])).toHaveLength(1);
  });
});

describe("chips", () => {
  const columns = [col("text", { id: 1, name: "Title" }), col("integer", { id: 2, name: "Size" }), col("relation", { id: 3, name: "Owner" }), col("boolean", { id: 4, name: "Done" }), state];
  it("say column, condition and value", () => {
    expect(chipText({ col: 1, op: "equals", value: "x" }, columns)).toEqual({ name: "Title", op: "is", value: "x" });
    expect(chipText({ col: 1, op: "empty" }, columns)).toEqual({ name: "Title", op: "is empty", value: "" });
    expect(chipText({ col: 2, op: "between", value: 1, value2: 5 }, columns)).toEqual({ name: "Size", op: "between", value: "1 – 5" });
    expect(chipText({ col: 2, op: "=", value: 0 }, columns)!.value).toBe("0");
    expect(chipText({ col: "state", op: "is_not", value: "Done" }, columns)).toEqual({ name: "State", op: "is not", value: "Done" });
  });
  it("show relations by label and checkboxes in words", () => {
    expect(chipText({ col: 3, op: "is", value: "id", label: "Ann" }, columns)!.value).toBe("Ann");
    expect(chipText({ col: 3, op: "is", value: "id" }, columns)!.value).toBe("a row");
    expect(chipText({ col: 3, op: "is" }, columns)!.value).toBe("empty");
    expect(chipText({ col: 4, op: "is", value: true }, columns)!.value).toBe("checked");
    expect(chipText({ col: 4, op: "is", value: false }, columns)!.value).toBe("unchecked");
  });
  it("show an unknown operator as it is, and nothing for a column that is gone", () => {
    expect(chipText({ col: 1, op: "~" , value: "x" }, columns)!.op).toBe("~");
    expect(chipText({ col: 99, op: "empty" }, columns)).toBeNull();
    expect(chipText({ col: 2, op: "between" }, columns)!.value).toBe(" – ");
    expect(chipText({ col: 1, op: "contains" }, columns)!.value).toBe("");
  });
});
