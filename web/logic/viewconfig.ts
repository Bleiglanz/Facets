// View settings: the configuration ("specification") a view's controls describe, what a
// renderer needs filled in, and whether the working state differs from the saved one.

import { field } from "./cells";
import { filtersToConfig, type Filter } from "./filters";

export type Key = number | "state" | "created_at" | "created_by";

export interface ChartConfig {
  type: string;
  x?: Key | null;
  y?: { agg: string; column?: number | null };
  series?: Key | null;
}

export interface Config {
  filters?: Record<string, unknown>[];
  sorts?: { column: Key; dir?: string }[];
  columns?: number[];
  group_by?: Key | null;
  date?: number | null;
  chart?: ChartConfig | null;
}

export interface ViewColumn {
  id: number;
  name: string;
  kind: string;
  file?: boolean;
  /** A relation or file column whose cells hold several targets. */
  multi?: boolean;
  primary?: boolean;
}

export const CHART_TYPES: [string, string][] = [["bar", "Bars"], ["line", "Line"], ["pie", "Pie"], ["number", "Number"]];
export const AGGREGATES: [string, string][] = [["count", "Count"], ["sum", "Sum"], ["avg", "Average"], ["min", "Minimum"], ["max", "Maximum"]];

/** The value of a select as a key: a column id, a named key, or none. */
export const parseKey = (v: string): Key | null => (v === "" ? null : /^\d+$/.test(v) ? Number(v) : (v as Key));

/** A column a card stands in one column of the board for: one value per row. */
const groups = (c: ViewColumn) => c.kind === "text" || c.kind === "boolean" || c.kind === "choice" || (c.kind === "relation" && !c.multi);

/**
 * What a board can be grouped by: the state first, then select columns (what a board is
 * usually for), then text, checkbox and single-relation columns.
 */
export function groupable(columns: ViewColumn[], hasStates: boolean): { key: Key; name: string }[] {
  const out: { key: Key; name: string }[] = hasStates ? [{ key: "state", name: "State" }] : [];
  const fit = columns.filter((c) => !c.primary && groups(c));
  for (const c of [...fit.filter((c) => c.kind === "choice"), ...fit.filter((c) => c.kind !== "choice")]) out.push({ key: c.id, name: c.name });
  return out;
}

export const defaultGroup = (columns: ViewColumn[], hasStates: boolean): Key | null => groupable(columns, hasStates)[0]?.key ?? null;
export const dateColumns = (columns: ViewColumn[]) => columns.filter((c) => c.kind === "date" || c.kind === "timestamp");
export const numberColumns = (columns: ViewColumn[]) => columns.filter((c) => c.kind === "integer" || c.kind === "numeric");

/** What a chart can be drawn by. */
export function chartKeys(columns: ViewColumn[], hasStates: boolean): { key: Key; name: string }[] {
  const out: { key: Key; name: string }[] = hasStates ? [{ key: "state", name: "State" }] : [];
  // One value per row on an axis: no rich text, no files, no relation with several targets.
  for (const c of columns) if (c.kind !== "richtext" && c.kind !== "file" && !c.file && !c.multi) out.push({ key: c.id, name: c.name });
  out.push({ key: "created_by", name: "Created by" }, { key: "created_at", name: "Created on" });
  return out;
}

/** Fills in what a renderer needs and the stored configuration does not (validly) say. */
export function complete(renderer: string, config: Config, columns: ViewColumn[], hasStates: boolean): Config {
  if (renderer === "board") {
    const ok = groupable(columns, hasStates).some((g) => g.key === config.group_by);
    if (!ok) config.group_by = defaultGroup(columns, hasStates);
  }
  if (renderer === "calendar") {
    const dates = dateColumns(columns);
    if (!dates.some((c) => c.id === config.date)) config.date = dates[0]?.id ?? null;
  }
  if (renderer === "chart") {
    const keys = chartKeys(columns, hasStates);
    const numbers = numberColumns(columns);
    const c = config.chart ?? { type: "bar" };
    if (!CHART_TYPES.some((t) => t[0] === c.type)) c.type = "bar";
    if (c.type !== "number" && !keys.some((k) => k.key === c.x)) c.x = keys[0]?.key ?? null;
    if (!c.y || !AGGREGATES.some((a) => a[0] === c.y!.agg)) c.y = { agg: "count" };
    if (c.y.agg !== "count" && !numbers.some((n) => n.id === c.y!.column)) {
      const first = numbers[0];
      c.y = first ? { agg: c.y.agg, column: first.id } : { agg: "count" };
    }
    if (c.series != null && !keys.some((k) => k.key === c.series)) c.series = null;
    config.chart = c;
  }
  return config;
}

/** A settings control (`data-set`) was changed to `value`. */
export function applyControl(config: Config, control: string, value: string): Config {
  const c = config.chart;
  switch (control) {
    case "group_by":
      config.group_by = parseKey(value);
      break;
    case "sort": {
      const [id, dir] = value.split(":");
      config.sorts = value ? [{ column: Number(id), dir }] : [];
      break;
    }
    case "date":
      config.date = Number(value);
      break;
    case "type":
      if (c) c.type = value;
      break;
    case "x":
      if (c) {
        c.x = parseKey(value);
        if (c.series === c.x) c.series = null;
      }
      break;
    case "agg":
      if (c) c.y = { agg: value, column: c.y?.column ?? null };
      break;
    case "y":
      if (c) c.y = { agg: c.y?.agg ?? "sum", column: Number(value) };
      break;
    case "series":
      if (c) c.series = parseKey(value);
      break;
  }
  return config;
}

/** The specification a board, calendar or chart is saved with. */
export function viewSpec(renderer: string, config: Config, filters: Filter[], fallbackGroup: Key | null): Config {
  const out: Config = {};
  if (filters.length) out.filters = filtersToConfig(filters);
  if (config.sorts?.length) out.sorts = config.sorts;
  if (renderer === "board") out.group_by = config.group_by ?? fallbackGroup;
  if (renderer === "calendar" && config.date != null) out.date = config.date;
  if (renderer === "chart" && config.chart) out.chart = config.chart;
  return out;
}

export interface GridLayout {
  /** Field names in the order the user arranged them. */
  order: string[];
  /** Field names of hidden columns. */
  hidden: string[];
}

/** The specification a grid is saved with: filters, sorting, and the visible columns in order. */
export function gridSpec(filters: Filter[], sorts: { col: number | string; dir: string }[], layout: GridLayout, columns: ViewColumn[]): Config {
  const config: Config = {};
  if (filters.length) config.filters = filtersToConfig(filters);
  if (sorts.length) config.sorts = sorts.map((x) => ({ column: x.col as Key, dir: x.dir }));
  if (layout.hidden.length && columns.length) {
    const place = (c: ViewColumn) => {
      const i = layout.order.indexOf(field(c));
      return i === -1 ? Number.MAX_SAFE_INTEGER : i;
    };
    const visible = columns.filter((c) => !layout.hidden.includes(field(c)));
    visible.sort((a, b) => {
      // The primary column is always first.
      if (!!a.primary !== !!b.primary) return a.primary ? -1 : 1;
      const pa = place(a);
      const pb = place(b);
      return pa === pb ? a.id - b.id : pa - pb;
    });
    config.columns = visible.map((c) => c.id);
  }
  return config;
}

/** What "changed since saved" compares: the specification as text. */
export const snapshot = (config: unknown): string => JSON.stringify(config ?? {});

/** The saved state of a view and its working state, as the view bar tracks them. */
export interface Tracked {
  baseline: string;
  working: unknown;
  renderer: string;
}

/** A view said what its working state is; the first word is the saved state. */
export function track(prev: Tracked | undefined, config: unknown, initial: boolean, renderer: string): Tracked {
  if (initial || !prev) return { baseline: snapshot(config), working: config, renderer };
  return { ...prev, working: config };
}

/** The working state differs from the saved one: "Save" is offered. */
export const changedSinceSaved = (t: Tracked): boolean => snapshot(t.working) !== t.baseline;

/** The working state was saved. */
export const saved = (t: Tracked): Tracked => ({ ...t, baseline: snapshot(t.working) });
