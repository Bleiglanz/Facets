import { describe, expect, it } from "vitest";
import { badgeText, concerns, empty, fromServer, insideMarks, markRead, shown, total, watchChanged } from "./unread";

const ME = "me";
const server = { channels: { a: 3, b: 1 }, parents: { a: ["space", "folder"], b: ["space"] }, watch: ["a", "b"], inbox: 2 };

describe("the answer of the server", () => {
  it("becomes the state", () => {
    expect(fromServer(server)).toEqual({ counts: { a: 3, b: 1 }, parents: server.parents, watch: ["a", "b"], inbox: 2 });
  });
  it("counts nothing for what is missing", () => {
    expect(fromServer({})).toEqual(empty());
    expect(fromServer(null)).toEqual(empty());
    expect(fromServer("x")).toEqual(empty());
  });
  it("drops counts that are none", () => {
    const s = fromServer({ channels: { a: 0, b: -2, c: "3", d: 2.9, e: NaN }, parents: { a: "x" }, watch: "a", inbox: -1 });
    expect(s).toEqual({ counts: { d: 2 }, parents: {}, watch: [], inbox: 0 });
  });
  it("says when the channels to listen to changed", () => {
    expect(watchChanged(fromServer(server), fromServer(server))).toBe(false);
    expect(watchChanged(fromServer(server), fromServer({ ...server, watch: ["a"] }))).toBe(true);
    expect(watchChanged(empty(), fromServer(server))).toBe(true);
  });
});

describe("applying events", () => {
  const none = new Set<string>();
  it("a message in a channel listened to concerns the counters", () => {
    expect(concerns({ object: "m1", container: "a" }, ME, ["a", "b"], none)).toBe(true);
  });
  it("a message elsewhere does not", () => {
    expect(concerns({ object: "m1", container: "z" }, ME, ["a", "b"], none)).toBe(false);
    expect(concerns({ object: "m1", container: "" }, ME, ["a", ""], none)).toBe(false);
  });
  it("an event about the caller does: a notification, a read marker from another tab", () => {
    expect(concerns({ object: ME, container: "" }, ME, [], none)).toBe(true);
    expect(concerns({ object: ME, container: "z" }, ME, ["a"], none)).toBe(true);
  });
  it("never counts the caller's own message", () => {
    const own = new Set(["m7"]);
    expect(concerns({ object: "m7", container: "a" }, ME, ["a"], own)).toBe(false);
    expect(concerns({ object: "m8", container: "a" }, ME, ["a"], own)).toBe(true);
  });
  it("nothing concerns a page where nobody is signed in", () => {
    expect(concerns({ object: "", container: "a" }, "", ["a"], none)).toBe(false);
    expect(concerns({ object: "m1", container: "a" }, "", ["a"], none)).toBe(false);
  });
});

describe("marking read", () => {
  it("clears the channel and nothing else", () => {
    const s = markRead(fromServer(server), "a");
    expect(s.counts).toEqual({ b: 1 });
    expect(s.inbox).toBe(2);
    expect(s.parents).toEqual(server.parents);
  });
  it("does not change the state it is given", () => {
    const before = fromServer(server);
    markRead(before, "a");
    expect(before.counts).toEqual({ a: 3, b: 1 });
  });
  it("is the same state when there was nothing to read", () => {
    const s = fromServer(server);
    expect(markRead(s, "zzz")).toBe(s);
    expect(markRead(markRead(s, "a"), "a").counts).toEqual({ b: 1 });
  });
  it("lasts until the server counts again", () => {
    const s = markRead(fromServer(server), "a");
    expect(shown(s, "a")).toBe(0);
    expect(shown(fromServer({ channels: { a: 1 } }), "a")).toBe(1);
  });
});

describe("what is shown", () => {
  const s = fromServer(server);
  it("is the count of the channel", () => {
    expect(shown(s, "a")).toBe(3);
    expect(shown(s, "nothing")).toBe(0);
  });
  it("is nothing for the channel being read", () => {
    expect(shown(s, "a", "a")).toBe(0);
    expect(shown(s, "b", "a")).toBe(1);
  });
  it("is capped in the badge", () => {
    expect(badgeText(1)).toBe("1");
    expect(badgeText(99)).toBe("99");
    expect(badgeText(100)).toBe("99+");
  });
  it("adds up", () => {
    expect(total(s)).toBe(6);
    expect(total(s, "a")).toBe(3);
    expect(total(empty())).toBe(0);
  });
});

describe("unread inside a collapsed place", () => {
  const s = fromServer(server);
  const visible = (...ids: string[]) => (id: string) => ids.includes(id);
  it("marks nothing when the channels are on screen", () => {
    expect(insideMarks(s, visible("a", "b", "space", "folder"))).toEqual([]);
  });
  it("marks the innermost place on screen", () => {
    expect(insideMarks(s, visible("b", "space", "folder"))).toEqual(["folder"]);
    expect(insideMarks(s, visible("b", "space"))).toEqual(["space"]);
  });
  it("marks a place once for several channels", () => {
    expect(insideMarks(s, visible("space"))).toEqual(["space"]);
  });
  it("marks nothing for the channel being read, or when no place is on screen", () => {
    expect(insideMarks(s, visible("b", "space"), "a")).toEqual([]);
    expect(insideMarks(s, visible())).toEqual([]);
    expect(insideMarks(fromServer({ channels: { x: 1 } }), visible("space"))).toEqual([]);
  });
});
