// The view island: a board, a calendar or a chart over a row source (the rows of a table
// or the tickets of a space). It asks the server with the working specification, renders
// what comes back, and tells the view bar when the working state changed. The grid is the
// table island; it speaks the same configuration.

import type Sortable from "sortablejs";
import type { Chart as ChartJs } from "chart.js";
import type { Island } from "./app";
import { onLive, onResync, onStreamOpen, type LiveEvent } from "./live";
import { filterChip, filtersFromConfig, filtersToConfig, openFilterPopover, stateColumn, type Filter, type FilterColumn } from "./filter";
import { formatDate, formatTimestamp, type RelationValue } from "./relation";
import { HttpError, colorIndex, escapeHtml, iconMarkup, initials, plural, request, toastError } from "./ui";

import iFilter from "./icons/list-filter.svg";
import iAlert from "./icons/circle-alert.svg";
import iEyeOff from "./icons/eye-off.svg";
import iPlus from "./icons/plus.svg";
import iSearch from "./icons/search.svg";
import iTicket from "./icons/ticket.svg";
import iTable from "./icons/table-2.svg";
import iCalendar from "./icons/calendar.svg";
import iCalendarDays from "./icons/calendar-days.svg";
import iChart from "./icons/chart-column.svg";
import iLeft from "./icons/chevron-left.svg";
import iRight from "./icons/chevron-right.svg";
import iLow from "./icons/signal-low.svg";
import iMedium from "./icons/signal-medium.svg";
import iHigh from "./icons/signal-high.svg";

const INCOMPLETE = "May be incomplete: parts of this are not visible to you";
const SERIES = 8;

interface Column {
  id: number;
  name: string;
  kind: string;
  file: boolean;
  people?: boolean;
  choices?: string[];
  primary: boolean;
}

interface Schema {
  id: string;
  name: string;
  columns: Column[];
  primary: number | null;
  rights: number;
  tickets?: boolean;
  states?: { name: string; category: string }[];
}

interface RowData {
  id: string;
  cells: Record<string, unknown>;
  relations: Record<string, RelationValue | null>;
  meta?: { state?: string | null; category?: string | null; number?: number | null; to?: string[] };
}

interface Group {
  key: string | null;
  label: string;
  category: string | null;
}

type Key = number | "state" | "created_at" | "created_by";

interface Config {
  filters?: Record<string, unknown>[];
  sorts?: { column: Key; dir?: string }[];
  columns?: number[];
  group_by?: Key | null;
  date?: number | null;
  chart?: { type: string; x?: Key | null; y?: { agg: string; column?: number | null }; series?: Key | null } | null;
}

const CHART_TYPES: [string, string][] = [["bar", "Bars"], ["line", "Line"], ["pie", "Pie"], ["number", "Number"]];
const AGGREGATES: [string, string][] = [["count", "Count"], ["sum", "Sum"], ["avg", "Average"], ["min", "Minimum"], ["max", "Maximum"]];

const pad = (n: number) => String(n).padStart(2, "0");
const ymd = (d: Date) => `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())}`;
const number = new Intl.NumberFormat(undefined, { maximumFractionDigits: 2 });

function option(value: string, label: string, selected: boolean): string {
  return `<option value="${escapeHtml(value)}" ${selected ? "selected" : ""}>${escapeHtml(label)}</option>`;
}

function empty(icon: string, title: string, text: string, action = ""): string {
  return `<div class="empty empty--compact"><div class="empty__icon">${iconMarkup(icon)}</div>
    <div class="empty__title">${escapeHtml(title)}</div><div class="empty__text">${escapeHtml(text)}</div>
    ${action ? `<div class="empty__action">${action}</div>` : ""}</div>`;
}

export function mountView(host: HTMLElement): Island {
  const source = host.dataset.source!;
  const renderer = host.dataset.renderer!;
  // Embedded in a document: nothing can be changed here.
  const readonly = host.hasAttribute("data-readonly");
  let config: Config = {};
  try {
    config = JSON.parse(host.dataset.config || "{}") ?? {};
  } catch {
    config = {};
  }
  let filters: Filter[] = filtersFromConfig(config.filters);
  let schema: Schema | null = null;
  let destroyed = false;
  let announced = false;
  let dragging = false;
  // The pointer is down on the view: a drag may be about to start, so nothing is redrawn.
  let pressing = false;
  let saving = 0;
  let sortables: Sortable[] = [];
  let chart: ChartJs | null = null;
  let seq = 0;
  /** What the body was last drawn from. */
  let shown = "";
  // The month a calendar shows: its first day, in UTC.
  const now = new Date();
  let month = new Date(Date.UTC(now.getFullYear(), now.getMonth(), 1));

  const toolbar = document.createElement("div");
  toolbar.className = "view-toolbar";
  const body = document.createElement("div");
  body.className = "view-body";
  const footer = document.createElement("div");
  footer.className = "view-footer";

  const canWrite = () => !readonly && !!schema && (schema.rights & 4) !== 0;
  const noun = () => (schema?.tickets ? "ticket" : "row");
  const col = (id: unknown) => schema?.columns.find((c) => c.id === id);
  const filterColumns = (): FilterColumn[] => [...(schema?.columns ?? []), ...stateColumn(schema?.states)];
  const hasStates = () => !!schema?.states?.length;

  function workingConfig(): Config {
    const out: Config = {};
    if (filters.length) out.filters = filtersToConfig(filters);
    if (config.sorts?.length) out.sorts = config.sorts;
    if (renderer === "board") out.group_by = config.group_by ?? defaultGroup();
    if (renderer === "calendar" && config.date != null) out.date = config.date;
    if (renderer === "chart" && config.chart) out.chart = config.chart;
    return out;
  }

  function announce() {
    if (readonly) return;
    host.dispatchEvent(new CustomEvent("viewstate", { bubbles: true, detail: { config: workingConfig(), initial: !announced, renderer } }));
    announced = true;
  }

  // --- Defaults that depend on the catalog --------------------------------------------
  function groupable(): { key: Key; name: string }[] {
    const out: { key: Key; name: string }[] = hasStates() ? [{ key: "state", name: "State" }] : [];
    for (const c of schema?.columns ?? []) {
      if (!c.file && !c.primary && (c.kind === "text" || c.kind === "boolean" || c.kind === "relation")) out.push({ key: c.id, name: c.name });
    }
    return out;
  }
  function defaultGroup(): Key | null {
    return groupable()[0]?.key ?? null;
  }
  const dateColumns = () => (schema?.columns ?? []).filter((c) => c.kind === "date" || c.kind === "timestamp");
  const numberColumns = () => (schema?.columns ?? []).filter((c) => c.kind === "integer" || c.kind === "numeric");
  function chartKeys(): { key: Key; name: string }[] {
    const out: { key: Key; name: string }[] = hasStates() ? [{ key: "state", name: "State" }] : [];
    for (const c of schema?.columns ?? []) if (c.kind !== "richtext" && !c.file) out.push({ key: c.id, name: c.name });
    out.push({ key: "created_by", name: "Created by" }, { key: "created_at", name: "Created on" });
    return out;
  }

  /** Fills in what a renderer needs and the stored configuration does not say. */
  function complete() {
    if (renderer === "board") {
      const ok = groupable().some((g) => g.key === config.group_by);
      if (!ok) config.group_by = defaultGroup();
    }
    if (renderer === "calendar") {
      if (!dateColumns().some((c) => c.id === config.date)) config.date = dateColumns()[0]?.id ?? null;
    }
    if (renderer === "chart") {
      const keys = chartKeys();
      const c = config.chart ?? { type: "bar" };
      if (!CHART_TYPES.some((t) => t[0] === c.type)) c.type = "bar";
      if (c.type !== "number" && !keys.some((k) => k.key === c.x)) c.x = keys[0]?.key ?? null;
      if (!c.y || !AGGREGATES.some((a) => a[0] === c.y!.agg)) c.y = { agg: "count" };
      if (c.y.agg !== "count" && !numberColumns().some((n) => n.id === c.y!.column)) {
        const first = numberColumns()[0];
        c.y = first ? { agg: c.y.agg, column: first.id } : { agg: "count" };
      }
      if (c.series != null && !keys.some((k) => k.key === c.series)) c.series = null;
      config.chart = c;
    }
    filters = filters.filter((f) => filterColumns().some((c) => c.id === f.col));
  }

  // --- Toolbar ---------------------------------------------------------------------------
  const parseKey = (v: string): Key | null => (v === "" ? null : /^\d+$/.test(v) ? Number(v) : (v as Key));

  function settings(): string {
    if (readonly) return "";
    if (renderer === "board") {
      const sort = config.sorts?.[0];
      const sortable = (schema?.columns ?? []).filter((c) => c.kind !== "richtext" && !c.file);
      return `
        <label class="view-setting"><span class="view-setting__label">Group by</span>
          <select class="select select--sm" data-set="group_by" aria-label="Group by">
            ${groupable().map((g) => option(String(g.key), g.name, g.key === config.group_by)).join("")}
          </select></label>
        <label class="view-setting"><span class="view-setting__label">Sort</span>
          <select class="select select--sm" data-set="sort" aria-label="Sort by">
            ${option("", "Oldest first", !sort)}
            ${sortable
              .map(
                (c) =>
                  option(`${c.id}:asc`, `${c.name} ↑`, sort?.column === c.id && sort.dir !== "desc") +
                  option(`${c.id}:desc`, `${c.name} ↓`, sort?.column === c.id && sort.dir === "desc"),
              )
              .join("")}
          </select></label>`;
    }
    if (renderer === "calendar") {
      const dates = dateColumns();
      if (!dates.length) return "";
      return `<label class="view-setting"><span class="view-setting__label">Date</span>
        <select class="select select--sm" data-set="date" aria-label="Date column">
          ${dates.map((c) => option(String(c.id), c.name, c.id === config.date)).join("")}
        </select></label>`;
    }
    const c = config.chart!;
    const keys = chartKeys();
    const numbers = numberColumns();
    return `
      <label class="view-setting"><span class="view-setting__label">Show as</span>
        <select class="select select--sm" data-set="type" aria-label="Chart type">
          ${CHART_TYPES.map(([v, l]) => option(v, l, v === c.type)).join("")}
        </select></label>
      ${
        c.type === "number"
          ? ""
          : `<label class="view-setting"><span class="view-setting__label">By</span>
        <select class="select select--sm" data-set="x" aria-label="Group by">
          ${keys.map((k) => option(String(k.key), k.name, k.key === c.x)).join("")}
        </select></label>`
      }
      <label class="view-setting"><span class="view-setting__label">Value</span>
        <select class="select select--sm" data-set="agg" aria-label="Value">
          ${AGGREGATES.filter(([v]) => v === "count" || numbers.length)
            .map(([v, l]) => option(v, l, v === c.y?.agg))
            .join("")}
        </select>
        ${
          c.y?.agg !== "count"
            ? `<span class="view-setting__label">of</span><select class="select select--sm" data-set="y" aria-label="Number column">
          ${numbers.map((n) => option(String(n.id), n.name, n.id === c.y?.column)).join("")}
        </select>`
            : ""
        }</label>
      ${
        c.type === "bar" || c.type === "line"
          ? `<label class="view-setting"><span class="view-setting__label">Split by</span>
        <select class="select select--sm" data-set="series" aria-label="Split by">
          ${option("", "Nothing", c.series == null)}
          ${keys.filter((k) => k.key !== c.x).map((k) => option(String(k.key), k.name, k.key === c.series)).join("")}
        </select></label>`
          : ""
      }`;
  }

  function renderToolbar() {
    const cols = filterColumns();
    toolbar.innerHTML = `
      ${
        readonly
          ? ""
          : `<button type="button" class="btn btn--subtle btn--sm" data-act="filter" aria-haspopup="dialog">
        ${iconMarkup(iFilter)}<span>Filter</span>${filters.length ? `<span class="count">${filters.length}</span>` : ""}</button>`
      }
      ${settings()}
      <span class="view-toolbar__spacer"></span>
      ${
        renderer === "calendar"
          ? `<div class="calendar-nav">
          <button type="button" class="icon-btn icon-btn--sm" data-act="prev" aria-label="Previous month">${iconMarkup(iLeft)}</button>
          <span class="calendar-nav__month" aria-live="polite">${escapeHtml(month.toLocaleDateString(undefined, { month: "long", year: "numeric", timeZone: "UTC" }))}</span>
          <button type="button" class="icon-btn icon-btn--sm" data-act="next" aria-label="Next month">${iconMarkup(iRight)}</button>
          <button type="button" class="btn btn--subtle btn--sm" data-act="today">Today</button></div>`
          : ""
      }
      <div class="grid-filters">${filters.map((f, i) => filterChip(f, i, cols, !readonly)).join("")}</div>`;
  }

  function renderFooter(total: number | null, incomplete: boolean, note = "") {
    footer.innerHTML = `
      ${total == null ? "" : `<span class="grid-count">${plural(total, noun())}</span>`}
      ${note ? `<span class="faint">${escapeHtml(note)}</span>` : ""}
      ${incomplete ? `<span class="chip chip--warning" data-incomplete title="${INCOMPLETE}">${iconMarkup(iEyeOff)}May be incomplete</span>` : ""}`;
  }

  function renderError(message: string) {
    stop();
    shown = "";
    body.innerHTML = `<div class="empty" role="alert"><div class="empty__icon">${iconMarkup(iAlert)}</div>
      <div class="empty__title">This view could not be loaded</div><div class="empty__text">${escapeHtml(message)}</div>
      <div class="empty__action"><button type="button" class="btn btn--secondary" data-act="retry">Try again</button></div></div>`;
    footer.innerHTML = "";
  }

  // --- Cards ---------------------------------------------------------------------------
  const rowUrl = (id: string) => (schema?.tickets ? `/k/${id}` : `/t/${source}/r/${id}`);
  const titleOf = (r: RowData) => {
    const t = schema?.primary != null ? r.cells[schema.primary] : null;
    return typeof t === "string" && t.trim() ? t : "Untitled";
  };

  function cellText(c: Column, r: RowData): string {
    if (c.kind === "relation") {
      const v = r.relations[c.id];
      return v ? (v.access === false ? "No access" : v.title || "Untitled") : "";
    }
    const v = r.cells[c.id];
    if (v == null || v === "") return "";
    if (c.kind === "boolean") return v ? "Yes" : "";
    if (c.kind === "date") return formatDate(String(v));
    if (c.kind === "timestamp") return formatTimestamp(String(v));
    if (c.kind === "integer" || c.kind === "numeric") return number.format(Number(v));
    return String(v).split("\n")[0];
  }

  function ticketMeta(r: RowData): string {
    const cols = schema!.columns;
    const priority = cols.find((c) => c.name === "Priority" && c.choices?.length);
    const due = cols.find((c) => c.name === "Due" && c.kind === "date");
    const assignee = cols.find((c) => c.people);
    const p = priority ? String(r.cells[priority.id] ?? "") : "";
    const d = due ? (r.cells[due.id] as string | null) : null;
    const a = assignee ? r.relations[assignee.id] : null;
    const icon = p === "urgent" ? iAlert : p === "high" ? iHigh : p === "low" ? iLow : iMedium;
    const late = !!d && d < ymd(new Date()) && r.meta?.category !== "done";
    const day = d ? new Date(d + "T00:00:00Z").toLocaleDateString(undefined, { month: "short", day: "numeric", timeZone: "UTC" }) : "";
    return `<span class="ticket-card__meta">
      ${p ? `<span class="priority priority--${escapeHtml(p)}" title="Priority: ${escapeHtml(p)}">${iconMarkup(icon, "icon icon--sm")}<span class="sr-only">Priority ${escapeHtml(p)}</span></span>` : ""}
      ${d ? `<span class="due${late ? " due--late" : ""}" title="Due ${escapeHtml(d)}${late ? " (overdue)" : ""}">${iconMarkup(iCalendar, "icon icon--sm")}${escapeHtml(day)}</span>` : ""}
      <span class="ticket-card__spacer"></span>
      ${a && a.access !== false ? `<span class="avatar avatar--sm" data-color="${colorIndex(a.id)}" title="${escapeHtml(a.title || "")}" aria-hidden="true">${escapeHtml(initials(a.title || "?"))}</span>` : ""}
    </span>`;
  }

  function rowMeta(r: RowData, skip: Key | null | undefined): string {
    const lines: string[] = [];
    for (const c of schema!.columns) {
      if (c.primary || c.kind === "richtext" || c.file || c.id === skip) continue;
      const text = cellText(c, r);
      if (text) lines.push(`<span class="ticket-card__field"><span class="faint">${escapeHtml(c.name)}</span> ${escapeHtml(text)}</span>`);
      if (lines.length === 3) break;
    }
    return lines.length ? `<span class="ticket-card__fields">${lines.join("")}</span>` : "";
  }

  function card(r: RowData, skip?: Key | null): string {
    const state = r.meta?.state ?? "";
    return `<a class="ticket-card" href="${rowUrl(r.id)}" data-ticket="${r.id}" data-panel="${rowUrl(r.id)}?panel=1"
        ${state ? `data-state="${escapeHtml(state)}"` : ""}>
      ${schema!.tickets ? `<span class="ticket-card__top"><span class="ticket-card__number">T-${escapeHtml(String(r.meta?.number ?? ""))}</span></span>` : ""}
      <span class="ticket-card__title">${escapeHtml(titleOf(r))}</span>
      ${schema!.tickets ? ticketMeta(r) : rowMeta(r, skip)}
    </a>`;
  }

  function nothing(filtered: boolean): string {
    if (filtered) return empty(iSearch, `No matching ${noun()}s`, "Try removing a filter.");
    const tickets = !!schema?.tickets;
    return empty(
      tickets ? iTicket : iTable,
      `No ${noun()}s yet`,
      tickets ? (canWrite() ? "Create the first ticket of this space." : "Nothing has been filed here yet.") : canWrite() ? "Add rows in the grid to see them here." : "Nothing has been added to this table yet.",
      tickets && canWrite() ? `<button type="button" class="btn btn--primary" data-new-ticket="${source}">${iconMarkup(iPlus)}New ticket</button>` : "",
    );
  }

  // --- Board -----------------------------------------------------------------------------
  /** Per card: the groups it may be dragged to; null when any group will do. */
  const moves = new Map<string, string[] | null>();

  function groupKey(r: RowData, by: Key): string | null {
    if (by === "state") return r.meta?.state ?? null;
    const c = col(by);
    if (!c) return null;
    if (c.kind === "relation") return r.relations[c.id]?.id ?? null;
    if (c.kind === "boolean") return r.cells[c.id] ? "true" : "false";
    const v = r.cells[c.id];
    return v == null || v === "" ? null : String(v);
  }

  function renderBoard(data: { group_by: Key; groups: Group[]; rows: RowData[]; total: number }) {
    const by = data.group_by;
    const editable = canWrite();
    moves.clear();
    if (!data.rows.length) {
      body.innerHTML = `<div class="board" id="board" data-board="${source}">${nothing(filters.length > 0)}</div>`;
      return;
    }
    const known = new Set(data.groups.map((g) => g.key));
    const rest = data.rows.filter((r) => !known.has(groupKey(r, by)));
    for (const r of data.rows) moves.set(r.id, by === "state" ? (r.meta?.to ?? []) : null);
    const column = (g: Group, rows: RowData[], other = false) => `
      <section class="board-col${other ? " board-col--other" : ""}" ${other ? "" : `data-group="${escapeHtml(g.key ?? "")}"`}
          ${by === "state" && !other ? `data-state="${escapeHtml(g.key ?? "")}"` : ""} ${g.key == null && !other ? "data-nogroup" : ""}
          aria-label="${escapeHtml(g.label)}, ${plural(rows.length, noun())}">
        <header class="board-col__head">
          ${by === "state" || other ? `<span class="badge badge--${escapeHtml(g.category ?? "open")}">${escapeHtml(g.label)}</span>` : `<span class="board-col__name truncate">${escapeHtml(g.label)}</span>`}
          <span class="board-col__count" data-count>${rows.length}</span>
        </header>
        <div class="board-col__cards" ${other ? "" : "data-cards"}>${rows.map((r) => card(r, by)).join("")}</div>
      </section>`;
    const scroll = body.querySelector<HTMLElement>(".board__cols")?.scrollLeft ?? 0;
    body.innerHTML = `<div class="board" id="board" data-board="${source}" data-editable="${editable}">
      <div class="board__cols">
        ${data.groups.map((g) => column(g, data.rows.filter((r) => groupKey(r, by) === g.key))).join("")}
        ${rest.length ? column({ key: null, label: "Other", category: "open" }, rest, true) : ""}
      </div></div>`;
    const cols = body.querySelector<HTMLElement>(".board__cols");
    if (cols) cols.scrollLeft = scroll;
    for (const el of body.querySelectorAll<HTMLElement>(".ticket-card")) {
      const to = moves.get(el.dataset.ticket!);
      // What the board offers; the server decides.
      el.dataset.to = to == null ? "*" : to.join("|");
    }
    if (editable) void mountBoardDrag(by);
  }

  function counts() {
    for (const c of body.querySelectorAll<HTMLElement>(".board-col")) {
      const el = c.querySelector<HTMLElement>("[data-count]");
      if (el) el.textContent = String(c.querySelectorAll(".ticket-card").length);
    }
  }

  const allowed = (cardEl: HTMLElement, colEl: HTMLElement | null): boolean => {
    if (!colEl || !colEl.querySelector("[data-cards]")) return false;
    const to = cardEl.dataset.to ?? "";
    return to === "*" || to.split("|").filter(Boolean).includes(colEl.dataset.group ?? "");
  };

  async function mountBoardDrag(by: Key) {
    const { default: SortableJs } = await import("sortablejs");
    const board = body.querySelector<HTMLElement>(".board");
    if (destroyed || !board || sortables.length) return;
    const c = by === "state" ? null : col(by);
    for (const cards of board.querySelectorAll<HTMLElement>("[data-cards]")) {
      sortables.push(
        SortableJs.create(cards, {
          group: `board-${source}`,
          animation: 120,
          sort: false,
          draggable: ".ticket-card",
          ghostClass: "is-ghost",
          chosenClass: "is-chosen",
          dragClass: "is-dragging",
          // A card that cannot move anywhere stays put.
          filter: (_ev, target) => !(target as HTMLElement | null)?.closest<HTMLElement>(".ticket-card")?.dataset.to,
          preventOnFilter: false,
          onStart: (ev) => {
            dragging = true;
            const item = ev.item as HTMLElement;
            const home = item.closest<HTMLElement>(".board-col");
            board.classList.add("is-dragging");
            for (const colEl of board.querySelectorAll<HTMLElement>(".board-col")) colEl.classList.toggle("is-refused", colEl !== home && !allowed(item, colEl));
          },
          onMove: (ev) => !(ev.to.closest(".board-col") as HTMLElement | null)?.classList.contains("is-refused"),
          onEnd: async (ev) => {
            dragging = false;
            board.classList.remove("is-dragging");
            for (const colEl of board.querySelectorAll<HTMLElement>(".board-col")) colEl.classList.remove("is-refused");
            const item = ev.item as HTMLElement;
            const from = ev.from as HTMLElement;
            const home = from.closest<HTMLElement>(".board-col");
            const target = ev.to.closest<HTMLElement>(".board-col");
            const back = () => {
              from.insertBefore(item, from.children[ev.oldIndex ?? 0] ?? null);
              counts();
            };
            // The card goes where it was let go, not where it last fitted on the way there.
            const oe = (ev as unknown as { originalEvent?: MouseEvent | TouchEvent }).originalEvent;
            const point = oe && "changedTouches" in oe ? oe.changedTouches[0] : (oe as MouseEvent | undefined);
            const under = point ? (document.elementFromPoint(point.clientX, point.clientY)?.closest(".board-col") as HTMLElement | null) : null;
            if (under && under !== target) {
              if (ev.to !== from) back();
              if (under !== home && by === "state" && under.dataset.state) {
                toastError(new HttpError(422, `A ${noun()} cannot go from “${item.dataset.state}” to “${under.dataset.state}” here`));
              }
              return;
            }
            if (ev.to === from || !target) return;
            counts();
            const key = target.hasAttribute("data-nogroup") ? null : (target.dataset.group ?? null);
            item.classList.add("is-saving");
            saving++;
            try {
              if (by === "state") {
                await request("POST", `/ui/nodes/${item.dataset.ticket}/state`, { state: key ?? "" });
                item.dataset.state = key ?? "";
              } else if (c) {
                const value = c.kind === "boolean" ? key === "true" : key;
                await request("PATCH", `/api/tables/${source}/rows/${item.dataset.ticket}`, { [c.id]: value }, true);
              }
            } catch (e) {
              // Refused: the card snaps back and the reason is shown.
              back();
              toastError(e);
            } finally {
              // The cards were moved by hand: draw from the server's answer again.
              shown = "";
              saving--;
              item.classList.remove("is-saving");
              refresh();
            }
          },
        }),
      );
    }
  }

  // --- Calendar --------------------------------------------------------------------------
  function range(): { from: Date; to: Date } {
    const from = new Date(month);
    from.setUTCDate(1 - ((from.getUTCDay() + 6) % 7));
    const last = new Date(Date.UTC(month.getUTCFullYear(), month.getUTCMonth() + 1, 0));
    const to = new Date(last);
    to.setUTCDate(last.getUTCDate() + ((7 - last.getUTCDay()) % 7));
    return { from, to };
  }

  const dayOf = (c: Column, r: RowData): string | null => {
    const v = r.cells[c.id];
    if (typeof v !== "string" || !v) return null;
    if (c.kind === "date") return v.slice(0, 10);
    const d = new Date(v);
    return Number.isNaN(d.getTime()) ? null : d.toISOString().slice(0, 10);
  };

  function renderCalendar(data: { rows: RowData[]; total: number }) {
    const c = col(config.date);
    if (!c) {
      body.innerHTML = empty(iCalendarDays, "No date to place things by", `A calendar needs a date column, and this ${schema?.tickets ? "space's tickets have" : "table has"} none.`);
      return;
    }
    const { from, to } = range();
    const today = ymd(new Date(Date.UTC(now.getFullYear(), now.getMonth(), now.getDate())));
    const byDay = new Map<string, RowData[]>();
    for (const r of data.rows) {
      const d = dayOf(c, r);
      if (d) byDay.set(d, [...(byDay.get(d) ?? []), r]);
    }
    const names = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let cells = "";
    for (const d = new Date(from); d <= to; d.setUTCDate(d.getUTCDate() + 1)) {
      const key = ymd(d);
      const out = d.getUTCMonth() !== month.getUTCMonth();
      const items = byDay.get(key) ?? [];
      const label = d.toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long", timeZone: "UTC" });
      cells += `<div class="calendar-day${out ? " calendar-day--out" : ""}${key === today ? " calendar-day--today" : ""}" data-day="${key}" role="gridcell" aria-label="${escapeHtml(label)}, ${plural(items.length, noun())}">
        <span class="calendar-day__number">${d.getUTCDate()}</span>
        <div class="calendar-day__items" data-items>${items
          .map(
            (r) => `<a class="calendar-item" href="${rowUrl(r.id)}" data-ticket="${r.id}" data-panel="${rowUrl(r.id)}?panel=1" data-to="*" title="${escapeHtml(titleOf(r))}">
              ${schema!.tickets ? `<span class="calendar-item__number">T-${escapeHtml(String(r.meta?.number ?? ""))}</span>` : ""}
              <span class="truncate">${escapeHtml(titleOf(r))}</span></a>`,
          )
          .join("")}</div>
      </div>`;
    }
    body.innerHTML = `<div class="calendar" data-calendar role="grid" aria-label="${escapeHtml(month.toLocaleDateString(undefined, { month: "long", year: "numeric", timeZone: "UTC" }))}" data-editable="${canWrite()}">
      <div class="calendar__head" role="row">${names.map((n) => `<span role="columnheader">${n}</span>`).join("")}</div>
      <div class="calendar__grid">${cells}</div></div>`;
    if (canWrite()) void mountCalendarDrag(c, data.rows);
  }

  async function mountCalendarDrag(c: Column, rows: RowData[]) {
    const { default: SortableJs } = await import("sortablejs");
    const cal = body.querySelector<HTMLElement>(".calendar");
    if (destroyed || !cal || sortables.length) return;
    for (const items of cal.querySelectorAll<HTMLElement>("[data-items]")) {
      sortables.push(
        SortableJs.create(items, {
          group: `calendar-${source}`,
          animation: 120,
          sort: false,
          draggable: ".calendar-item",
          ghostClass: "is-ghost",
          dragClass: "is-dragging",
          onStart: () => {
            dragging = true;
          },
          onEnd: async (ev) => {
            dragging = false;
            const item = ev.item as HTMLElement;
            const from = ev.from as HTMLElement;
            const day = (ev.to.closest(".calendar-day") as HTMLElement | null)?.dataset.day;
            if (ev.to === from || !day) return;
            const row = rows.find((r) => r.id === item.dataset.ticket);
            const old = row ? String(row.cells[c.id] ?? "") : "";
            // A date and time keeps its time of day.
            const value = c.kind === "timestamp" && old.length > 10 ? day + new Date(old).toISOString().slice(10) : c.kind === "timestamp" ? `${day}T09:00:00Z` : day;
            item.classList.add("is-saving");
            saving++;
            try {
              await request("PATCH", `/api/tables/${source}/rows/${item.dataset.ticket}`, { [c.id]: value }, true);
            } catch (e) {
              from.insertBefore(item, from.children[ev.oldIndex ?? 0] ?? null);
              toastError(e);
            } finally {
              shown = "";
              saving--;
              item.classList.remove("is-saving");
              refresh();
            }
          },
        }),
      );
    }
  }

  // --- Chart -----------------------------------------------------------------------------
  interface ChartData {
    type: string;
    labels: string[];
    series: { name: string; data: (number | null)[] }[];
    y: string;
    value?: number | null;
    rows?: number;
  }
  let lastChart: ChartData | null = null;

  const token = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();

  async function renderChart(data: ChartData) {
    lastChart = data;
    chart?.destroy();
    chart = null;
    if (data.type === "number") {
      body.innerHTML = `<div class="number-tile" data-number>
        <div class="number-tile__value" data-value>${data.value == null ? "–" : escapeHtml(number.format(data.value))}</div>
        <div class="number-tile__label">${escapeHtml(data.y)}</div>
        <div class="number-tile__note faint">across ${plural(data.rows ?? 0, noun())}</div></div>`;
      return;
    }
    if (!data.labels.length) {
      body.innerHTML = filters.length ? empty(iSearch, `No matching ${noun()}s`, "Try removing a filter.") : empty(iChart, "Nothing to chart yet", `There are no ${noun()}s to count here.`);
      return;
    }
    // Eight hues in a fixed order; what does not fit is said, not given a made-up colour.
    const pie = data.type === "pie";
    const many = pie ? data.labels.length : data.series.length;
    const shown = Math.min(many, SERIES);
    const series = pie ? data.series.slice(0, 1) : data.series.slice(0, SERIES);
    const labels = pie ? data.labels.slice(0, SERIES) : data.labels;
    const table = `<table class="chart-table" data-chart-table>
      <thead><tr><th scope="col">${escapeHtml(chartKeys().find((k) => k.key === config.chart?.x)?.name ?? "")}</th>${data.series.map((s) => `<th scope="col" class="num">${escapeHtml(s.name)}</th>`).join("")}</tr></thead>
      <tbody>${data.labels
        .map((l, i) => `<tr><th scope="row">${escapeHtml(l)}</th>${data.series.map((s) => `<td class="num" data-value>${s.data[i] == null ? "–" : escapeHtml(number.format(s.data[i]!))}</td>`).join("")}</tr>`)
        .join("")}</tbody></table>`;
    body.innerHTML = `<div class="chart" data-chart="${escapeHtml(data.type)}">
        <div class="chart__plot"><canvas role="img" aria-label="${escapeHtml(`${data.y} by ${chartKeys().find((k) => k.key === config.chart?.x)?.name ?? ""}`)}"></canvas></div>
        ${many > shown ? `<p class="chart__note faint">Showing the first ${shown} of ${many} ${pie ? "slices" : "series"}; the table below has all of them.</p>` : ""}
      </div>
      <details class="chart-data" open><summary>Data</summary>${table}</details>`;
    const { Chart, BarController, BarElement, LineController, LineElement, PointElement, PieController, ArcElement, CategoryScale, LinearScale, Tooltip, Legend } = await import("chart.js");
    const canvas = body.querySelector("canvas");
    if (destroyed || !canvas || lastChart !== data) return;
    Chart.register(BarController, BarElement, LineController, LineElement, PointElement, PieController, ArcElement, CategoryScale, LinearScale, Tooltip, Legend);
    const palette = Array.from({ length: SERIES }, (_, i) => token(`--series-${i + 1}`));
    const text = token("--text-muted");
    const grid = token("--border");
    const surface = token("--bg");
    Chart.defaults.font.family = getComputedStyle(document.body).fontFamily;
    Chart.defaults.color = text;
    const legend = pie || series.length > 1;
    chart = new Chart(canvas, {
      type: data.type as "bar" | "line" | "pie",
      data: {
        labels,
        datasets: series.map((s, i) => ({
          label: s.name,
          data: (pie ? s.data.slice(0, SERIES) : s.data) as number[],
          backgroundColor: pie ? palette : palette[i],
          borderColor: pie ? surface : palette[i],
          borderWidth: data.type === "bar" ? 0 : 2,
          borderRadius: 4,
          maxBarThickness: 48,
          pointRadius: 4,
          pointHoverRadius: 6,
          pointBackgroundColor: palette[i],
          pointBorderColor: surface,
          pointBorderWidth: 2,
          tension: 0,
          spanGaps: true,
        })),
      },
      options: {
        responsive: true,
        maintainAspectRatio: false,
        animation: false,
        interaction: { mode: pie ? "nearest" : "index", intersect: pie },
        plugins: {
          legend: { display: legend, position: "bottom", labels: { boxWidth: 10, boxHeight: 10, usePointStyle: true, color: token("--text") } },
          tooltip: { backgroundColor: token("--bg-elevated"), titleColor: token("--text"), bodyColor: token("--text"), borderColor: grid, borderWidth: 1, padding: 10, boxPadding: 4 },
        },
        scales: pie
          ? {}
          : {
              x: { grid: { display: false }, border: { color: grid }, ticks: { color: text, maxRotation: 0, autoSkip: true } },
              y: { beginAtZero: true, grid: { color: grid }, border: { display: false }, ticks: { color: text, precision: 0 }, title: { display: true, text: data.y, color: text } },
            },
      },
    });
  }

  // --- Data ------------------------------------------------------------------------------
  function stop() {
    for (const s of sortables) s.destroy();
    sortables = [];
    chart?.destroy();
    chart = null;
  }

  async function load() {
    const mine = ++seq;
    const q: Record<string, unknown> = { source, renderer, config: workingConfig() };
    if (renderer === "calendar") {
      const { from, to } = range();
      q.from = ymd(from);
      q.to = ymd(to);
      if (config.date == null) {
        stop();
        renderCalendar({ rows: [], total: 0 });
        renderFooter(null, false);
        return;
      }
    }
    let data: any;
    try {
      data = await request("POST", "/api/views/query", q, true);
    } catch (e) {
      if (destroyed || mine !== seq) return;
      renderError(e instanceof HttpError ? (e.status === 404 ? "It was deleted, or you no longer have access to it." : e.message) : "Something went wrong. Please try again.");
      return;
    }
    if (destroyed || mine !== seq) return;
    if (dragging || saving || pressing) return refresh();
    // Nothing changed: what is on the screen stays as it is.
    const signature = JSON.stringify([q, data]);
    if (signature === shown && body.firstElementChild) return;
    shown = signature;
    stop();
    if (renderer === "board") {
      renderBoard(data);
      renderFooter(data.total, data.incomplete, data.total > data.rows.length ? `Showing the first ${data.rows.length}` : "");
    } else if (renderer === "calendar") {
      renderCalendar(data);
      renderFooter(null, data.incomplete, data.total ? `${plural(data.total, noun())} this month` : `Nothing this month`);
    } else {
      await renderChart(data);
      renderFooter(null, data.incomplete);
    }
    const count = document.querySelector<HTMLElement>(`[data-ticket-count="${CSS.escape(source)}"]`);
    if (count && renderer === "board" && !filters.length) count.textContent = String(data.total);
  }

  let timer: number | undefined;
  function refresh() {
    window.clearTimeout(timer);
    timer = window.setTimeout(() => {
      if (destroyed) return;
      if (dragging || saving || pressing) return refresh();
      void load();
    }, 250);
  }

  /** After a change of the working state: toolbar, view bar and data again. */
  function changed() {
    renderToolbar();
    announce();
    void load();
  }

  async function start() {
    try {
      schema = await request("GET", `/api/tables/${source}/schema`);
    } catch (e) {
      if (destroyed) return;
      host.innerHTML = "";
      host.append(body);
      renderError(e instanceof HttpError ? (e.status === 404 ? "It was deleted, or you no longer have access to it." : e.message) : "Something went wrong. Please try again.");
      return;
    }
    if (destroyed) return;
    complete();
    host.innerHTML = "";
    host.append(toolbar, body, footer);
    renderToolbar();
    announce();
    await load();
  }

  // --- Events ----------------------------------------------------------------------------
  const onClick = (ev: MouseEvent) => {
    const t = ev.target as HTMLElement;
    const un = t.closest<HTMLElement>("[data-unfilter]");
    if (un) {
      filters.splice(Number(un.dataset.unfilter), 1);
      changed();
      return;
    }
    const act = t.closest<HTMLElement>("[data-act]");
    if (!act) return;
    switch (act.dataset.act) {
      case "filter":
        openFilterPopover(act, source, filterColumns(), (f) => {
          filters.push(f);
          changed();
        });
        break;
      case "prev":
      case "next":
        month = new Date(Date.UTC(month.getUTCFullYear(), month.getUTCMonth() + (act.dataset.act === "prev" ? -1 : 1), 1));
        renderToolbar();
        void load();
        break;
      case "today":
        month = new Date(Date.UTC(now.getFullYear(), now.getMonth(), 1));
        renderToolbar();
        void load();
        break;
      case "retry":
        void start();
        break;
    }
  };
  const onChange = (ev: Event) => {
    const sel = (ev.target as HTMLElement).closest<HTMLSelectElement>("select[data-set]");
    if (!sel) return;
    const v = sel.value;
    const c = config.chart;
    switch (sel.dataset.set) {
      case "group_by":
        config.group_by = parseKey(v);
        break;
      case "sort": {
        const [id, dir] = v.split(":");
        config.sorts = v ? [{ column: Number(id), dir }] : [];
        break;
      }
      case "date":
        config.date = Number(v);
        break;
      case "type":
        if (c) c.type = v;
        break;
      case "x":
        if (c) {
          c.x = parseKey(v);
          if (c.series === c.x) c.series = null;
        }
        break;
      case "agg":
        if (c) c.y = { agg: v, column: c.y?.column ?? null };
        break;
      case "y":
        if (c) c.y = { agg: c.y?.agg ?? "sum", column: Number(v) };
        break;
      case "series":
        if (c) c.series = parseKey(v);
        break;
    }
    complete();
    changed();
  };
  const onDown = () => {
    pressing = true;
  };
  const onUp = () => {
    pressing = false;
  };
  host.addEventListener("click", onClick);
  host.addEventListener("change", onChange);
  body.addEventListener("pointerdown", onDown);
  window.addEventListener("pointerup", onUp, true);
  window.addEventListener("pointercancel", onUp, true);

  const offLive = onLive((e: LiveEvent) => {
    if (destroyed) return;
    if (e.object === source) {
      // The catalog may have changed: columns, states.
      void (async () => {
        try {
          schema = await request("GET", `/api/tables/${source}/schema`);
          complete();
          renderToolbar();
        } catch {
          /* the data request says what is wrong */
        }
        refresh();
      })();
    } else if (e.container === source || body.querySelector(`[data-ticket="${CSS.escape(e.object)}"]`)) refresh();
  });
  const offResync = onResync(() => refresh());
  // Between the first answer and the moment the stream listens, a change can be missed.
  const offOpen = onStreamOpen(() => {
    if (schema) refresh();
  });
  // Colours come from the theme: draw the chart again when it changes.
  const theme = new MutationObserver(() => {
    if (chart && lastChart) void renderChart(lastChart);
  });
  theme.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
  const scheme = window.matchMedia("(prefers-color-scheme: dark)");
  const onScheme = () => {
    if (chart && lastChart) void renderChart(lastChart);
  };
  scheme.addEventListener("change", onScheme);

  void start();

  return {
    el: host,
    destroy() {
      destroyed = true;
      window.clearTimeout(timer);
      offLive();
      offResync();
      offOpen();
      theme.disconnect();
      scheme.removeEventListener("change", onScheme);
      document.querySelector(".filter-popover")?.remove();
      host.removeEventListener("click", onClick);
      host.removeEventListener("change", onChange);
      window.removeEventListener("pointerup", onUp, true);
      window.removeEventListener("pointercancel", onUp, true);
      stop();
    },
  };
}
