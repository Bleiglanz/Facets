// The table island: Tabulator with remote paging, sorting and filtering against the rows
// endpoint; typed editors with optimistic saves; a header menu per column; the row side
// panel; live updates for rows and the schema. Widths, order and hidden columns are kept
// per user and table in localStorage.

import { TabulatorFull as Tabulator } from "tabulator-tables";
import type { CellComponent, ColumnComponent, ColumnDefinition, RowComponent } from "tabulator-tables";
import htmx from "htmx.org";
import type { Island } from "./app";
import { onLive, onResync, type LiveEvent } from "./live";
import { closeRelationPicker, formatDate, formatTimestamp, openRelationPicker, relationChip, toLocalInput, type RelationValue } from "./relation";
import { attachDatePicker, closeDatePicker, parseTyped, toDisplay } from "./datepicker";
import { $$, HttpError, clearFieldError, escapeHtml, fieldError, iconMarkup, openDialogs, plural, popupMenu, positionPopover, request, toast, toastError, withBusy } from "./ui";

import iPlus from "./icons/plus.svg";
import iChevronDown from "./icons/chevron-down.svg";
import iArrowUp from "./icons/arrow-up.svg";
import iArrowDown from "./icons/arrow-down.svg";
import iPencil from "./icons/pencil.svg";
import iEyeOff from "./icons/eye-off.svg";
import iEye from "./icons/eye.svg";
import iTrash from "./icons/trash-2.svg";
import iSearch from "./icons/search.svg";
import iFilter from "./icons/list-filter.svg";
import iX from "./icons/x.svg";
import iOpen from "./icons/panel-right-open.svg";
import iColumns from "./icons/columns-3.svg";
import iTable from "./icons/table-2.svg";
import iAlert from "./icons/circle-alert.svg";
import iType from "./icons/type.svg";
import iHash from "./icons/hash.svg";
import iDecimal from "./icons/decimals-arrow-right.svg";
import iCheck from "./icons/square-check-big.svg";
import iCalendar from "./icons/calendar.svg";
import iCalendarClock from "./icons/calendar-clock.svg";
import iAlign from "./icons/align-left.svg";
import iRelation from "./icons/arrow-left-right.svg";
import iFile from "./icons/paperclip.svg";
import iUser from "./icons/user.svg";

const NARROW = window.matchMedia("(max-width: 699px)");
const INCOMPLETE = "May be incomplete: parts of this table are not visible to you";
const PAGE_SIZE = 50;

interface Column {
  id: number;
  name: string;
  kind: string;
  target: string | null;
  target_name: string | null;
  /** A relation to files: a file attached to the row. */
  file: boolean;
  /** A relation to people (the assignee of a ticket). */
  people?: boolean;
  /** The values a text column is limited to. */
  choices?: string[];
  primary: boolean;
}

interface Schema {
  id: string;
  name: string;
  columns: Column[];
  primary: number | null;
  rights: number;
  /** The source is the tickets of a space, not a user table. */
  tickets?: boolean;
  incomplete: boolean;
}

interface RowData {
  id: string;
  cells: Record<string, unknown>;
  relations: Record<string, RelationValue | null>;
  meta?: { state?: string | null; category?: string | null; number?: number | null };
}

interface Filter {
  col: number;
  op: string;
  value?: unknown;
  value2?: unknown;
}

interface Layout {
  widths: Record<string, number>;
  order: string[];
  hidden: string[];
}

export const KIND_ICONS: Record<string, string> = {
  text: iType,
  integer: iHash,
  numeric: iDecimal,
  boolean: iCheck,
  date: iCalendar,
  timestamp: iCalendarClock,
  richtext: iAlign,
  relation: iRelation,
  file: iFile,
  people: iUser,
};

export const KIND_LABELS: Record<string, string> = {
  text: "Text",
  integer: "Whole number",
  numeric: "Number",
  boolean: "Checkbox",
  date: "Date",
  timestamp: "Date and time",
  richtext: "Rich text",
  relation: "Link to table",
  file: "File",
};

const OPS: Record<string, [string, string][]> = {
  text: [["contains", "contains"], ["equals", "is"], ["empty", "is empty"]],
  richtext: [["contains", "contains"], ["empty", "is empty"]],
  integer: [["=", "="], ["<", "<"], [">", ">"], ["between", "between"]],
  numeric: [["=", "="], ["<", "<"], [">", ">"], ["between", "between"]],
  date: [["=", "is"], ["<", "before"], [">", "after"], ["between", "between"]],
  timestamp: [["<", "before"], [">", "after"], ["between", "between"]],
  boolean: [["is", "is"]],
  relation: [["is", "is"]],
};

const field = (c: Column | number) => `c${typeof c === "number" ? c : c.id}`;

// ---------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------

function toRow(r: RowData, columns: Column[]): Record<string, unknown> {
  const out: Record<string, unknown> = { id: r.id, __number: r.meta?.number ?? null, __state: r.meta?.state ?? null, __category: r.meta?.category ?? null };
  for (const c of columns) {
    out[field(c)] = c.kind === "relation" ? (r.relations?.[c.id] ?? null) : (r.cells?.[c.id] ?? null);
  }
  return out;
}

function fromCell(c: Column, v: unknown): unknown {
  if (v === "" || v === undefined) return null;
  if (c.kind === "relation") return (v as RelationValue | null)?.id ?? null;
  if (c.kind === "integer" || c.kind === "numeric") {
    if (v === null) return null;
    const n = typeof v === "number" ? v : Number(String(v).trim());
    return isNaN(n) ? String(v) : n;
  }
  if (c.kind === "timestamp" && typeof v === "string" && v && !/[zZ]|[+-]\d\d:?\d\d$/.test(v)) {
    // datetime-local values are local time.
    const d = new Date(v);
    return isNaN(d.getTime()) ? v : d.toISOString();
  }
  return v;
}

function firstLine(v: unknown): string {
  return String(v ?? "").split("\n").find((l) => l.trim()) ?? "";
}

// ---------------------------------------------------------------------------
// Editors
// ---------------------------------------------------------------------------

type EditorFn = (
  cell: CellComponent,
  onRendered: (f: () => void) => void,
  success: (v: unknown) => void,
  cancel: (v: unknown) => void,
) => HTMLElement | false;

function inputEditor(type: string, toInput: (v: unknown) => string = (v) => (v == null ? "" : String(v))): EditorFn {
  return (cell, onRendered, success, cancel) => {
    const input = document.createElement("input");
    input.type = type;
    input.className = "grid-editor";
    if (type === "number") input.step = "any";
    input.value = toInput(cell.getValue());
    const initial = input.value;
    let done = false;
    const commit = () => {
      if (done) return;
      done = true;
      if (input.value === initial) cancel(cell.getValue());
      else if (type === "number" && input.value !== "" && isNaN(Number(input.value))) cancel(cell.getValue());
      else success(type === "number" ? (input.value === "" ? null : Number(input.value)) : input.value);
    };
    input.addEventListener("blur", commit);
    input.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter") {
        ev.preventDefault();
        commit();
      } else if (ev.key === "Escape") {
        ev.preventDefault();
        ev.stopPropagation();
        done = true;
        cancel(cell.getValue());
      }
    });
    onRendered(() => {
      input.focus({ preventScroll: true });
      if (type === "text") input.select();
    });
    return input;
  };
}

/** Date and date-time cells: typed, or picked from the calendar popover. */
function dateEditor(time: boolean): EditorFn {
  return (cell, onRendered, success, cancel) => {
    const input = document.createElement("input");
    input.type = "text";
    input.className = "grid-editor";
    const raw = cell.getValue() ? String(cell.getValue()) : "";
    const initial = raw ? (time ? toLocalInput(raw) : raw.slice(0, 10)) : "";
    input.value = toDisplay(initial);
    let done = false;
    const end = (how: () => void) => {
      if (done) return;
      done = true;
      picker.destroy();
      how();
    };
    const keep = () => end(() => cancel(cell.getValue()));
    const picker = attachDatePicker(input, {
      time,
      commit: (v) => ((v ?? "") === initial ? keep() : end(() => success(v ?? ""))),
      cancel: keep,
      invalid: keep,
    });
    onRendered(() => {
      input.focus({ preventScroll: true });
      input.select();
    });
    return input;
  };
}

/** The checkbox editor that has the focus, so that a click on its cell toggles it. */
let activeCheck: { cell: HTMLElement; toggle: () => void } | null = null;

/** Checkbox cells take the focus like every other editable cell; Space toggles. */
function checkEditor(label: string): EditorFn {
  return (cell, onRendered, success, cancel) => {
    const box = document.createElement("span");
    box.className = `grid-check grid-check--editor${cell.getValue() ? " is-checked" : ""}`;
    box.tabIndex = 0;
    box.setAttribute("role", "checkbox");
    box.setAttribute("aria-checked", String(!!cell.getValue()));
    box.setAttribute("aria-label", label);
    const el = cell.getElement();
    let done = false;
    const leave = () => {
      if (activeCheck?.cell === el) activeCheck = null;
    };
    const toggle = () => {
      if (done) return;
      done = true;
      leave();
      success(!cell.getValue());
      // Stay on the cell, so that Tab goes on from here.
      setTimeout(() => {
        if (el.isConnected && (!document.activeElement || document.activeElement === document.body)) cell.edit();
      });
    };
    box.addEventListener("keydown", (ev) => {
      if (ev.key === " ") {
        ev.preventDefault();
        ev.stopPropagation();
        toggle();
      } else if (ev.key === "Escape") {
        ev.preventDefault();
        ev.stopPropagation();
        if (done) return;
        done = true;
        leave();
        cancel(cell.getValue());
      }
    });
    box.addEventListener("blur", () => {
      if (done) return;
      done = true;
      leave();
      cancel(cell.getValue());
    });
    activeCheck = { cell: el, toggle };
    onRendered(() => box.focus({ preventScroll: true }));
    return box;
  };
}

function choiceEditor(choices: string[]): EditorFn {
  return (cell, onRendered, success, cancel) => {
    const select = document.createElement("select");
    select.className = "grid-editor grid-editor--select";
    for (const c of choices) select.add(new Option(c, c, false, c === cell.getValue()));
    let done = false;
    select.addEventListener("change", () => {
      done = true;
      success(select.value);
    });
    select.addEventListener("blur", () => {
      if (!done) cancel(cell.getValue());
    });
    select.addEventListener("keydown", (ev) => {
      if (ev.key === "Escape") {
        done = true;
        cancel(cell.getValue());
      }
    });
    onRendered(() => select.focus({ preventScroll: true }));
    return select;
  };
}

function relationEditor(table: string, col: Column): EditorFn {
  return (cell, onRendered, success, cancel) => {
    const holder = document.createElement("div");
    holder.className = "grid-editor grid-editor--relation";
    holder.innerHTML = relationChip(cell.getValue() as RelationValue | null, col.target, col.file);
    onRendered(() => {
      openRelationPicker(
        cell.getElement(),
        table,
        col.id,
        cell.getValue() as RelationValue | null,
        (v) => success(v),
        () => cancel(cell.getValue()),
        col.file ? { row: String((cell.getRow().getData() as { id: string }).id) } : null,
      );
    });
    return holder;
  };
}

// ---------------------------------------------------------------------------
// Local layout
// ---------------------------------------------------------------------------

function layoutKey(table: string): string {
  return `facets.grid.${document.body.dataset.user || "anon"}.${table}`;
}

function loadLayout(table: string): Layout {
  try {
    const raw = localStorage.getItem(layoutKey(table));
    if (raw) return { widths: {}, order: [], hidden: [], ...JSON.parse(raw) };
  } catch {
    /* ignore */
  }
  return { widths: {}, order: [], hidden: [] };
}

function saveLayout(table: string, l: Layout) {
  try {
    localStorage.setItem(layoutKey(table), JSON.stringify(l));
  } catch {
    /* ignore */
  }
}

// ---------------------------------------------------------------------------
// The grid
// ---------------------------------------------------------------------------

export function mountGrid(host: HTMLElement): Island {
  const tableId = host.dataset.table!;
  let schema: Schema | null = null;
  let tab: Tabulator | null = null;
  let layout = loadLayout(tableId);
  let filters: Filter[] = [];
  let q = "";
  let sort: { col: number; dir: "asc" | "desc" } | null = null;
  let total = 0;
  let incomplete = host.dataset.incomplete === "true";
  let destroyed = false;
  let loadError = false;
  // Set while the pointer is down on an "Open" control, so the cell does not start editing.
  let suppressEdit = false;

  const canWrite = () => !!schema && (schema.rights & 4) !== 0;
  // The fields of tickets are the same everywhere: no column changes from a space.
  const canAdmin = () => !!schema && (schema.rights & 8) !== 0 && !schema.tickets;
  const noun = () => (schema?.tickets ? "ticket" : "row");
  const colById = (id: number) => schema?.columns.find((c) => c.id === id);

  // --- Chrome: toolbar, grid body, footer --------------------------------------------
  const toolbar = document.createElement("div");
  toolbar.className = "grid-toolbar";
  const body = document.createElement("div");
  body.className = "grid-body";
  const footer = document.createElement("div");
  footer.className = "grid-footer";

  function renderToolbar() {
    const hidden = layout.hidden.length;
    toolbar.innerHTML = `
      <label class="grid-search">
        ${iconMarkup(iSearch, "icon icon--sm")}
        <input type="search" class="grid-search__input" placeholder="${schema?.tickets ? "Search tickets" : "Search this table"}" aria-label="${schema?.tickets ? "Search tickets" : "Search this table"}" value="${escapeHtml(q)}">
      </label>
      <button type="button" class="btn btn--subtle btn--sm" data-grid="filter" aria-haspopup="dialog">
        ${iconMarkup(iFilter)}<span>Filter</span>${filters.length ? `<span class="count">${filters.length}</span>` : ""}
      </button>
      ${hidden ? `<button type="button" class="btn btn--subtle btn--sm" data-grid="columns">${iconMarkup(iColumns)}<span>${hidden} hidden</span></button>` : ""}
      <span class="grid-toolbar__spacer"></span>
      ${canWrite() && !schema?.tickets ? `<button type="button" class="btn btn--primary btn--sm" data-grid="new">${iconMarkup(iPlus)}<span>New</span></button>` : ""}
      <div class="grid-filters">${filters.map((f, i) => filterChip(f, i)).join("")}</div>`;
  }

  function filterChip(f: Filter, i: number): string {
    const c = colById(f.col);
    if (!c) return "";
    const op = OPS[c.kind]?.find((o) => o[0] === f.op)?.[1] ?? f.op;
    let val = "";
    if (f.op === "between") val = `${f.value ?? ""} – ${f.value2 ?? ""}`;
    else if (f.op !== "empty") {
      if (c.kind === "relation") val = (f as any).label ?? (f.value ? "a row" : "empty");
      else if (c.kind === "boolean") val = f.value ? "checked" : "unchecked";
      else val = String(f.value ?? "");
    }
    return `<span class="chip chip--filter">${escapeHtml(c.name)} <span class="faint">${escapeHtml(op)}</span> ${escapeHtml(val)}
      <button type="button" class="chip__remove" data-grid="unfilter" data-index="${i}" aria-label="Remove filter">${iconMarkup(iX, "icon icon--sm")}</button></span>`;
  }

  function renderFooter() {
    const label = plural(total, noun());
    footer.innerHTML = `
      ${canWrite() ? `<button type="button" class="grid-add-row" data-grid="new">${iconMarkup(iPlus, "icon icon--sm")}New</button>` : ""}
      <div class="grid-footer__bar">
        <span class="grid-count">${label}</span>
        ${incomplete ? `<span class="chip chip--warning" data-incomplete title="${INCOMPLETE}">${INCOMPLETE}</span>` : ""}
        <span class="grid-toolbar__spacer"></span>
        <div class="grid-pages"></div>
      </div>`;
    const pages = footer.querySelector<HTMLElement>(".grid-pages")!;
    if (tab) {
      const max = (tab.getPageMax() as number) || 1;
      const page = (tab.getPage() as number) || 1;
      if (max > 1) {
        pages.innerHTML = `
          <button type="button" class="btn btn--subtle btn--sm" data-grid="prev" ${page <= 1 ? "disabled" : ""}>Previous</button>
          <span class="faint">Page ${page} of ${max}</span>
          <button type="button" class="btn btn--subtle btn--sm" data-grid="next" ${page >= max ? "disabled" : ""}>Next</button>`;
      }
    }
    const header = document.querySelector(".table-header__meta");
    if (header) {
      const chip = header.querySelector("[data-incomplete]");
      if (incomplete && !chip) header.insertAdjacentHTML("beforeend", `<span class="chip chip--warning" data-incomplete title="${INCOMPLETE}">${INCOMPLETE}</span>`);
      if (!incomplete && chip) chip.remove();
    }
  }

  function renderError(message: string) {
    loadError = true;
    host.innerHTML = `
      <div class="empty" role="alert">
        <div class="empty__icon">${iconMarkup(iAlert)}</div>
        <div class="empty__title">This table could not be loaded</div>
        <div class="empty__text">${escapeHtml(message)}</div>
        <div class="empty__action"><button type="button" class="btn btn--secondary" data-grid="retry">Try again</button></div>
      </div>`;
  }

  function placeholder(): HTMLElement {
    const el = document.createElement("div");
    el.className = "empty empty--compact grid-empty";
    if (filters.length || q) {
      el.innerHTML = `<div class="empty__icon">${iconMarkup(iSearch)}</div>
        <div class="empty__title">No matching rows</div>
        <div class="empty__text">Try a different search or remove a filter.</div>`;
    } else {
      el.innerHTML = `<div class="empty__icon">${iconMarkup(iTable)}</div>
        <div class="empty__title">No ${noun()}s yet</div>
        <div class="empty__text">${schema?.tickets ? (canWrite() ? "Create the first ticket of this space." : "Nothing has been filed here yet.") : canWrite() ? "Add the first row to start filling this table." : "Nothing has been added to this table yet."}</div>
        ${canWrite() ? `<div class="empty__action"><button type="button" class="btn btn--secondary btn--sm" data-grid="new">${iconMarkup(iPlus)}New ${noun()}</button></div>` : ""}`;
    }
    return el;
  }

  // --- Columns -----------------------------------------------------------------------
  function headerTitle(c: Column): HTMLElement {
    const el = document.createElement("span");
    el.className = "grid-th";
    el.innerHTML = `${iconMarkup(KIND_ICONS[c.file ? "file" : c.people ? "people" : c.kind] ?? iType, "icon icon--sm")}<span class="grid-th__name">${escapeHtml(c.name)}</span>`;
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "icon-btn icon-btn--xs grid-th__menu";
    btn.setAttribute("aria-label", `Options for ${c.name}`);
    btn.setAttribute("aria-haspopup", "menu");
    btn.setAttribute("aria-expanded", "false");
    btn.innerHTML = iconMarkup(iChevronDown, "icon icon--sm");
    btn.addEventListener("mousedown", (ev) => ev.stopPropagation());
    btn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      ev.preventDefault();
      columnMenu(btn, c);
    });
    el.appendChild(btn);
    return el;
  }

  function columnMenu(btn: HTMLElement, c: Column) {
    const entries = [
      { label: "Sort ascending", icon: iArrowUp, run: () => setSort(c.id, "asc") },
      { label: "Sort descending", icon: iArrowDown, run: () => setSort(c.id, "desc") },
    ];
    if (sort?.col === c.id) entries.push({ label: "Clear sort", icon: iX, run: () => setSort(null) });
    entries.push({ label: "Filter", icon: iFilter, run: () => openFilter(btn, c.id) } as any);
    if (!c.primary) entries.push({ label: "Hide", icon: iEyeOff, run: () => hideColumn(c) });
    if (canAdmin()) {
      entries.push({ label: "Rename", icon: iPencil, run: () => renameColumn(c), separatorBefore: true } as any);
      if (!c.primary) entries.push({ label: "Delete column", icon: iTrash, run: () => deleteColumn(c), danger: true } as any);
    }
    popupMenu(btn, entries, `Options for ${c.name}`);
  }

  function columnDef(c: Column): ColumnDefinition {
    const writable = canWrite() && c.kind !== "richtext";
    const def: ColumnDefinition = {
      title: c.name,
      field: field(c),
      titleFormatter: () => headerTitle(c),
      headerSort: false,
      minWidth: 80,
      width: layout.widths[field(c)] ?? (c.primary ? 260 : c.kind === "boolean" ? 110 : 180),
      visible: c.primary || !layout.hidden.includes(field(c)),
      // On a phone the frozen column would leave no room for the others.
      frozen: c.primary && !NARROW.matches,
      cssClass: `grid-col--${c.kind}${c.primary ? " grid-col--primary" : ""}${c.choices?.length ? " grid-col--choice" : ""}`,
    };
    switch (c.kind) {
      case "integer":
      case "numeric":
        def.hozAlign = "right";
        def.formatter = (cell) => {
          const v = cell.getValue();
          return v == null ? "" : escapeHtml(Number(v).toLocaleString(undefined, { maximumFractionDigits: 20 }));
        };
        if (writable) def.editor = inputEditor("number") as any;
        break;
      case "boolean":
        def.hozAlign = "center";
        def.formatter = (cell) =>
          `<span class="grid-check${cell.getValue() ? " is-checked" : ""}" role="checkbox" aria-checked="${!!cell.getValue()}" aria-label="${escapeHtml(c.name)}"></span>`;
        if (writable) {
          def.editor = checkEditor(c.name) as any;
          // The pointer goes down on the cell, which starts the editor; the click toggles.
          def.cellClick = (_e, cell) => {
            if (activeCheck?.cell === cell.getElement()) activeCheck.toggle();
          };
        }
        break;
      case "date":
        def.formatter = (cell) => (cell.getValue() ? escapeHtml(formatDate(String(cell.getValue()))) : "");
        if (writable) def.editor = dateEditor(false) as any;
        break;
      case "timestamp":
        def.formatter = (cell) => (cell.getValue() ? escapeHtml(formatTimestamp(String(cell.getValue()))) : "");
        if (writable) def.editor = dateEditor(true) as any;
        break;
      case "relation":
        def.formatter = (cell) => relationChip(cell.getValue() as RelationValue | null, c.target, c.file);
        if (writable) def.editor = relationEditor(tableId, c) as any;
        break;
      case "richtext":
        def.formatter = (cell) => `<span class="grid-rich">${escapeHtml(firstLine(cell.getValue()))}</span>`;
        def.cellClick = (_e, cell) => openRow(cell.getRow());
        break;
      default:
        def.formatter = (cell) => {
          const v = escapeHtml(String(cell.getValue() ?? ""));
          if (!c.primary) return v;
          return `<span class="grid-primary"><span class="grid-primary__title${v ? "" : " faint"}">${v || "Untitled"}</span>
            <button type="button" class="grid-open" tabindex="-1" aria-label="Open row">${iconMarkup(iOpen, "icon icon--sm")}Open</button></span>`;
        };
        if (writable) def.editor = (c.choices?.length ? choiceEditor(c.choices) : inputEditor("text")) as any;
    }
    if (def.editor) def.editable = () => !suppressEdit;
    return def;
  }

  function addColumnDef(): ColumnDefinition {
    return {
      title: "",
      field: "__add",
      titleFormatter: () => {
        const b = document.createElement("button");
        b.type = "button";
        b.className = "icon-btn icon-btn--xs grid-add-col";
        b.setAttribute("aria-label", "Add a column");
        b.dataset.tooltip = "Add a column";
        b.innerHTML = iconMarkup(iPlus, "icon icon--sm");
        b.addEventListener("mousedown", (ev) => ev.stopPropagation());
        b.addEventListener("click", (ev) => {
          ev.stopPropagation();
          addColumnDialog();
        });
        return b;
      },
      headerSort: false,
      resizable: false,
      width: 48,
      minWidth: 48,
      formatter: () => "",
      cssClass: "grid-col--add",
    };
  }

  function columnDefs(): ColumnDefinition[] {
    if (!schema) return [];
    const cols = [...schema.columns];
    const order = layout.order;
    cols.sort((a, b) => {
      if (a.primary !== b.primary) return a.primary ? -1 : 1;
      const ia = order.indexOf(field(a));
      const ib = order.indexOf(field(b));
      if (ia === -1 && ib === -1) return a.id - b.id;
      if (ia === -1) return 1;
      if (ib === -1) return -1;
      return ia - ib;
    });
    const defs = cols.map(columnDef);
    if (schema.tickets) {
      // Not columns of the catalog: the number and the workflow state of a ticket.
      defs.unshift({
        title: "No.",
        field: "__number",
        headerSort: false,
        width: 84,
        minWidth: 64,
        cssClass: "grid-col--number",
        formatter: (cell) => (cell.getValue() == null ? "" : `<span class="faint">T-${escapeHtml(String(cell.getValue()))}</span>`),
        cellClick: (_e, cell) => openRow(cell.getRow()),
      });
      defs.splice(2, 0, {
        title: "State",
        field: "__state",
        headerSort: false,
        width: 130,
        minWidth: 90,
        cssClass: "grid-col--state",
        formatter: (cell) => {
          const d = cell.getRow().getData() as Record<string, unknown>;
          return d.__state ? `<span class="badge badge--${escapeHtml(String(d.__category ?? "open"))}">${escapeHtml(String(d.__state))}</span>` : "";
        },
        cellClick: (_e, cell) => openRow(cell.getRow()),
      });
    }
    if (canAdmin()) defs.push(addColumnDef());
    return defs;
  }

  function rememberLayout() {
    if (!tab) return;
    const cols = tab.getColumns().filter((c: ColumnComponent) => c.getField() && !c.getField().startsWith("__"));
    layout = {
      widths: Object.fromEntries(cols.map((c: ColumnComponent) => [c.getField(), Math.round(c.getWidth())])),
      order: cols.map((c: ColumnComponent) => c.getField()),
      hidden: cols.filter((c: ColumnComponent) => !c.isVisible()).map((c: ColumnComponent) => c.getField()),
    };
    saveLayout(tableId, layout);
  }

  // --- Data ---------------------------------------------------------------------------
  function rowsUrl(page: number, size: number): string {
    const p = new URLSearchParams({ page: String(page), size: String(size) });
    if (sort) {
      p.set("sort", String(sort.col));
      p.set("dir", sort.dir);
    }
    if (filters.length) p.set("filters", JSON.stringify(filters.map(({ col, op, value, value2 }) => ({ col, op, value, value2 }))));
    if (q.trim()) p.set("q", q.trim());
    return `/api/tables/${tableId}/rows?${p}`;
  }

  async function fetchRows(_url: string, _config: unknown, params: any) {
    try {
      const res = await request("GET", rowsUrl(params.page ?? 1, params.size ?? PAGE_SIZE));
      total = res.last_row;
      incomplete = !!res.incomplete;
      setTimeout(renderFooter, 0);
      return { last_page: res.last_page, last_row: res.last_row, data: res.data.map((r: RowData) => toRow(r, schema!.columns)) };
    } catch (e) {
      if (e instanceof HttpError && e.status === 404) {
        renderError("It was deleted, or you no longer have access to it.");
      } else toastError(e);
      throw e;
    }
  }

  async function loadSchema(): Promise<boolean> {
    try {
      schema = await request("GET", `/api/tables/${tableId}/schema`);
      incomplete = schema!.incomplete;
      const count = document.querySelector<HTMLElement>(`[data-column-count="${tableId}"]`);
      if (count) count.textContent = plural(schema!.columns.length, "column");
      return true;
    } catch (e) {
      renderError(e instanceof HttpError ? e.message : "Something went wrong. Please try again.");
      return false;
    }
  }

  function reload(firstPage = false) {
    if (!tab) return;
    if (firstPage) void tab.setPage(1);
    else void tab.setData();
  }

  // --- Editing -------------------------------------------------------------------------
  async function save(row: RowComponent, col: Column, value: unknown, revert: () => void) {
    try {
      const fresh: RowData = await request("PATCH", `/api/tables/${tableId}/rows/${row.getData().id}`, { [col.id]: fromCell(col, value) }, true);
      void row.update(toRow(fresh, schema!.columns));
    } catch (e) {
      revert();
      if (e instanceof HttpError && e.status === 404) {
        void row.delete();
        total = Math.max(0, total - 1);
        renderFooter();
      }
      toastError(e);
    }
  }

  let creating = false;
  async function newRow() {
    if (!schema || !tab || creating) return;
    creating = true;
    await withBusy($$<HTMLElement>("[data-grid=new]", host), createRow);
    creating = false;
  }

  async function createRow() {
    if (!schema || !tab) return;
    try {
      const values: Record<string, unknown> = {};
      const created: RowData = await request("POST", `/api/tables/${tableId}/rows`, values, true);
      const row = await tab.addRow(toRow(created, schema.columns), false);
      total += 1;
      renderFooter();
      const primary = schema.primary;
      if (primary != null) {
        row.scrollTo().catch(() => {});
        setTimeout(() => row.getCell(field(primary))?.edit(), 50);
      }
    } catch (e) {
      toastError(e);
    }
  }

  function openRow(row: RowComponent) {
    const id = row.getData().id;
    const url = schema?.tickets ? `/k/${id}?panel=1` : `/t/${tableId}/r/${id}?panel=1`;
    htmx.ajax("get", url, { target: "#panel-root", swap: "innerHTML" });
  }

  // --- Sorting, filtering, columns -----------------------------------------------------
  function setSort(col: number | null, dir: "asc" | "desc" = "asc") {
    sort = col == null ? null : { col, dir };
    for (const th of host.querySelectorAll<HTMLElement>(".tabulator-col")) {
      th.removeAttribute("aria-sort");
      th.classList.remove("is-sorted-asc", "is-sorted-desc");
    }
    if (sort && tab) {
      const el = tab.getColumn(field(sort.col))?.getElement();
      el?.setAttribute("aria-sort", sort.dir === "asc" ? "ascending" : "descending");
      el?.classList.add(`is-sorted-${sort.dir}`);
    }
    reload(true);
  }

  function hideColumn(c: Column) {
    tab?.getColumn(field(c))?.hide();
    rememberLayout();
    renderToolbar();
  }

  function showColumnsMenu(btn: HTMLElement) {
    if (!schema) return;
    popupMenu(
      btn,
      schema.columns
        .filter((c) => !c.primary)
        .map((c) => ({
          label: c.name,
          icon: layout.hidden.includes(field(c)) ? iEyeOff : iEye,
          checked: !layout.hidden.includes(field(c)),
          run: () => {
            const col = tab?.getColumn(field(c));
            if (!col) return;
            if (col.isVisible()) col.hide();
            else col.show();
            rememberLayout();
            renderToolbar();
          },
        })),
      "Columns",
    );
  }

  function openFilter(anchor: HTMLElement, preset?: number) {
    if (!schema) return;
    document.querySelector(".filter-popover")?.remove();
    const pop = document.createElement("form");
    pop.className = "popover filter-popover";
    pop.setAttribute("role", "dialog");
    pop.setAttribute("aria-label", "Add a filter");
    const cols = schema.columns.filter((c) => !c.file);
    pop.innerHTML = `
      <div class="filter-popover__row">
        <select class="select select--sm" name="col" aria-label="Column">
          ${cols.map((c) => `<option value="${c.id}" ${c.id === preset ? "selected" : ""}>${escapeHtml(c.name)}</option>`).join("")}
        </select>
        <select class="select select--sm" name="op" aria-label="Condition"></select>
      </div>
      <div class="filter-popover__row filter-popover__values"></div>
      <div class="filter-popover__actions">
        <button type="button" class="btn btn--subtle btn--sm" data-cancel>Cancel</button>
        <button type="submit" class="btn btn--primary btn--sm">Apply</button>
      </div>`;
    document.body.appendChild(pop);
    const colSel = pop.querySelector<HTMLSelectElement>("[name=col]")!;
    const opSel = pop.querySelector<HTMLSelectElement>("[name=op]")!;
    const values = pop.querySelector<HTMLElement>(".filter-popover__values")!;
    let relationPick: RelationValue | null = null;

    const inputFor = (c: Column, name: string) => {
      switch (c.kind) {
        case "integer":
        case "numeric":
          return `<input class="input input--sm" type="number" step="any" name="${name}" aria-label="Value" required>`;
        case "date":
          return `<input class="input input--sm" type="text" name="${name}" aria-label="Value" data-picker="date" required>`;
        case "timestamp":
          return `<input class="input input--sm" type="text" name="${name}" aria-label="Value" data-picker="time" required>`;
        default:
          return `<input class="input input--sm" type="text" name="${name}" aria-label="Value" placeholder="Value">`;
      }
    };
    const renderValues = () => {
      const c = colById(Number(colSel.value))!;
      const op = opSel.value;
      relationPick = null;
      if (op === "empty") values.innerHTML = "";
      else if (c.kind === "boolean")
        values.innerHTML = `<select class="select select--sm" name="value" aria-label="Value"><option value="true">Checked</option><option value="false">Unchecked</option></select>`;
      else if (c.kind === "relation")
        values.innerHTML = `<button type="button" class="btn btn--secondary btn--sm filter-relation" data-pick>Choose a row…</button>`;
      else if (op === "between") values.innerHTML = inputFor(c, "value") + `<span class="faint">and</span>` + inputFor(c, "value2");
      else values.innerHTML = inputFor(c, "value");
      for (const input of $$<HTMLInputElement>("[data-picker]", values)) {
        // Enter applies the filter, as in the other value fields.
        attachDatePicker(input, { time: input.dataset.picker === "time", commit: () => {}, enter: () => pop.requestSubmit(), anchor: pop });
      }
      values.querySelector<HTMLElement>("input, select, button")?.focus();
    };
    const renderOps = () => {
      const c = colById(Number(colSel.value))!;
      opSel.innerHTML = (OPS[c.kind] ?? []).map(([v, l]) => `<option value="${v}">${escapeHtml(l)}</option>`).join("");
      renderValues();
    };
    const close = () => {
      closeDatePicker();
      pop.remove();
      document.removeEventListener("mousedown", outside, true);
    };
    const outside = (ev: MouseEvent) => {
      const t = ev.target as HTMLElement;
      if (!pop.contains(t) && !t.closest(".relation-popover, .date-popover")) close();
    };
    colSel.addEventListener("change", renderOps);
    opSel.addEventListener("change", renderValues);
    pop.addEventListener("click", (ev) => {
      const t = ev.target as HTMLElement;
      if (t.closest("[data-cancel]")) close();
      const pick = t.closest<HTMLElement>("[data-pick]");
      if (pick) {
        const c = colById(Number(colSel.value))!;
        openRelationPicker(pick, tableId, c.id, null, (v) => {
          relationPick = v;
          pick.textContent = v ? v.title || "Untitled" : "Empty";
        });
      }
    });
    pop.addEventListener("keydown", (ev) => {
      if (ev.key === "Escape") {
        ev.stopPropagation();
        close();
        anchor.focus();
      }
    });
    pop.addEventListener("submit", (ev) => {
      ev.preventDefault();
      const c = colById(Number(colSel.value))!;
      const f: Filter & { label?: string } = { col: c.id, op: opSel.value };
      const fd = new FormData(pop);
      const v = fd.get("value");
      const v2 = fd.get("value2");
      if (c.kind === "boolean") f.value = v === "true";
      else if (c.kind === "relation") {
        f.value = relationPick?.id ?? null;
        f.label = relationPick ? relationPick.title || "Untitled" : "empty";
      } else if (f.op !== "empty") {
        // Dates are typed or picked as text; anything that is not a date is refused here.
        const typed = (x: FormDataEntryValue | null) =>
          c.kind === "date" || c.kind === "timestamp" ? (parseTyped(String(x ?? ""), c.kind === "timestamp") ?? null) : x;
        f.value = fromCell(c, typed(v));
        if (f.op === "between") f.value2 = fromCell(c, typed(v2));
        const inputs = $$<HTMLInputElement>("input", values);
        const missing = f.value == null ? inputs[0] : f.op === "between" && f.value2 == null ? inputs[1] : null;
        if (f.value == null || (f.op === "between" && f.value2 == null)) {
          if (missing?.dataset.picker) missing.setAttribute("aria-invalid", "true");
          missing?.focus();
          return;
        }
      }
      filters.push(f);
      close();
      renderToolbar();
      reload(true);
    });
    renderOps();
    positionPopover(anchor, pop);
    document.addEventListener("mousedown", outside, true);
  }

  // --- Schema dialogs ------------------------------------------------------------------
  function dialog(title: string, bodyHtml: string, submit: string, danger = false): HTMLDialogElement {
    const root = document.getElementById("dialog-root")!;
    root.innerHTML = `
      <dialog class="dialog" data-dialog aria-labelledby="grid-dialog-title">
        <form method="dialog" class="dialog__form">
          <div class="dialog__header">
            <h2 class="dialog__title" id="grid-dialog-title">${escapeHtml(title)}</h2>
            <button type="button" class="icon-btn" data-close aria-label="Close">${iconMarkup(iX)}</button>
          </div>
          <div class="dialog__body">${bodyHtml}<div class="form-error" role="alert" hidden></div></div>
          <div class="dialog__footer">
            <button type="button" class="btn btn--secondary" data-close>Cancel</button>
            <button type="submit" class="btn ${danger ? "btn--danger" : "btn--primary"}">${escapeHtml(submit)}</button>
          </div>
        </form>
      </dialog>`;
    openDialogs(root);
    return root.querySelector("dialog")!;
  }

  /** Sends a dialog's request once: its submit button is busy until the answer is there. */
  async function submitDialog(d: HTMLDialogElement, send: () => Promise<void>, nameField?: HTMLInputElement) {
    const el = d.querySelector<HTMLElement>(".form-error")!;
    await withBusy(d.querySelector<HTMLButtonElement>("button[type=submit]"), async () => {
      el.hidden = true;
      if (nameField) clearFieldError(nameField);
      try {
        await send();
      } catch (e) {
        // A name that is taken is said at the field.
        if (nameField && e instanceof HttpError && e.status === 409) fieldError(nameField, e.message);
        else dialogError(d, e);
      }
    });
  }

  function dialogError(d: HTMLDialogElement, e: unknown) {
    const el = d.querySelector<HTMLElement>(".form-error")!;
    el.textContent = e instanceof HttpError ? e.message : "Something went wrong. Please try again.";
    el.hidden = false;
  }

  async function addColumnDialog() {
    const kinds = Object.keys(KIND_LABELS);
    const d = dialog(
      "Add a column",
      `<div class="field">
         <label class="label" for="col-name">Name</label>
         <input class="input" id="col-name" name="name" required maxlength="100" autofocus autocomplete="off">
       </div>
       <div class="field">
         <span class="label" id="col-kind-label">Type</span>
         <div class="kind-grid" role="radiogroup" aria-labelledby="col-kind-label">
           ${kinds
             .map(
               (k, i) => `<label class="kind-option"><input type="radio" name="kind" value="${k}" ${i === 0 ? "checked" : ""}>
                 ${iconMarkup(KIND_ICONS[k], "icon icon--sm")}<span>${KIND_LABELS[k]}</span></label>`,
             )
             .join("")}
         </div>
       </div>
       <div class="field" data-target-field hidden>
         <label class="label" for="col-target-q">Table to link to</label>
         <input class="input" id="col-target-q" type="search" placeholder="Search tables" autocomplete="off">
         <div class="target-list" role="listbox" aria-label="Tables"></div>
       </div>`,
      "Add column",
    );
    const form = d.querySelector("form")!;
    const targetField = d.querySelector<HTMLElement>("[data-target-field]")!;
    const targetQ = d.querySelector<HTMLInputElement>("#col-target-q")!;
    const list = d.querySelector<HTMLElement>(".target-list")!;
    let tables: { id: string; name: string }[] = [];
    let target: string | null = null;
    const renderTargets = () => {
      const term = targetQ.value.trim().toLowerCase();
      const shown = tables.filter((t) => t.name.toLowerCase().includes(term));
      list.innerHTML = shown.length
        ? shown
            .map(
              (t) => `<button type="button" class="target-option${t.id === target ? " is-selected" : ""}" role="option"
                aria-selected="${t.id === target}" data-id="${t.id}">${iconMarkup(iTable, "icon icon--sm")}${escapeHtml(t.name || "Untitled")}</button>`,
            )
            .join("")
        : `<div class="faint target-list__empty">No tables found</div>`;
    };
    form.addEventListener("change", async (ev) => {
      const t = ev.target as HTMLInputElement;
      if (t.name !== "kind") return;
      targetField.hidden = t.value !== "relation";
      if (t.value === "relation" && !tables.length) {
        list.innerHTML = `<div class="faint target-list__empty">Loading…</div>`;
        try {
          tables = await request("GET", "/api/tables");
          renderTargets();
        } catch (e) {
          dialogError(d, e);
        }
      }
    });
    targetQ.addEventListener("input", renderTargets);
    list.addEventListener("click", (ev) => {
      const o = (ev.target as HTMLElement).closest<HTMLElement>(".target-option");
      if (!o) return;
      target = o.dataset.id!;
      renderTargets();
    });
    form.addEventListener("submit", async (ev) => {
      ev.preventDefault();
      const fd = new FormData(form);
      const kind = String(fd.get("kind"));
      if (kind === "relation" && !target) {
        dialogError(d, new HttpError(422, "Choose the table to link to"));
        return;
      }
      await submitDialog(
        d,
        async () => {
          await request("POST", `/api/tables/${tableId}/columns`, { name: String(fd.get("name") || ""), kind, target }, true);
          d.close();
          await rebuild();
        },
        d.querySelector<HTMLInputElement>("#col-name")!,
      );
    });
  }

  function renameColumn(c: Column) {
    const d = dialog(
      "Rename column",
      `<div class="field"><label class="label" for="col-rename">Name</label>
        <input class="input" id="col-rename" name="name" required maxlength="100" value="${escapeHtml(c.name)}" autofocus autocomplete="off"></div>`,
      "Rename",
    );
    const input = d.querySelector<HTMLInputElement>("input")!;
    input.select();
    d.querySelector("form")!.addEventListener("submit", async (ev) => {
      ev.preventDefault();
      await submitDialog(
        d,
        async () => {
          await request("PATCH", `/api/columns/${c.id}`, { name: input.value }, true);
          d.close();
          await rebuild();
        },
        input,
      );
    });
  }

  function deleteColumn(c: Column) {
    const d = dialog(
      `Delete “${c.name}”?`,
      `<p class="dialog__text">The column and its values are removed from every row. This cannot be undone.</p>`,
      "Delete column",
      true,
    );
    d.querySelector("form")!.addEventListener("submit", async (ev) => {
      ev.preventDefault();
      await submitDialog(d, async () => {
        await request("DELETE", `/api/columns/${c.id}`);
        d.close();
        toast(`Column “${c.name}” deleted`);
        await rebuild();
      });
    });
  }

  async function rebuild() {
    if (!(await loadSchema()) || !tab) return;
    if (sort && !colById(sort.col)) sort = null;
    filters = filters.filter((f) => colById(f.col));
    tab.setColumns(columnDefs());
    renderToolbar();
    reload();
  }

  // --- Live updates --------------------------------------------------------------------
  const refetching = new Set<string>();
  async function onRowEvent(id: string) {
    if (!tab || !schema || refetching.has(id)) return;
    refetching.add(id);
    try {
      const res = await fetch(`/api/tables/${tableId}/rows/${id}`, { credentials: "same-origin", headers: { Accept: "application/json" } });
      const existing = tab.getRow(id);
      if (res.status === 404) {
        if (existing) {
          void existing.delete();
          total = Math.max(0, total - 1);
          // Deleted, or no longer visible to this user: the schema says whether the table
          // may now be incomplete.
          await loadSchema();
          renderFooter();
        }
        return;
      }
      if (!res.ok) return;
      const data = toRow(await res.json(), schema.columns);
      if (existing) {
        // Leave a cell that is being edited alone.
        if (host.querySelector(".tabulator-editing")?.closest(".tabulator-row") === existing.getElement()) return;
        void existing.update(data);
      } else if (!filters.length && !q && !sort) {
        // A new row: show it at the end of the last page; filtered views reload instead.
        const max = (tab.getPageMax() as number) || 1;
        if (((tab.getPage() as number) || 1) === max) await tab.addRow(data, false);
        total += 1;
        renderFooter();
      } else reload();
    } finally {
      refetching.delete(id);
    }
  }

  let schemaTimer: number | undefined;
  const offLive = onLive((e: LiveEvent) => {
    if (destroyed) return;
    if (e.object === tableId) {
      clearTimeout(schemaTimer);
      schemaTimer = window.setTimeout(async () => {
        const before = JSON.stringify(schema?.columns);
        if (!(await loadSchema())) return;
        if (JSON.stringify(schema?.columns) !== before) {
          tab?.setColumns(columnDefs());
          renderToolbar();
          reload();
        }
      }, 200);
    } else if (e.container === tableId) {
      void onRowEvent(e.object);
    }
  });

  // After a gap in the event stream: schema and rows again, unless a cell is being edited.
  const offResync = onResync(() => {
    if (!destroyed && !host.querySelector(".tabulator-editing")) void rebuild();
  });

  // --- Events --------------------------------------------------------------------------
  let searchTimer: number | undefined;
  const onInput = (ev: Event) => {
    const t = ev.target as HTMLInputElement;
    if (!t.matches(".grid-search__input")) return;
    clearTimeout(searchTimer);
    searchTimer = window.setTimeout(() => {
      q = t.value;
      reload(true);
    }, 250);
  };
  const onClick = (ev: MouseEvent) => {
    const t = ev.target as HTMLElement;
    const open = t.closest<HTMLElement>(".grid-open");
    if (open && tab) {
      ev.preventDefault();
      ev.stopPropagation();
      const rowEl = open.closest<HTMLElement>(".tabulator-row");
      const row = tab.getRows().find((r: RowComponent) => r.getElement() === rowEl);
      if (row) openRow(row);
      return;
    }
    if (t.closest("[data-relation-link]") && !(ev.ctrlKey || ev.metaKey)) {
      // Relation chips navigate like any other link (htmx boost handles it).
      return;
    }
    const b = t.closest<HTMLElement>("[data-grid]");
    if (!b || b === host) return;
    switch (b.dataset.grid) {
      case "new":
        void newRow();
        break;
      case "filter":
        openFilter(b);
        break;
      case "unfilter":
        filters.splice(Number(b.dataset.index), 1);
        renderToolbar();
        reload(true);
        break;
      case "columns":
        showColumnsMenu(b);
        break;
      case "prev":
        void tab?.previousPage();
        break;
      case "next":
        void tab?.nextPage();
        break;
      case "retry":
        void start();
        break;
    }
  };
  // The "Open" control must not start editing the primary cell.
  const onMouseDown = (ev: MouseEvent) => {
    if ((ev.target as HTMLElement).closest(".grid-open")) {
      suppressEdit = true;
      ev.preventDefault();
      setTimeout(() => (suppressEdit = false), 400);
    }
  };
  host.addEventListener("input", onInput);
  host.addEventListener("click", onClick);
  host.addEventListener("mousedown", onMouseDown, true);

  // --- Start -----------------------------------------------------------------------------
  async function start() {
    loadError = false;
    if (!(await loadSchema()) || destroyed) return;
    host.innerHTML = "";
    host.append(toolbar, body, footer);
    renderToolbar();
    renderFooter();
    tab = new Tabulator(body, {
      columns: columnDefs(),
      index: "id",
      layout: "fitDataFill",
      height: "auto",
      maxHeight: "calc(100vh - 260px)",
      movableColumns: true,
      pagination: true,
      paginationMode: "remote",
      paginationSize: PAGE_SIZE,
      paginationElement: document.createElement("div"),
      sortMode: "remote",
      filterMode: "remote",
      ajaxURL: `/api/tables/${tableId}/rows`,
      ajaxRequestFunc: fetchRows,
      dataLoader: false,
      placeholder: placeholder,
      editTriggerEvent: "focus",
      columnHeaderVertAlign: "middle",
      rowHeight: 36,
      renderVertical: "basic",
    } as any);
    tab.on("cellEdited", (cell: CellComponent) => {
      const col = colById(Number(cell.getField().slice(1)));
      if (!col) return;
      void save(cell.getRow(), col, cell.getValue(), () => cell.restoreOldValue());
    });
    tab.on("columnResized", rememberLayout);
    tab.on("columnMoved", rememberLayout);
    tab.on("pageLoaded", () => renderFooter());
    tab.on("dataLoadError", () => {
      if (!loadError) toast("The rows could not be loaded", { kind: "error" });
    });
  }

  void start();

  return {
    el: host,
    destroy() {
      destroyed = true;
      offLive();
      offResync();
      closeRelationPicker();
      closeDatePicker();
      document.querySelector(".filter-popover")?.remove();
      host.removeEventListener("input", onInput);
      host.removeEventListener("click", onClick);
      host.removeEventListener("mousedown", onMouseDown, true);
      try {
        tab?.destroy();
      } catch {
        /* ignore */
      }
      tab = null;
    },
  };
}

