import { describe, expect, it } from "vitest";
import { BATCH_MAX, COLLECT_MS, JITTER_MS, RETRIES, addToBatch, batchDelay, batchFetch, goneFrom, retryAfter } from "./batch";

describe("fetching after events in batches", () => {
  it("waits the collecting time and up to the jitter more", () => {
    expect(batchDelay(0)).toBe(COLLECT_MS);
    expect(batchDelay(0.5)).toBe(COLLECT_MS + JITTER_MS / 2);
    expect(batchDelay(0.999999999)).toBeLessThan(COLLECT_MS + JITTER_MS);
    // Whatever the source of chance says, the wait stays within its bounds.
    expect(batchDelay(1)).toBeLessThan(COLLECT_MS + JITTER_MS);
    expect(batchDelay(7)).toBeLessThan(COLLECT_MS + JITTER_MS);
    expect(batchDelay(-1)).toBe(COLLECT_MS);
  });
  it("collects each id once, in order", () => {
    let pending: string[] = [];
    for (const id of ["b", "a", "b", "c", "a"]) pending = addToBatch(pending, id);
    expect(pending).toEqual(["b", "a", "c"]);
    const same = addToBatch(pending, "a");
    expect(same).toBe(pending);
  });
  it("asks for the collected messages in one request", () => {
    expect(batchFetch("chan", [])).toEqual({ how: "nothing" });
    expect(batchFetch("chan", ["a"])).toEqual({ how: "changed", url: "/ui/messages/chan/changed?ids=a", ids: ["a"] });
    expect(batchFetch("chan", ["a", "b", "c"])).toEqual({ how: "changed", url: "/ui/messages/chan/changed?ids=a,b,c", ids: ["a", "b", "c"] });
  });
  it("fetches the newest page instead when too many changed", () => {
    const many = Array.from({ length: BATCH_MAX + 1 }, (_, i) => `m${i}`);
    expect(batchFetch("chan", many)).toEqual({ how: "page" });
    expect(batchFetch("chan", many.slice(1)).how).toBe("changed");
  });
  it("tries a fetch again that a busy or unreachable server did not answer, each time later", () => {
    expect(retryAfter(0, 503, 0)).toBe(1000);
    expect(retryAfter(1, 0, 0)).toBe(2000);
    expect(retryAfter(2, 429, 0.5)).toBe(4500);
    expect(retryAfter(0, 500, 5)).toBeLessThan(2000);
    expect(retryAfter(0, 500, -1)).toBe(1000);
    // Not for ever, and not what would be refused again.
    expect(retryAfter(RETRIES, 503, 0)).toBeNull();
    for (const status of [200, 400, 403, 404]) expect(retryAfter(0, status, 0)).toBeNull();
  });
  it("knows which of the messages asked for are gone", () => {
    expect(goneFrom(["a", "b", "c"], ["c", "a"])).toEqual(["b"]);
    expect(goneFrom(["a"], ["a"])).toEqual([]);
    expect(goneFrom([], ["a"])).toEqual([]);
  });
});
