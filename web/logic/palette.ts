// The quick-open palette: the groups its results are listed in, where the arrow keys move,
// and how a result is opened. No DOM.

import { move } from "./menus";

/** The type filter: a facet name and the label of its chip; "" is everything. */
export const TYPES: [string, string][] = [
  ["", "All"],
  ["document", "Documents"],
  ["ticket", "Tickets"],
  ["message", "Messages"],
  ["channel", "Channels"],
  ["file", "Files"],
  ["datatable", "Tables"],
  ["space", "Spaces"],
];

/** A line of the result list as the server sends it: a heading, or a result. */
export type Entry = { heading: string } | { id: string; facet?: string };

export interface Group {
  heading: string;
  /** The results under the heading, each with its place among all results. */
  items: { id: string; facet?: string; index: number }[];
}

/**
 * The result list as groups: each heading with the results that follow it. Results before
 * any heading form a group without one. A heading without results stays (it is how the
 * list says "No results").
 */
export function groups(entries: Entry[]): Group[] {
  const out: Group[] = [];
  let index = 0;
  for (const e of entries) {
    if ("heading" in e) out.push({ heading: e.heading, items: [] });
    else {
      if (!out.length) out.push({ heading: "", items: [] });
      out[out.length - 1].items.push({ ...e, index: index++ });
    }
  }
  return out;
}

/** The number of results in the groups. */
export const resultCount = (gs: Group[]) => gs.reduce((n, g) => n + g.items.length, 0);

/**
 * The selected result after an arrow key: one on (`delta` 1) or back (-1) across the
 * groups, going round at the ends. `current` is -1 when nothing is selected; -1 is
 * returned when there are no results.
 */
export function moveSelection(current: number, count: number, delta: number): number {
  if (count <= 0) return -1;
  if (current < 0) return delta > 0 ? 0 : count - 1;
  return move(current, count, delta);
}

/** The result Enter opens: the selected one, or the first. */
export const enterTarget = (current: number, count: number): number => (count <= 0 ? -1 : Math.max(0, Math.min(current, count - 1)));

/** How a result is opened. */
export type Open = "tab" | "full" | "in-app";

/**
 * With Ctrl or Cmd a result opens in a new tab. A message's address redirects to its page
 * at the message, which needs a full navigation; everything else opens inside the app.
 */
export function openHow(facet: string | undefined, newTab: boolean): Open {
  if (newTab) return "tab";
  return facet === "message" ? "full" : "in-app";
}

/** A click the palette handles itself: the plain left click. Others are the browser's. */
export const ownClick = (ev: { ctrlKey: boolean; metaKey: boolean; shiftKey: boolean; button: number }) =>
  !(ev.ctrlKey || ev.metaKey || ev.shiftKey || ev.button !== 0);

/** The address the results of a query and a type filter are fetched from. */
export const resultsUrl = (query: string, kind: string) => `/ui/palette?q=${encodeURIComponent(query.trim())}&type=${encodeURIComponent(kind)}`;
