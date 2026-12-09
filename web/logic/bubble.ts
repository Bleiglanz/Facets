// When the formatting toolbar ("bubble menu") shows, and what a selected block offers
// instead: pure functions of the selection (implementation3.md section 1.4).

export interface SelectionFacts {
  /** The editor can be changed by this reader. */
  editable: boolean;
  /** The ends of the selection; equal for a caret. */
  from: number;
  to: number;
  /** The text inside the selection. */
  text: string;
  /** The type of the selected block when a whole block is selected, else null. */
  node: string | null;
  /** The selection is inside a code block. */
  inCode: boolean;
}

/**
 * The formatting toolbar shows for a selection of text that has text in it. Never for a
 * selected block (an embedded view, an image), inside a code block, or for a reader who
 * cannot edit.
 */
export function showBubble(s: SelectionFacts): boolean {
  return s.editable && s.node === null && !s.inCode && s.from !== s.to && s.text.length > 0;
}

export type NodeControl = "open" | "remove";

/** The blocks that have controls of their own when selected. */
export const CONTROLLED_NODES = ["embeddedView", "image"];

/** What a selected block offers: opening its source, and (for an editor) removing it. */
export function nodeControls(s: SelectionFacts): NodeControl[] {
  if (s.node === null || !CONTROLLED_NODES.includes(s.node)) return [];
  return s.editable ? ["open", "remove"] : ["open"];
}
