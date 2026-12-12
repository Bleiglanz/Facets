import { describe, expect, it } from "vitest";
import { cleanName, createOffer, optionHint, toggleTag, validName, type TagOption } from "./tags";

const tag = (id: string, name: string, space = "s1"): TagOption => ({ id, name, color: "gray", space, space_title: space === "s1" ? "Here" : "" });

describe("tag names", () => {
  it("drops the number sign, blanks around the name and line breaks", () => {
    expect(cleanName("  #urgent ")).toBe("urgent");
    expect(cleanName("## two words")).toBe("two words");
    expect(cleanName("a\nb")).toBe("a b");
    expect(cleanName("x".repeat(80))).toHaveLength(50);
  });

  it("refuses nothing and a number sign inside", () => {
    expect(validName("")).toBe(false);
    expect(validName("a#b")).toBe(false);
    expect(validName("later")).toBe(true);
  });
});

describe("offering to create a tag", () => {
  const found = [tag("1", "Urgent"), tag("2", "Later", "s2")];

  it("offers a name the space does not have", () => {
    expect(createOffer("#new", found, "s1", true)).toBe("new");
    // A tag of that name in another space does not stand in the way.
    expect(createOffer("later", found, "s1", true)).toBe("later");
  });

  it("does not offer a name that is taken, in any case", () => {
    expect(createOffer("URGENT", found, "s1", true)).toBeNull();
  });

  it("does not offer without the right, a space or a name", () => {
    expect(createOffer("new", found, "s1", false)).toBeNull();
    expect(createOffer("new", found, null, true)).toBeNull();
    expect(createOffer(" # ", found, "s1", true)).toBeNull();
    expect(createOffer("a#b", found, "s1", true)).toBeNull();
  });
});

describe("choosing", () => {
  it("adds at the end and removes", () => {
    const a = tag("1", "a");
    const b = tag("2", "b");
    expect(toggleTag([a], b)).toEqual([a, b]);
    expect(toggleTag([a, b], a)).toEqual([b]);
  });

  it("names the space of a tag from elsewhere", () => {
    expect(optionHint(tag("1", "a"), "s1")).toBe("");
    expect(optionHint(tag("1", "a", "s1"), "s2")).toBe("Here");
    expect(optionHint(tag("1", "a", "s2"), "s1")).toBe("another space");
  });
});
