import { describe, expect, it } from "vitest";
import { addDays, addMonths, dateOf, hm, monthGrid, moveByKey, parseTime, parseTyped, toDisplay, validDate, weekday, ymd } from "./dates";

const d = (s: string) => dateOf(s);

describe("typed dates", () => {
  it("accepts ISO dates, with one or two digits", () => {
    expect(parseTyped("2024-03-05", false)).toBe("2024-03-05");
    expect(parseTyped("2024-3-5", false)).toBe("2024-03-05");
    expect(parseTyped("  2024-03-05 ", false)).toBe("2024-03-05");
  });
  it("accepts day.month.year", () => {
    expect(parseTyped("5.3.2024", false)).toBe("2024-03-05");
    expect(parseTyped("05.03.2024", false)).toBe("2024-03-05");
  });
  it("is null for an empty field: the value is cleared", () => {
    expect(parseTyped("", false)).toBeNull();
    expect(parseTyped("   ", true)).toBeNull();
  });
  it("refuses what is not a date", () => {
    for (const s of ["tomorrow", "2024", "2024-03", "24-03-05", "2024/03/05", "03/05/2024", "2024-03-05x", "5.3.24", "2024-03-05-01"]) {
      expect(parseTyped(s, false), s).toBeUndefined();
    }
  });
  it("refuses days and months that do not exist", () => {
    for (const s of ["2024-00-10", "2024-13-01", "2024-01-00", "2024-01-32", "2024-04-31", "31.4.2024", "0000-01-01"]) {
      expect(parseTyped(s, false), s).toBeUndefined();
    }
  });
  it("knows leap years", () => {
    expect(parseTyped("2024-02-29", false)).toBe("2024-02-29");
    expect(parseTyped("2023-02-29", false)).toBeUndefined();
    expect(parseTyped("2000-02-29", false)).toBe("2000-02-29");
    expect(parseTyped("1900-02-29", false)).toBeUndefined();
    expect(parseTyped("2100-02-29", false)).toBeUndefined();
    expect(parseTyped("29.2.2028", false)).toBe("2028-02-29");
  });
  it("takes early years literally", () => {
    expect(parseTyped("0099-12-31", false)).toBe("0099-12-31");
    expect(parseTyped("9999-12-31", false)).toBe("9999-12-31");
  });
  it("refuses a time on a date", () => {
    expect(parseTyped("2024-03-05 10:00", false)).toBeUndefined();
  });
});

describe("typed date-times", () => {
  it("accepts a time after a space, a T or a comma", () => {
    expect(parseTyped("2024-03-05 9:07", true)).toBe("2024-03-05T09:07");
    expect(parseTyped("2024-03-05T23:59", true)).toBe("2024-03-05T23:59");
    expect(parseTyped("5.3.2024, 14:30", true)).toBe("2024-03-05T14:30");
  });
  it("is midnight without a time", () => {
    expect(parseTyped("2024-03-05", true)).toBe("2024-03-05T00:00");
  });
  it("refuses times that do not exist", () => {
    for (const s of ["2024-03-05 24:00", "2024-03-05 10:60", "2024-03-05 10", "2024-03-05 10:5", "2024-03-05 10:00:00"]) {
      expect(parseTyped(s, true), s).toBeUndefined();
    }
  });
  it("still checks the date", () => {
    expect(parseTyped("2023-02-29 10:00", true)).toBeUndefined();
  });
});

describe("parseTime", () => {
  it("pads the hour", () => {
    expect(parseTime("9:05")).toBe("09:05");
    expect(parseTime(" 23:59 ")).toBe("23:59");
    expect(parseTime("0:00")).toBe("00:00");
  });
  it("refuses the rest", () => {
    for (const s of ["", "9", "24:00", "12:60", "12:5", "ab:cd", "12:00:00"]) expect(parseTime(s), s).toBeNull();
  });
});

describe("toDisplay", () => {
  it("shows a value as it is typed", () => {
    expect(toDisplay("2024-03-05")).toBe("2024-03-05");
    expect(toDisplay("2024-03-05T09:07")).toBe("2024-03-05 09:07");
    expect(toDisplay("2024-03-05T09:07:33.000")).toBe("2024-03-05 09:07");
  });
  it("is empty for no value", () => {
    expect(toDisplay(null)).toBe("");
    expect(toDisplay(undefined)).toBe("");
    expect(toDisplay("")).toBe("");
  });
  it("round-trips through parseTyped", () => {
    for (const v of ["2024-02-29T23:59", "0099-01-01T00:00"]) expect(parseTyped(toDisplay(v), true)).toBe(v);
  });
});

describe("validDate, ymd and hm", () => {
  it("bounds the year", () => {
    expect(validDate(1, 1, 1)).toBe(true);
    expect(validDate(0, 1, 1)).toBe(false);
    expect(validDate(10000, 1, 1)).toBe(false);
  });
  it("writes local dates and times", () => {
    expect(ymd(new Date(2024, 0, 9))).toBe("2024-01-09");
    expect(ymd(d("0099-03-04"))).toBe("0099-03-04");
    expect(hm(new Date(2024, 0, 9, 7, 5))).toBe("07:05");
  });
});

describe("month navigation", () => {
  it("moves by a month", () => {
    expect(ymd(addMonths(d("2024-03-15"), 1))).toBe("2024-04-15");
    expect(ymd(addMonths(d("2024-03-15"), -1))).toBe("2024-02-15");
  });
  it("crosses years in both directions", () => {
    expect(ymd(addMonths(d("2024-12-10"), 1))).toBe("2025-01-10");
    expect(ymd(addMonths(d("2024-01-10"), -1))).toBe("2023-12-10");
    expect(ymd(addMonths(d("2024-11-30"), 3))).toBe("2025-02-28");
    expect(ymd(addMonths(d("2024-06-01"), -18))).toBe("2022-12-01");
  });
  it("stays on the last day when the month is shorter", () => {
    expect(ymd(addMonths(d("2024-01-31"), 1))).toBe("2024-02-29");
    expect(ymd(addMonths(d("2023-01-31"), 1))).toBe("2023-02-28");
    expect(ymd(addMonths(d("2024-03-31"), 1))).toBe("2024-04-30");
    expect(ymd(addMonths(d("2024-03-31"), -1))).toBe("2024-02-29");
  });
  it("moves by a year, also from a leap day", () => {
    expect(ymd(addMonths(d("2024-02-29"), 12))).toBe("2025-02-28");
    expect(ymd(addMonths(d("2024-02-29"), -12))).toBe("2023-02-28");
    expect(ymd(addMonths(d("2024-02-29"), 48))).toBe("2028-02-29");
  });
  it("stops at the first and the last year", () => {
    expect(ymd(addMonths(d("0001-01-15"), -1))).toBe("0001-01-15");
    expect(ymd(addMonths(d("9999-12-15"), 1))).toBe("9999-12-15");
    expect(ymd(addDays(d("0001-01-01"), -1))).toBe("0001-01-01");
    expect(ymd(addDays(d("9999-12-31"), 1))).toBe("9999-12-31");
  });
  it("moves by days across months, years and the change of the clocks", () => {
    expect(ymd(addDays(d("2024-02-28"), 1))).toBe("2024-02-29");
    expect(ymd(addDays(d("2024-02-29"), 1))).toBe("2024-03-01");
    expect(ymd(addDays(d("2024-12-31"), 1))).toBe("2025-01-01");
    expect(ymd(addDays(d("2025-01-01"), -1))).toBe("2024-12-31");
    expect(ymd(addDays(d("2024-03-30"), 1))).toBe("2024-03-31");
    expect(ymd(addDays(d("2024-03-31"), 1))).toBe("2024-04-01");
    expect(ymd(addDays(d("2024-10-27"), 1))).toBe("2024-10-28");
  });
  it("does not change the date it is given", () => {
    const from = d("2024-01-31");
    addMonths(from, 1);
    addDays(from, 40);
    expect(ymd(from)).toBe("2024-01-31");
  });
});

describe("keys in the month grid", () => {
  // 2024-05-15 is a Wednesday.
  const at = d("2024-05-15");
  const move = (key: string, shift = false) => ymd(moveByKey(at, key, shift)!);
  it("counts weekdays from Monday", () => {
    expect(weekday(d("2024-05-13"))).toBe(0);
    expect(weekday(at)).toBe(2);
    expect(weekday(d("2024-05-19"))).toBe(6);
  });
  it("arrows move by day and week", () => {
    expect(move("ArrowLeft")).toBe("2024-05-14");
    expect(move("ArrowRight")).toBe("2024-05-16");
    expect(move("ArrowUp")).toBe("2024-05-08");
    expect(move("ArrowDown")).toBe("2024-05-22");
  });
  it("Home and End go to Monday and Sunday", () => {
    expect(move("Home")).toBe("2024-05-13");
    expect(move("End")).toBe("2024-05-19");
    expect(ymd(moveByKey(d("2024-05-13"), "Home")!)).toBe("2024-05-13");
    expect(ymd(moveByKey(d("2024-05-19"), "End")!)).toBe("2024-05-19");
  });
  it("PageUp and PageDown move by month, with Shift by year", () => {
    expect(move("PageUp")).toBe("2024-04-15");
    expect(move("PageDown")).toBe("2024-06-15");
    expect(move("PageUp", true)).toBe("2023-05-15");
    expect(move("PageDown", true)).toBe("2025-05-15");
  });
  it("other keys move nothing", () => {
    expect(moveByKey(at, "a")).toBeNull();
    expect(moveByKey(at, "Enter")).toBeNull();
  });
});

describe("monthGrid", () => {
  it("shows six weeks from the Monday on or before the first", () => {
    const g = monthGrid(d("2024-05-15"), null, "2000-01-01");
    expect(g).toHaveLength(42);
    expect(g[0].key).toBe("2024-04-29");
    expect(g[41].key).toBe("2024-06-09");
    expect(g.filter((x) => !x.outside).map((x) => x.key)).toHaveLength(31);
    expect(g[2].outside).toBe(false);
    expect(g[2].key).toBe("2024-05-01");
  });
  it("starts on the first when that is a Monday", () => {
    const g = monthGrid(d("2024-04-10"), null, "2000-01-01");
    expect(g[0].key).toBe("2024-04-01");
    expect(g[0].outside).toBe(false);
  });
  it("starts six days before when the first is a Sunday", () => {
    expect(monthGrid(d("2024-09-30"), null, "2000-01-01")[0].key).toBe("2024-08-26");
  });
  it("shows February of a leap year with 29 days", () => {
    expect(monthGrid(d("2024-02-10"), null, "").filter((x) => !x.outside)).toHaveLength(29);
    expect(monthGrid(d("2023-02-10"), null, "").filter((x) => !x.outside)).toHaveLength(28);
  });
  it("reaches into the neighbouring years", () => {
    const g = monthGrid(d("2025-01-31"), null, "");
    expect(g[0].key).toBe("2024-12-30");
    expect(monthGrid(d("2024-12-01"), null, "")[41].key).toBe("2025-01-05");
  });
  it("marks today, the selected day and the focused day, each once", () => {
    const g = monthGrid(d("2024-05-15"), "2024-05-20", "2024-05-03");
    expect(g.filter((x) => x.today).map((x) => x.key)).toEqual(["2024-05-03"]);
    expect(g.filter((x) => x.selected).map((x) => x.key)).toEqual(["2024-05-20"]);
    expect(g.filter((x) => x.focus).map((x) => x.key)).toEqual(["2024-05-15"]);
  });
  it("has every day once, in order, across the change of the clocks", () => {
    for (const m of ["2024-03-15", "2024-10-15"]) {
      const g = monthGrid(d(m), null, "");
      for (let i = 1; i < g.length; i++) expect(ymd(addDays(g[i - 1].date, 1))).toBe(g[i].key);
    }
  });
});
