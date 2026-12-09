// Filters of a row source: the conditions each kind of column has, how the fields of the
// filter popover become a filter, and how filters are written in a view's configuration.

import { parseTyped } from "./dates";

/** A column of the catalog, or the pseudo-column "state". */
export interface FilterColumn {
  id: number | "state";
  name: string;
  kind: string;
  file?: boolean;
  /** A relation to people, and the name of the table a relation leads to (for its picker). */
  people?: boolean;
  target_name?: string | null;
  /** The values a text column is limited to; for the state, the names of the states. */
  choices?: string[];
}

export interface Filter {
  col: number | "state";
  op: string;
  value?: unknown;
  value2?: unknown;
  /** What a relation filter shows for its value. */
  label?: string;
}

/** Per kind of column: the operators, each with the word the interface uses. */
export const OPS: Record<string, [string, string][]> = {
  text: [["contains", "contains"], ["equals", "is"], ["empty", "is empty"]],
  richtext: [["contains", "contains"], ["empty", "is empty"]],
  integer: [["=", "="], ["<", "<"], [">", ">"], ["between", "between"]],
  numeric: [["=", "="], ["<", "<"], [">", ">"], ["between", "between"]],
  date: [["=", "is"], ["<", "before"], [">", "after"], ["between", "between"]],
  timestamp: [["<", "before"], [">", "after"], ["between", "between"]],
  boolean: [["is", "is"]],
  relation: [["is", "is"]],
  state: [["is", "is"], ["is_not", "is not"]],
};

/** The pseudo-column for the workflow state, when the source has one. */
export function stateColumn(states: { name: string }[] | undefined): FilterColumn[] {
  return states?.length ? [{ id: "state", name: "State", kind: "state", choices: states.map((s) => s.name) }] : [];
}

/** Filters as they are written in a view's configuration. */
export function filtersToConfig(filters: Filter[]): Record<string, unknown>[] {
  return filters.map((f) => {
    const o: Record<string, unknown> = { column: f.col, op: f.op };
    if (f.value !== undefined && f.value !== null) o.value = f.value;
    if (f.value2 !== undefined && f.value2 !== null) o.value2 = f.value2;
    if (f.label) o.label = f.label;
    return o;
  });
}

/** The filters of a stored configuration; anything that is not a list is none. */
export function filtersFromConfig(raw: unknown): Filter[] {
  if (!Array.isArray(raw)) return [];
  return raw
    .filter((f) => f && typeof f === "object")
    .map((f: any) => ({ col: f.column ?? f.col, op: f.op, value: f.value, value2: f.value2, label: f.label }));
}

/** The typed value of a filter field, as the API takes it; null when there is none. */
export function typedValue(c: FilterColumn, v: unknown): unknown {
  if (v == null || v === "") return null;
  switch (c.kind) {
    case "integer":
    case "numeric": {
      const n = Number(v);
      return Number.isFinite(n) ? n : null;
    }
    case "date":
      return parseTyped(String(v), false) ?? null;
    case "timestamp": {
      // Typed or picked as local time.
      const typed = parseTyped(String(v), true);
      const d = new Date(typed ?? "");
      return Number.isNaN(d.getTime()) ? null : d.toISOString();
    }
    default:
      return v;
  }
}

/** Which fields the popover shows for a column and an operator. */
export type ValueControl = "none" | "boolean" | "choice" | "relation" | "between" | "single";

export function valueControl(c: FilterColumn, op: string): ValueControl {
  if (op === "empty") return "none";
  if (c.kind === "boolean") return "boolean";
  if (c.kind === "state" || (c.kind === "text" && !!c.choices?.length && op === "equals")) return "choice";
  if (c.kind === "relation") return "relation";
  return op === "between" ? "between" : "single";
}

export interface FilterFields {
  value?: unknown;
  value2?: unknown;
  /** The row picked for a relation filter; null for "empty". */
  relation?: { id: string; title?: string | null } | null;
}

/**
 * The filter the popover's fields describe, or which field (0 or 1) lacks a usable value.
 */
export function buildFilter(c: FilterColumn, op: string, fields: FilterFields): { filter: Filter } | { missing: 0 | 1 } {
  const f: Filter = { col: c.id, op };
  if (op === "empty") return { filter: f };
  if (c.kind === "boolean") f.value = fields.value === true || fields.value === "true";
  else if (c.kind === "state") f.value = String(fields.value ?? "");
  else if (c.kind === "relation") {
    f.value = fields.relation?.id ?? null;
    f.label = fields.relation ? fields.relation.title || "Untitled" : "empty";
  } else {
    f.value = typedValue(c, fields.value);
    if (f.value == null) return { missing: 0 };
    if (op === "between") {
      f.value2 = typedValue(c, fields.value2);
      if (f.value2 == null) return { missing: 1 };
    }
  }
  return { filter: f };
}

/** The three parts of a filter chip; null when its column is gone. */
export function chipText(f: Filter, columns: FilterColumn[]): { name: string; op: string; value: string } | null {
  const c = columns.find((x) => x.id === f.col);
  if (!c) return null;
  const op = OPS[c.kind]?.find((o) => o[0] === f.op)?.[1] ?? f.op;
  let value = "";
  if (f.op === "between") value = `${f.value ?? ""} – ${f.value2 ?? ""}`;
  else if (f.op !== "empty") {
    if (c.kind === "relation") value = f.label ?? (f.value ? "a row" : "empty");
    else if (c.kind === "boolean") value = f.value ? "checked" : "unchecked";
    else value = String(f.value ?? "");
  }
  return { name: c.name, op, value };
}
