// The slash menu and the "@" menu: which entries a query leaves, in which order, and
// where the keyboard moves. No DOM.

export interface MenuBlock {
  id: string;
  name: string;
  /** Further words the block is found by, separated by spaces. */
  keywords: string;
}

/**
 * The blocks a slash query leaves, in the order of the list: those whose name, keywords or
 * id match. An empty query leaves all.
 */
export function filterBlocks<B extends MenuBlock>(blocks: B[], query: string): B[] {
  const q = query.trim().toLowerCase();
  if (!q) return blocks;
  return blocks.filter((b) => b.name.toLowerCase().includes(q) || b.keywords.toLowerCase().includes(q) || b.id.toLowerCase().startsWith(q));
}

/** The entry `delta` steps on, going round at both ends; 0 in an empty list. */
export function move(active: number, count: number, delta: number): number {
  if (count <= 0) return 0;
  return (((active + delta) % count) + count) % count;
}

/** The active entry after the list changed: the same place, or the last entry. */
export function clamp(active: number, count: number): number {
  return Math.min(Math.max(0, active), Math.max(0, count - 1));
}

/** What a key does in an open menu. */
export type KeyAction = { do: "move"; active: number } | { do: "choose"; index: number } | { do: "close" } | { do: "pass" };

export function menuKey(key: string, active: number, count: number): KeyAction {
  switch (key) {
    case "ArrowDown":
      return { do: "move", active: move(active, count, 1) };
    case "ArrowUp":
      return { do: "move", active: move(active, count, -1) };
    case "Enter":
    case "Tab":
      // With nothing to choose the key belongs to the text.
      return count > 0 ? { do: "choose", index: clamp(active, count) } : { do: "pass" };
    case "Escape":
      return { do: "close" };
    default:
      return { do: "pass" };
  }
}

export interface MentionEntry {
  id: string;
  facet: string;
  title: string;
  hint: string;
}

export const isPerson = (facet: string | null | undefined) => facet === "user" || facet === "group";

/** The heading an entry of the "@" menu stands under. */
export const mentionSection = (facet: string) => (isPerson(facet) ? "People" : "Link to");

/** People and groups first, then everything else; within each part the order given. */
export function orderMentions<M extends MentionEntry>(items: M[]): M[] {
  return [...items.filter((i) => isPerson(i.facet)), ...items.filter((i) => !isPerson(i.facet))];
}

/** The "@" menu as rows: a heading where a part begins, and the entries with their index. */
export function mentionRows<M extends MentionEntry>(items: M[]): ({ heading: string } | { item: M; index: number })[] {
  const rows: ({ heading: string } | { item: M; index: number })[] = [];
  let section = "";
  items.forEach((item, index) => {
    const s = mentionSection(item.facet);
    if (s !== section) {
      section = s;
      rows.push({ heading: s });
    }
    rows.push({ item, index });
  });
  return rows;
}

/** What the "@" menu says when it has no entries. */
export const mentionEmptyText = (query: string) => (query ? "Nobody and nothing matches" : "Type a name or a title");
