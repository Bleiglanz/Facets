import { describe, expect, it } from "vitest";
import { cellText, field, firstLine, formatDate, formatNumber, formatShortNumber, formatTimestamp, fromCell, toLocalInput, toRow, typedCell } from "./cells";

const col = (kind: string, id = 7) => ({ id, kind });

describe("field", () => {
  it("names a column by its id", () => {
    expect(field(3)).toBe("c3");
    expect(field(col("text", 12))).toBe("c12");
  });
});

describe("toRow", () => {
  const columns = [col("text", 1), col("relation", 2), col("integer", 3)];
  it("takes cells and relations by column kind", () => {
    const row = toRow({ id: "r", cells: { 1: "a", 2: "ignored", 3: 5 }, relations: { 2: { id: "x", title: "X" } }, meta: { number: 4, state: "Open", category: "todo" } }, columns);
    expect(row).toEqual({ id: "r", __number: 4, __state: "Open", __category: "todo", c1: "a", c2: { id: "x", title: "X" }, c3: 5 });
  });
  it("fills what is missing with null", () => {
    expect(toRow({ id: "r" }, columns)).toEqual({ id: "r", __number: null, __state: null, __category: null, c1: null, c2: null, c3: null });
  });
  it("keeps false and zero", () => {
    const row = toRow({ id: "r", cells: { 1: false, 3: 0 } }, [col("boolean", 1), col("integer", 3)]);
    expect(row.c1).toBe(false);
    expect(row.c3).toBe(0);
  });
});

describe("fromCell", () => {
  it("turns nothing into null for every kind", () => {
    for (const kind of ["text", "integer", "numeric", "boolean", "date", "timestamp", "relation", "richtext"]) {
      expect(fromCell(col(kind), "")).toBeNull();
      expect(fromCell(col(kind), undefined)).toBeNull();
    }
  });
  it("text stays text", () => {
    expect(fromCell(col("text"), " a b ")).toBe(" a b ");
    expect(fromCell(col("text"), "12")).toBe("12");
  });
  it("numbers are parsed, also from text with spaces", () => {
    expect(fromCell(col("integer"), 5)).toBe(5);
    expect(fromCell(col("integer"), " 42 ")).toBe(42);
    expect(fromCell(col("numeric"), "-1.5")).toBe(-1.5);
    expect(fromCell(col("numeric"), "1e3")).toBe(1000);
    expect(fromCell(col("numeric"), 0)).toBe(0);
    expect(fromCell(col("numeric"), null)).toBeNull();
  });
  it("what is not a number goes to the server as text, which refuses it", () => {
    expect(fromCell(col("integer"), "abc")).toBe("abc");
    expect(fromCell(col("numeric"), "1,5")).toBe("1,5");
  });
  it("booleans and dates pass", () => {
    expect(fromCell(col("boolean"), true)).toBe(true);
    expect(fromCell(col("boolean"), false)).toBe(false);
    expect(fromCell(col("date"), "2024-02-29")).toBe("2024-02-29");
  });
  it("a local date-time becomes an instant", () => {
    // The tests run in Europe/Berlin (vitest.config.ts).
    expect(fromCell(col("timestamp"), "2024-01-15T10:30")).toBe("2024-01-15T09:30:00.000Z");
    expect(fromCell(col("timestamp"), "2024-07-15T10:30")).toBe("2024-07-15T08:30:00.000Z");
  });
  it("a timestamp with a zone is left alone", () => {
    expect(fromCell(col("timestamp"), "2024-01-15T10:30:00Z")).toBe("2024-01-15T10:30:00Z");
    expect(fromCell(col("timestamp"), "2024-01-15T10:30:00+02:00")).toBe("2024-01-15T10:30:00+02:00");
    expect(fromCell(col("timestamp"), "2024-01-15T10:30:00-0500")).toBe("2024-01-15T10:30:00-0500");
  });
  it("a timestamp that is none is left for the server to refuse", () => {
    expect(fromCell(col("timestamp"), "soon")).toBe("soon");
    expect(fromCell(col("timestamp"), null)).toBeNull();
  });
  it("a relation is the id of its row", () => {
    expect(fromCell(col("relation"), { id: "abc", title: "T" })).toBe("abc");
    expect(fromCell(col("relation"), null)).toBeNull();
  });
});

describe("firstLine", () => {
  it("skips blank lines", () => {
    expect(firstLine("\n  \nfirst\nsecond")).toBe("first");
    expect(firstLine("only")).toBe("only");
  });
  it("is empty for nothing", () => {
    expect(firstLine(null)).toBe("");
    expect(firstLine(undefined)).toBe("");
    expect(firstLine(" \n ")).toBe("");
  });
});

describe("numbers", () => {
  it("are grouped as the locale does", () => {
    expect(formatNumber(1234567.5, "en-US")).toBe("1,234,567.5");
    expect(formatNumber(1234567.5, "de-DE")).toBe("1.234.567,5");
    expect(formatNumber(-1234, "en-US")).toBe("-1,234");
  });
  it("lose no decimals in the grid", () => {
    expect(formatNumber(0.123456789, "en-US")).toBe("0.123456789");
    expect(formatNumber("12.50", "en-US")).toBe("12.5");
  });
  it("show zero and nothing differently", () => {
    expect(formatNumber(0, "en-US")).toBe("0");
    expect(formatNumber(null, "en-US")).toBe("");
    expect(formatNumber("", "en-US")).toBe("");
  });
  it("leave what is not a number as it is", () => {
    expect(formatNumber("abc", "en-US")).toBe("abc");
    expect(formatShortNumber("abc", "en-US")).toBe("abc");
  });
  it("are cut to two decimals on cards", () => {
    expect(formatShortNumber(1234.5678, "en-US")).toBe("1,234.57");
    expect(formatShortNumber(1234.5678, "de-DE")).toBe("1.234,57");
    expect(formatShortNumber(3, "en-US")).toBe("3");
  });
});

describe("dates", () => {
  it("are written as the locale does", () => {
    expect(formatDate("2024-02-29", "en-US")).toBe("Feb 29, 2024");
    expect(formatDate("2024-02-29", "en-GB")).toBe("29 Feb 2024");
    expect(formatDate("2024-02-29", "de-DE")).toBe("29. Feb. 2024");
  });
  it("do not move with the time zone", () => {
    expect(formatDate("2024-01-01", "en-US")).toBe("Jan 1, 2024");
    expect(formatDate("2024-12-31", "en-US")).toBe("Dec 31, 2024");
  });
  it("take the day of a timestamp in UTC", () => {
    expect(formatDate("2024-03-05T23:30:00Z", "en-US")).toBe("Mar 5, 2024");
  });
  it("leave what is not a date as it is", () => {
    expect(formatDate("someday", "en-US")).toBe("someday");
    expect(formatDate("2024-13-45", "en-US")).toBe("2024-13-45");
  });
});

describe("timestamps", () => {
  it("are shown in the zone asked for", () => {
    expect(formatTimestamp("2024-01-15T09:30:00Z", "en-GB", "UTC")).toBe("15 Jan 2024, 09:30");
    expect(formatTimestamp("2024-01-15T09:30:00Z", "en-GB", "Asia/Tokyo")).toBe("15 Jan 2024, 18:30");
    expect(formatTimestamp("2024-01-15T23:30:00Z", "en-GB", "Asia/Tokyo")).toBe("16 Jan 2024, 08:30");
  });
  it("are shown in local time otherwise", () => {
    expect(formatTimestamp("2024-01-15T09:30:00Z", "en-GB")).toBe("15 Jan 2024, 10:30");
    expect(formatTimestamp("2024-07-15T09:30:00Z", "de-DE")).toBe("15. Juli 2024, 11:30");
  });
  it("leave what is not a timestamp as it is", () => {
    expect(formatTimestamp("never", "en-GB")).toBe("never");
  });
  it("become the local text of an input", () => {
    expect(toLocalInput("2024-01-15T09:30:00Z")).toBe("2024-01-15T10:30");
    expect(toLocalInput("2024-12-31T23:30:00Z")).toBe("2025-01-01T00:30");
    expect(toLocalInput("nonsense")).toBe("");
  });
  it("survive the way to the input and back", () => {
    const iso = "2024-03-31T01:15:00.000Z";
    expect(fromCell(col("timestamp"), toLocalInput(iso))).toBe(iso);
  });
});

describe("cellText", () => {
  const row = {
    id: "r",
    cells: { 1: "first\nsecond", 2: 1234.567, 3: true, 4: "2024-02-29", 5: "2024-01-15T09:30:00Z", 6: false, 7: "", 8: 0 },
    relations: { 9: { id: "x", title: "Linked" }, 10: { id: "y", title: "", access: true }, 11: { id: "z", access: false }, 12: null },
  };
  it("shows each kind", () => {
    expect(cellText(col("text", 1), row)).toBe("first");
    expect(cellText(col("numeric", 2), row, "en-US")).toBe("1,234.57");
    expect(cellText(col("boolean", 3), row)).toBe("Yes");
    expect(cellText(col("date", 4), row, "en-US")).toBe("Feb 29, 2024");
    expect(cellText(col("timestamp", 5), row, "en-GB", "UTC")).toBe("15 Jan 2024, 09:30");
    expect(cellText(col("integer", 8), row, "en-US")).toBe("0");
  });
  it("shows nothing for empty, unchecked and missing values", () => {
    expect(cellText(col("boolean", 6), row)).toBe("");
    expect(cellText(col("text", 7), row)).toBe("");
    expect(cellText(col("text", 99), row)).toBe("");
    expect(cellText(col("text", 1), { id: "r" })).toBe("");
    expect(cellText(col("relation", 9), { id: "r" })).toBe("");
  });
  it("shows relations by title, and says when the row is hidden", () => {
    expect(cellText(col("relation", 9), row)).toBe("Linked");
    expect(cellText(col("relation", 10), row)).toBe("Untitled");
    expect(cellText(col("relation", 11), row)).toBe("No access");
    expect(cellText(col("relation", 12), row)).toBe("");
  });
});

describe("typedCell", () => {
  it("keeps the cell when nothing was typed", () => {
    expect(typedCell(false, "abc", "abc")).toEqual({ keep: true });
    expect(typedCell(true, "5", "5")).toEqual({ keep: true });
  });
  it("gives text as it is", () => {
    expect(typedCell(false, "new", "old")).toEqual({ keep: false, value: "new" });
    expect(typedCell(false, "", "old")).toEqual({ keep: false, value: "" });
  });
  it("gives numbers as numbers and an emptied field as null", () => {
    expect(typedCell(true, "12.5", "")).toEqual({ keep: false, value: 12.5 });
    expect(typedCell(true, "0", "")).toEqual({ keep: false, value: 0 });
    expect(typedCell(true, "", "3")).toEqual({ keep: false, value: null });
    expect(typedCell(true, "  ", "3")).toEqual({ keep: false, value: null });
  });
  it("keeps the cell when the text is not a number", () => {
    expect(typedCell(true, "abc", "3")).toEqual({ keep: true });
  });
});
