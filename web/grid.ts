// The table island (Tabulator). Implemented in phase 4.
import type { Island } from "./app";

export function mountGrid(el: HTMLElement): Island {
  return { el, destroy() {} };
}
