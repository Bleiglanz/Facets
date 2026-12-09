import { describe, expect, it } from "vitest";
import { emptyParts, emptyText, pickerKind } from "./pickertext";

describe("the kind of a picker", () => {
  it("follows the column", () => {
    expect(pickerKind({ file: true })).toBe("file");
    expect(pickerKind({ people: true })).toBe("people");
    expect(pickerKind({})).toBe("relation");
    expect(pickerKind({ file: false, people: false })).toBe("relation");
  });
});

describe("an empty picker", () => {
  it("of people", () => {
    expect(emptyText("people", "")).toBe("No users yet");
    expect(emptyText("people", "zz")).toBe("No matching people");
  });
  it("of rows names the table", () => {
    expect(emptyText("relation", "", "Customers")).toBe("No rows in Customers yet");
    expect(emptyText("relation", "zz", "Customers")).toBe("No matching rows");
  });
  it("of rows of a table without a name", () => {
    expect(emptyText("relation", "")).toBe("No rows in Untitled yet");
    expect(emptyText("relation", "", null)).toBe("No rows in Untitled yet");
    expect(emptyText("relation", "", "  ")).toBe("No rows in Untitled yet");
  });
  it("of files", () => {
    expect(emptyText("file", "")).toBe("No files yet");
    expect(emptyText("file", "zz")).toBe("No matching files");
  });
  it("treats a query of spaces as no query", () => {
    expect(emptyText("people", "  ")).toBe("No users yet");
    expect(emptyText("file", " ")).toBe("No files yet");
    expect(emptyText("relation", " ", "Customers")).toBe("No rows in Customers yet");
  });
  it("gives the table name apart, to be set in italics", () => {
    expect(emptyParts("relation", "", "Customers")).toEqual({ before: "No rows in ", name: "Customers", after: " yet" });
    expect(emptyParts("relation", "zz", "Customers")).toEqual({ before: "No matching rows", name: "", after: "" });
    expect(emptyParts("people", "", "Customers")).toEqual({ before: "No users yet", name: "", after: "" });
    expect(emptyParts("file", "", "Customers")).toEqual({ before: "No files yet", name: "", after: "" });
  });
});
