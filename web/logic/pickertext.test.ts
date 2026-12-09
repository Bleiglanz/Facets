import { describe, expect, it } from "vitest";
import { emptyText } from "./pickertext";

describe("an empty picker", () => {
  it("says that nothing matches a query", () => {
    expect(emptyText("relation", "abc")).toBe("No matching rows");
    expect(emptyText("file", "abc")).toBe("No matching files");
  });
  it("says that nothing is there yet", () => {
    expect(emptyText("relation", "")).toBe("No rows to link to");
    expect(emptyText("file", "")).toBe("No files attached to this row yet");
  });
});
