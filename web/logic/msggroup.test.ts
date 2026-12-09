import { describe, expect, it } from "vitest";
import { GROUP_MS, dayKey, dayLabel, group, type Msg } from "./msggroup";

// Local time is Europe/Berlin (vitest.config.ts).
const at = (iso: string) => new Date(iso).getTime();
const m = (id: string, author: string, iso: string, editing = false): Msg => ({ id, author, ts: at(iso), editing });
const marks = (msgs: Msg[], firstNew?: string | null) =>
  group(msgs, firstNew).map((p) => `${p.day ? "D" : "-"}${p.isNew ? "N" : "-"}${p.cont ? "c" : "-"}`);

describe("grouping by author", () => {
  it("puts messages of one author within five minutes under one name", () => {
    expect(marks([m("1", "ann", "2024-05-10T10:00:00"), m("2", "ann", "2024-05-10T10:01:00"), m("3", "ann", "2024-05-10T10:05:59")])).toEqual(["D--", "--c", "--c"]);
  });
  it("starts a new group for another author", () => {
    expect(marks([m("1", "ann", "2024-05-10T10:00:00"), m("2", "bob", "2024-05-10T10:00:30"), m("3", "ann", "2024-05-10T10:01:00")])).toEqual(["D--", "---", "---"]);
  });
  it("starts a new group after five minutes", () => {
    expect(marks([m("1", "ann", "2024-05-10T10:00:00"), m("2", "ann", "2024-05-10T10:05:00")])).toEqual(["D--", "---"]);
    expect(marks([m("1", "ann", "2024-05-10T10:00:00"), m("2", "ann", "2024-05-10T10:04:59.999")])).toEqual(["D--", "--c"]);
    expect(GROUP_MS).toBe(300_000);
  });
  it("measures from the message before, not from the first of the group", () => {
    const four = [0, 4, 8, 12].map((min, i) => m(String(i), "ann", `2024-05-10T10:${String(min).padStart(2, "0")}:00`));
    expect(marks(four)).toEqual(["D--", "--c", "--c", "--c"]);
  });
  it("shows a message that is being edited in full, and the next one continues it", () => {
    expect(marks([m("1", "ann", "2024-05-10T10:00:00"), m("2", "ann", "2024-05-10T10:01:00", true), m("3", "ann", "2024-05-10T10:02:00")])).toEqual(["D--", "---", "--c"]);
  });
});

describe("grouping by day", () => {
  it("puts a divider above the first message of each day", () => {
    expect(marks([m("1", "ann", "2024-05-10T10:00:00"), m("2", "bob", "2024-05-10T18:00:00"), m("3", "bob", "2024-05-11T09:00:00")])).toEqual(["D--", "---", "D--"]);
  });
  it("breaks a group at midnight, local time", () => {
    expect(marks([m("1", "ann", "2024-05-10T23:58:00"), m("2", "ann", "2024-05-11T00:01:00")])).toEqual(["D--", "D--"]);
    // 21:58 and 22:01 UTC are both on 11 May in Berlin… and 23:58 / 00:01 local are not one day.
    expect(marks([m("1", "ann", "2024-05-10T21:58:00Z"), m("2", "ann", "2024-05-10T22:01:00Z")])).toEqual(["D--", "D--"]);
    expect(marks([m("1", "ann", "2024-05-10T23:58:00Z"), m("2", "ann", "2024-05-11T00:01:00Z")])).toEqual(["D--", "--c"]);
  });
  it("names the day of the message", () => {
    const [p] = group([m("1", "ann", "2024-05-10T23:30:00Z")]);
    expect(dayKey(p.day!)).toBe("2024-4-11");
  });
  it("has no divider for a message without a time, and does not group it", () => {
    const odd: Msg = { id: "2", author: "ann", ts: NaN };
    expect(marks([m("1", "ann", "2024-05-10T10:00:00"), odd, m("3", "ann", "2024-05-10T10:01:00")])).toEqual(["D--", "---", "D--"]);
    expect(marks([odd])).toEqual(["---"]);
  });
  it("is empty for no messages", () => {
    expect(group([])).toEqual([]);
  });
});

describe("the New line", () => {
  const three = [m("1", "ann", "2024-05-10T10:00:00"), m("2", "ann", "2024-05-10T10:01:00"), m("3", "ann", "2024-05-10T10:02:00")];
  it("stands above the first unread message, which starts a group", () => {
    expect(marks(three, "2")).toEqual(["D--", "-N-", "--c"]);
  });
  it("comes with the day divider when the day begins there", () => {
    expect(marks([three[0], m("2", "ann", "2024-05-11T10:00:00")], "2")).toEqual(["D--", "DN-"]);
  });
  it("is absent when nothing is new or the message is not in the list", () => {
    expect(marks(three, null)).toEqual(["D--", "--c", "--c"]);
    expect(marks(three, "9")).toEqual(["D--", "--c", "--c"]);
    expect(marks(three, "")).toEqual(["D--", "--c", "--c"]);
  });
});

describe("day labels", () => {
  const today = new Date(2024, 4, 10, 15, 0);
  it("says Today and Yesterday", () => {
    expect(dayLabel(new Date(2024, 4, 10, 0, 1), today)).toBe("Today");
    expect(dayLabel(new Date(2024, 4, 9, 23, 59), today)).toBe("Yesterday");
  });
  it("says Yesterday across the change of the clocks and of the year", () => {
    expect(dayLabel(new Date(2024, 2, 30, 12), new Date(2024, 2, 31, 12))).toBe("Yesterday");
    expect(dayLabel(new Date(2024, 9, 26, 12), new Date(2024, 9, 27, 1))).toBe("Yesterday");
    expect(dayLabel(new Date(2023, 11, 31, 12), new Date(2024, 0, 1, 12))).toBe("Yesterday");
  });
  it("writes earlier days of this year with the weekday", () => {
    expect(dayLabel(new Date(2024, 4, 8), today, "en-GB")).toBe("Wednesday 8 May");
    expect(dayLabel(new Date(2024, 0, 1), today, "en-US")).toBe("Monday, January 1");
  });
  it("writes days of other years with the year", () => {
    expect(dayLabel(new Date(2023, 11, 24), today, "en-GB")).toBe("24 December 2023");
    expect(dayLabel(new Date(2023, 11, 24), today, "de-DE")).toBe("24. Dezember 2023");
  });
  it("writes a day after today as a date", () => {
    expect(dayLabel(new Date(2024, 4, 11), today, "en-GB")).toBe("Saturday 11 May");
  });
});
