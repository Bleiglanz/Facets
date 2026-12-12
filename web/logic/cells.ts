// Cell values: how a value of each column kind is shown, and how what an editor produced
// becomes the value the API takes. No DOM; the locale and the time zone are arguments so
// that the rules can be tested (the callers leave them out: the browser's own).

export interface CellChoice {
  id: number;
  label: string;
  color: string;
}

export interface CellColumn {
  id: number;
  kind: string;
  /** The options of a choice column, in their order. */
  choices?: CellChoice[];
}

/** Relation and file cells hold a list of targets; their values are not in `cells`. */
export const isList = (c: { kind: string }) => c.kind === "relation" || c.kind === "file";

/** The colours an option can have (web/styles/tokens.css: --tag-<name>-bg, -fg). */
export const CHOICE_COLORS = ["gray", "blue", "green", "amber", "red", "purple", "pink", "teal"] as const;

/** The option of a choice column that a cell holds. */
export function choiceOf(c: CellColumn, v: unknown): CellChoice | null {
  if (v == null || v === "") return null;
  return c.choices?.find((ch) => ch.id === Number(v)) ?? null;
}

export interface CellRelation {
  id: string;
  title?: string | null;
  access?: boolean;
}

export interface CellRow {
  id: string;
  cells?: Record<string, unknown>;
  relations?: Record<string, CellRelation[] | null>;
  meta?: { state?: string | null; category?: string | null; number?: number | null; position?: number | null };
  /** The tags the reader can see. */
  tags?: { id: string; name: string; color: string }[] | null;
}

/** The grid's field name of a column. */
export const field = (c: CellColumn | number) => `c${typeof c === "number" ? c : c.id}`;

/** A row of the API as the flat record the grid holds. */
export function toRow(r: CellRow, columns: CellColumn[]): Record<string, unknown> {
  const out: Record<string, unknown> = {
    id: r.id,
    __number: r.meta?.number ?? null,
    __state: r.meta?.state ?? null,
    __category: r.meta?.category ?? null,
    __position: r.meta?.position ?? null,
    __tags: r.tags ?? [],
  };
  for (const c of columns) {
    out[field(c)] = isList(c) ? (r.relations?.[c.id] ?? []) : (r.cells?.[c.id] ?? null);
  }
  return out;
}

const HAS_ZONE = /[zZ]|[+-]\d\d:?\d\d$/;

/** What an editor produced, as the value the API takes for a column of this kind. */
export function fromCell(c: CellColumn, v: unknown): unknown {
  // A relation or file cell is sent as the list of its targets' ids, in order.
  if (isList(c)) return Array.isArray(v) ? (v as CellRelation[]).map((x) => x.id) : [];
  if (v === "" || v === undefined) return null;
  if (c.kind === "choice") return v === null ? null : Number(v);
  if (c.kind === "integer" || c.kind === "numeric") {
    if (v === null) return null;
    const n = typeof v === "number" ? v : Number(String(v).trim());
    // Not a number: the server says so, with its own message.
    return isNaN(n) ? String(v) : n;
  }
  if (c.kind === "timestamp" && typeof v === "string" && !HAS_ZONE.test(v)) {
    // A date-time typed or picked is local time.
    const d = new Date(v);
    return isNaN(d.getTime()) ? v : d.toISOString();
  }
  return v;
}

/** The first line of a text that is not blank. */
export function firstLine(v: unknown): string {
  return (
    String(v ?? "")
      .split("\n")
      .find((l) => l.trim()) ?? ""
  );
}

/** A number as the grid shows it: grouped as the locale does, no digits lost. */
export function formatNumber(v: unknown, locale?: string): string {
  if (v == null || v === "") return "";
  const n = Number(v);
  if (isNaN(n)) return String(v);
  return n.toLocaleString(locale, { maximumFractionDigits: 20 });
}

/** A number as cards and calendar entries show it: at most two decimals. */
export function formatShortNumber(v: unknown, locale?: string): string {
  const n = Number(v);
  if (isNaN(n)) return String(v);
  return new Intl.NumberFormat(locale, { maximumFractionDigits: 2 }).format(n);
}

/** A date (YYYY-MM-DD, or a timestamp) as text; what is not a date stays as it is. */
export function formatDate(v: string, locale?: string): string {
  const d = new Date(v.length === 10 ? v + "T00:00:00Z" : v);
  if (isNaN(d.getTime())) return v;
  return d.toLocaleDateString(locale, { day: "numeric", month: "short", year: "numeric", timeZone: "UTC" });
}

/** A timestamp as text in local time (or in `timeZone`). */
export function formatTimestamp(v: string, locale?: string, timeZone?: string): string {
  const d = new Date(v);
  if (isNaN(d.getTime())) return v;
  return d.toLocaleString(locale, { day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit", timeZone });
}

/** An ISO timestamp as local "YYYY-MM-DDTHH:MM"; "" when it is not a timestamp. */
export function toLocalInput(v: string): string {
  const d = new Date(v);
  if (isNaN(d.getTime())) return "";
  const p = (n: number) => String(n).padStart(2, "0");
  return `${String(d.getFullYear()).padStart(4, "0")}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}`;
}

/** The text of a cell on a card, in a calendar entry or in a list. */
export function cellText(c: CellColumn, r: CellRow, locale?: string, timeZone?: string): string {
  if (isList(c)) {
    return (r.relations?.[c.id] ?? []).map((v) => (v.access === false ? "No access" : v.title || "Untitled")).join(", ");
  }
  const v = r.cells?.[c.id];
  if (v == null || v === "") return "";
  if (c.kind === "choice") return choiceOf(c, v)?.label ?? "";
  if (c.kind === "boolean") return v ? "Yes" : "";
  if (c.kind === "date") return formatDate(String(v), locale);
  if (c.kind === "timestamp") return formatTimestamp(String(v), locale, timeZone);
  if (c.kind === "integer" || c.kind === "numeric") return formatShortNumber(v, locale);
  return String(v).split("\n")[0];
}

/** What leaving a cell editor does: nothing changed or not a number (keep), or a value. */
export type Typed = { keep: true } | { keep: false; value: unknown };

/** The result of a text or number editor whose text was `initial` and is now `text`. */
export function typedCell(number: boolean, text: string, initial: string): Typed {
  if (text === initial) return { keep: true };
  if (!number) return { keep: false, value: text };
  if (text.trim() === "") return { keep: false, value: null };
  const n = Number(text);
  return isNaN(n) ? { keep: true } : { keep: false, value: n };
}

// ---------------------------------------------------------------------------
// Lists of targets (relation and file cells) and manual order
// ---------------------------------------------------------------------------

/** The list with `v` added at its end, or without it when it is there already. */
export function toggleTarget<T extends { id: string }>(list: T[], v: T): T[] {
  return list.some((x) => x.id === v.id) ? list.filter((x) => x.id !== v.id) : [...list, v];
}

/** The list with the entry at `from` moved to `to`; out of range changes nothing. */
export function moveTarget<T>(list: T[], from: number, to: number): T[] {
  if (from === to || from < 0 || to < 0 || from >= list.length || to >= list.length) return list;
  const out = list.slice();
  const [x] = out.splice(from, 1);
  out.splice(to, 0, x);
  return out;
}

/** Whether two lists hold the same targets in the same order. */
export function sameTargets(a: { id: string }[], b: { id: string }[]): boolean {
  return a.length === b.length && a.every((x, i) => x.id === b[i].id);
}

/**
 * The position that places an object between two neighbours of a manual order: their
 * mean; one step before the first or after the last; null when it has no neighbours (or
 * they have no position), which leaves it where it is.
 */
export function between(before: number | null | undefined, after: number | null | undefined): number | null {
  const b = typeof before === "number" && isFinite(before) ? before : null;
  const a = typeof after === "number" && isFinite(after) ? after : null;
  if (b !== null && a !== null) return (b + a) / 2;
  if (b !== null) return b + 1;
  if (a !== null) return a - 1;
  return null;
}
