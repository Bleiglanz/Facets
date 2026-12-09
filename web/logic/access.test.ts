import { describe, expect, it } from "vitest";
import { accessChanged, CLOSE_RIGHTS, reconnects, rightsChanged, type PageAccess } from "./access";

const page = (title: boolean | null, editors: Record<string, boolean> = {}): PageAccess => ({ title, editors });

describe("a fresh copy of the open page", () => {
  it("says nothing new when it allows the same", () => {
    expect(accessChanged(page(true, { "a/1": true }), page(true, { "a/1": true }))).toBe(false);
    expect(accessChanged(page(false, { "a/1": false }), page(false, { "a/1": false }))).toBe(false);
    expect(accessChanged(page(null), page(null))).toBe(false);
  });
  it("differs when the text became read-only, or editable again", () => {
    expect(accessChanged(page(true, { "a/1": true }), page(true, { "a/1": false }))).toBe(true);
    expect(accessChanged(page(false, { "a/1": false }), page(false, { "a/1": true }))).toBe(true);
  });
  it("differs when the title became read-only, or editable again", () => {
    expect(accessChanged(page(true), page(false))).toBe(true);
    expect(accessChanged(page(false), page(true))).toBe(true);
  });
  it("looks at every text of the page", () => {
    expect(accessChanged(page(true, { "a/1": true, "a/2": true }), page(true, { "a/1": true, "a/2": false }))).toBe(true);
  });
  it("does not take a missing title or text for a change of rights", () => {
    expect(accessChanged(page(true, { "a/1": true }), page(null, {}))).toBe(false);
    expect(accessChanged(page(null, {}), page(false, { "a/1": false }))).toBe(false);
  });
});

describe("the close code of the collaboration socket", () => {
  it("names a change of rights", () => {
    expect(CLOSE_RIGHTS).toBe(4003);
    expect(rightsChanged(4003)).toBe(true);
    for (const code of [1000, 1006, 4001, 4002, 4401, undefined, null]) expect(rightsChanged(code)).toBe(false);
  });
  it("decides whether the connection comes back by itself", () => {
    for (const code of [1000, 1001, 1006, 1011, 1012, 4000]) expect(reconnects(code), String(code)).toBe(true);
    for (const code of [4001, 4002, 4003, 4400, 4401, 4499]) expect(reconnects(code), String(code)).toBe(false);
    expect(reconnects(4500)).toBe(true);
  });
});
