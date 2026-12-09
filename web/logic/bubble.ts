// When the formatting toolbar ("bubble menu") shows: a pure function of the selection.

export interface SelectionFacts {
  /** The editor can be changed by this reader. */
  editable: boolean;
  /** The ends of the selection; equal for a caret. */
  from: number;
  to: number;
  /** The selection is inside a code block. */
  inCode: boolean;
}

export function showBubble(s: SelectionFacts): boolean {
  return s.editable && s.from !== s.to && !s.inCode;
}
