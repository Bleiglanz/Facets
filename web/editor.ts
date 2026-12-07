// The collaborative rich-text editor island (Tiptap + Yjs). Implemented in phase 5.
import type { Island } from "./app";

export function mountEditor(el: HTMLElement): Island {
  return { el, destroy() {} };
}
