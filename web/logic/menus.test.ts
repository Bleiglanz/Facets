import { describe, expect, it } from "vitest";
import { clamp, filterBlocks, isPerson, mentionEmptyText, mentionRows, mentionSection, menuKey, move, orderMentions } from "./menus";

const BLOCKS = [
  { id: "text", name: "Text", keywords: "paragraph plain" },
  { id: "h1", name: "Heading 1", keywords: "title big" },
  { id: "h2", name: "Heading 2", keywords: "subtitle" },
  { id: "bullet", name: "Bulleted list", keywords: "unordered points" },
  { id: "todo", name: "To-do list", keywords: "task checkbox" },
  { id: "code", name: "Code block", keywords: "snippet pre" },
  { id: "embed", name: "Table view", keywords: "embed board calendar chart" },
];
const ids = (q: string) => filterBlocks(BLOCKS, q).map((b) => b.id);

describe("slash menu filtering", () => {
  it("shows every block for an empty query, in the order of the list", () => {
    expect(ids("")).toEqual(BLOCKS.map((b) => b.id));
    expect(ids("   ")).toEqual(BLOCKS.map((b) => b.id));
  });
  it("finds by name, anywhere in it and whatever the case", () => {
    expect(ids("head")).toEqual(["h1", "h2"]);
    expect(ids("LIST")).toEqual(["bullet", "todo"]);
    expect(ids("ing 2")).toEqual(["h2"]);
  });
  it("finds by keyword", () => {
    expect(ids("task")).toEqual(["todo"]);
    expect(ids("calen")).toEqual(["embed"]);
    expect(ids("title")).toEqual(["h1", "h2"]);
  });
  it("finds by the start of the id", () => {
    expect(ids("h")).toContain("h1");
    expect(ids("bul")).toEqual(["bullet"]);
    expect(ids("ullet")).toEqual(["bullet"]);
    expect(ids("mbed")).toEqual(["embed"]);
    expect(filterBlocks([{ id: "h1", name: "Überschrift", keywords: "" }], "H1")).toHaveLength(1);
    expect(filterBlocks([{ id: "h1", name: "Überschrift", keywords: "" }], "1")).toHaveLength(0);
  });
  it("keeps the order of the list", () => {
    expect(ids("ch")).toEqual(["todo", "embed"]);
    expect(ids("li")).toEqual(["bullet", "todo"]);
  });
  it("is empty when nothing matches", () => {
    expect(ids("zzz")).toEqual([]);
  });
});

describe("keyboard movement", () => {
  it("goes down and up", () => {
    expect(move(0, 5, 1)).toBe(1);
    expect(move(3, 5, -1)).toBe(2);
  });
  it("goes round at the ends", () => {
    expect(move(4, 5, 1)).toBe(0);
    expect(move(0, 5, -1)).toBe(4);
    expect(move(0, 1, 1)).toBe(0);
    expect(move(0, 1, -1)).toBe(0);
    expect(move(2, 5, 12)).toBe(4);
    expect(move(2, 5, -13)).toBe(4);
  });
  it("stays at 0 in an empty list", () => {
    expect(move(0, 0, 1)).toBe(0);
    expect(move(3, 0, -1)).toBe(0);
  });
  it("visits every entry once on the way round", () => {
    let at = 0;
    const seen = [];
    for (let i = 0; i < 7; i++) {
      seen.push(at);
      at = move(at, 7, 1);
    }
    expect(seen).toEqual([0, 1, 2, 3, 4, 5, 6]);
    expect(at).toBe(0);
  });
  it("stays in the list when the list gets shorter", () => {
    expect(clamp(4, 3)).toBe(2);
    expect(clamp(1, 3)).toBe(1);
    expect(clamp(4, 0)).toBe(0);
    expect(clamp(-1, 3)).toBe(0);
  });
});

describe("keys in a menu", () => {
  it("arrows move with wrap-around", () => {
    expect(menuKey("ArrowDown", 2, 3)).toEqual({ do: "move", active: 0 });
    expect(menuKey("ArrowUp", 0, 3)).toEqual({ do: "move", active: 2 });
    expect(menuKey("ArrowDown", 0, 0)).toEqual({ do: "move", active: 0 });
  });
  it("Enter and Tab choose the active entry", () => {
    expect(menuKey("Enter", 1, 3)).toEqual({ do: "choose", index: 1 });
    expect(menuKey("Tab", 2, 3)).toEqual({ do: "choose", index: 2 });
    expect(menuKey("Enter", 7, 3)).toEqual({ do: "choose", index: 2 });
  });
  it("Enter and Tab belong to the text when the menu is empty", () => {
    expect(menuKey("Enter", 0, 0)).toEqual({ do: "pass" });
    expect(menuKey("Tab", 0, 0)).toEqual({ do: "pass" });
  });
  it("Escape closes, other keys pass", () => {
    expect(menuKey("Escape", 0, 3)).toEqual({ do: "close" });
    expect(menuKey("a", 0, 3)).toEqual({ do: "pass" });
    expect(menuKey("ArrowLeft", 0, 3)).toEqual({ do: "pass" });
  });
});

describe("the @ menu", () => {
  const m = (id: string, facet: string) => ({ id, facet, title: id, hint: "" });
  const mixed = [m("doc", "document"), m("ann", "user"), m("chan", "channel"), m("team", "group"), m("bob", "user"), m("file", "file")];
  it("knows people", () => {
    expect(isPerson("user")).toBe(true);
    expect(isPerson("group")).toBe(true);
    expect(isPerson("document")).toBe(false);
    expect(isPerson(null)).toBe(false);
    expect(isPerson(undefined)).toBe(false);
    expect(mentionSection("group")).toBe("People");
    expect(mentionSection("ticket")).toBe("Link to");
  });
  it("puts people and groups first and keeps the order within each part", () => {
    expect(orderMentions(mixed).map((x) => x.id)).toEqual(["ann", "team", "bob", "doc", "chan", "file"]);
    expect(orderMentions([])).toEqual([]);
  });
  it("heads each part once, and numbers the entries for the keyboard", () => {
    const rows = mentionRows(orderMentions(mixed));
    expect(rows.map((r) => ("heading" in r ? `# ${r.heading}` : `${r.index} ${r.item.id}`))).toEqual([
      "# People", "0 ann", "1 team", "2 bob", "# Link to", "3 doc", "4 chan", "5 file",
    ]);
  });
  it("has one heading when there is one part, and none when empty", () => {
    expect(mentionRows([m("doc", "document")]).filter((r) => "heading" in r)).toEqual([{ heading: "Link to" }]);
    expect(mentionRows([m("ann", "user")]).filter((r) => "heading" in r)).toEqual([{ heading: "People" }]);
    expect(mentionRows([])).toEqual([]);
  });
  it("says why it is empty", () => {
    expect(mentionEmptyText("")).toBe("Type a name or a title");
    expect(mentionEmptyText("xy")).toBe("Nobody and nothing matches");
  });
});
