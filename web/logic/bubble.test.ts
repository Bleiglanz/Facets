import { describe, expect, it } from "vitest";
import { nodeControls, showBubble, type SelectionFacts } from "./bubble";

const text: SelectionFacts = { editable: true, from: 3, to: 9, text: "format", node: null, inCode: false };

describe("the formatting toolbar", () => {
  it("shows for selected text", () => {
    expect(showBubble(text)).toBe(true);
    expect(showBubble({ ...text, from: 9, to: 3 })).toBe(true);
    expect(showBubble({ ...text, text: "a" })).toBe(true);
  });
  it("does not show for a caret", () => {
    expect(showBubble({ ...text, to: 3, text: "" })).toBe(false);
  });
  it("does not show for a selection without text: an empty line, a block between two lines", () => {
    expect(showBubble({ ...text, text: "" })).toBe(false);
  });
  it("never shows for a selected block: an embedded view, an image, a rule", () => {
    for (const node of ["embeddedView", "image", "horizontalRule", "anything"]) {
      expect(showBubble({ ...text, node }), node).toBe(false);
      // A selected block reaches from its start to its end, and may count text inside.
      expect(showBubble({ ...text, node, from: 3, to: 4, text: "caption" }), node).toBe(false);
    }
  });
  it("does not show inside a code block", () => {
    expect(showBubble({ ...text, inCode: true })).toBe(false);
  });
  it("does not show to a reader who cannot edit", () => {
    expect(showBubble({ ...text, editable: false })).toBe(false);
  });
  it("shows only when everything holds", () => {
    for (const editable of [true, false]) {
      for (const inCode of [true, false]) {
        for (const node of [null, "image"]) {
          for (const t of ["", "x"]) {
            const want = editable && !inCode && node === null && t !== "";
            expect(showBubble({ editable, from: 1, to: 2, text: t, node, inCode })).toBe(want);
          }
        }
      }
    }
  });
});

describe("the controls of a selected block", () => {
  it("are offered for an embedded view and for an image", () => {
    expect(nodeControls({ ...text, node: "embeddedView" })).toEqual(["open", "remove"]);
    expect(nodeControls({ ...text, node: "image" })).toEqual(["open", "remove"]);
  });
  it("are not offered for other blocks or for text", () => {
    expect(nodeControls({ ...text, node: "horizontalRule" })).toEqual([]);
    expect(nodeControls(text)).toEqual([]);
  });
  it("leave out removing for a reader who cannot edit", () => {
    expect(nodeControls({ ...text, node: "embeddedView", editable: false })).toEqual(["open"]);
    expect(nodeControls({ ...text, node: "image", editable: false })).toEqual(["open"]);
  });
});
