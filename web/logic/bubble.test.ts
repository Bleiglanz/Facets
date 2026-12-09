import { describe, expect, it } from "vitest";
import { showBubble, type SelectionFacts } from "./bubble";

const text: SelectionFacts = { editable: true, from: 3, to: 9, inCode: false };

describe("the formatting toolbar", () => {
  it("shows for selected text", () => {
    expect(showBubble(text)).toBe(true);
    expect(showBubble({ ...text, from: 9, to: 3 })).toBe(true);
  });
  it("does not show for a caret", () => {
    expect(showBubble({ ...text, to: 3 })).toBe(false);
  });
  it("does not show inside a code block", () => {
    expect(showBubble({ ...text, inCode: true })).toBe(false);
  });
  it("does not show to a reader who cannot edit", () => {
    expect(showBubble({ ...text, editable: false })).toBe(false);
  });
});
