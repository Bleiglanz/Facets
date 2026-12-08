// Filters of a row source: the conditions each kind of column has, the popover that adds
// one, and the chip that shows one. Shared by the grid and the other view renderers.

import { closeDatePicker, attachDatePicker, parseTyped } from "./datepicker";
import { openRelationPicker, type RelationValue } from "./relation";
import { $$, escapeHtml, iconMarkup, positionPopover } from "./ui";
import iX from "./icons/x.svg";

/** A column of the catalog, or the pseudo-column "state". */
export interface FilterColumn {
  id: number | "state";
  name: string;
  kind: string;
  file?: boolean;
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

/** Filters as they are written in a view's configuration, and back. */
export function filtersToConfig(filters: Filter[]): Record<string, unknown>[] {
  return filters.map((f) => {
    const o: Record<string, unknown> = { column: f.col, op: f.op };
    if (f.value !== undefined && f.value !== null) o.value = f.value;
    if (f.value2 !== undefined && f.value2 !== null) o.value2 = f.value2;
    if (f.label) o.label = f.label;
    return o;
  });
}

export function filtersFromConfig(raw: unknown): Filter[] {
  if (!Array.isArray(raw)) return [];
  return raw.map((f: any) => ({ col: f.column ?? f.col, op: f.op, value: f.value, value2: f.value2, label: f.label }));
}

export function filterChip(f: Filter, i: number, columns: FilterColumn[], removable = true): string {
  const c = columns.find((x) => x.id === f.col);
  if (!c) return "";
  const op = OPS[c.kind]?.find((o) => o[0] === f.op)?.[1] ?? f.op;
  let val = "";
  if (f.op === "between") val = `${f.value ?? ""} – ${f.value2 ?? ""}`;
  else if (f.op !== "empty") {
    if (c.kind === "relation") val = f.label ?? (f.value ? "a row" : "empty");
    else if (c.kind === "boolean") val = f.value ? "checked" : "unchecked";
    else val = String(f.value ?? "");
  }
  return `<span class="chip chip--filter">${escapeHtml(c.name)} <span class="faint">${escapeHtml(op)}</span> ${escapeHtml(val)}
    ${removable ? `<button type="button" class="chip__remove" data-unfilter="${i}" aria-label="Remove filter">${iconMarkup(iX, "icon icon--sm")}</button>` : ""}</span>`;
}

/** The typed value of a filter field, as the API takes it. */
function typedValue(c: FilterColumn, v: unknown): unknown {
  if (v == null || v === "") return null;
  switch (c.kind) {
    case "integer":
    case "numeric": {
      const n = Number(v);
      return Number.isFinite(n) ? n : null;
    }
    case "timestamp": {
      const d = new Date(String(v));
      return Number.isNaN(d.getTime()) ? null : d.toISOString();
    }
    default:
      return v;
  }
}

/**
 * Opens the popover that adds a filter. `source` is the table (or space) whose lookup
 * serves relation values.
 */
export function openFilterPopover(
  anchor: HTMLElement,
  source: string,
  all: FilterColumn[],
  apply: (f: Filter) => void,
  preset?: number | "state",
) {
  document.querySelector(".filter-popover")?.remove();
  const cols = all.filter((c) => !c.file);
  if (!cols.length) return;
  const pop = document.createElement("form");
  pop.className = "popover filter-popover";
  pop.setAttribute("role", "dialog");
  pop.setAttribute("aria-label", "Add a filter");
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
  const current = () => cols.find((c) => String(c.id) === colSel.value)!;
  let relationPick: RelationValue | null = null;

  const inputFor = (c: FilterColumn, name: string) => {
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
    const c = current();
    const op = opSel.value;
    relationPick = null;
    if (op === "empty") values.innerHTML = "";
    else if (c.kind === "boolean")
      values.innerHTML = `<select class="select select--sm" name="value" aria-label="Value"><option value="true">Checked</option><option value="false">Unchecked</option></select>`;
    else if (c.kind === "state" || (c.kind === "text" && c.choices?.length && op === "equals"))
      values.innerHTML = `<select class="select select--sm filter-choice" name="value" aria-label="Value">${(c.choices ?? [])
        .map((s) => `<option value="${escapeHtml(s)}">${escapeHtml(s)}</option>`)
        .join("")}</select>`;
    else if (c.kind === "relation")
      values.innerHTML = `<button type="button" class="btn btn--secondary btn--sm filter-relation" data-pick>Choose…</button>`;
    else if (op === "between") values.innerHTML = inputFor(c, "value") + `<span class="faint">and</span>` + inputFor(c, "value2");
    else values.innerHTML = inputFor(c, "value");
    for (const input of $$<HTMLInputElement>("[data-picker]", values)) {
      // Enter applies the filter, as in the other value fields.
      attachDatePicker(input, { time: input.dataset.picker === "time", commit: () => {}, enter: () => pop.requestSubmit(), anchor: pop });
    }
    values.querySelector<HTMLElement>("input, select, button")?.focus();
  };
  const renderOps = () => {
    opSel.innerHTML = (OPS[current().kind] ?? []).map(([v, l]) => `<option value="${v}">${escapeHtml(l)}</option>`).join("");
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
      openRelationPicker(pick, source, current().id as number, null, (v) => {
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
    const c = current();
    const f: Filter = { col: c.id, op: opSel.value };
    const fd = new FormData(pop);
    const v = fd.get("value");
    const v2 = fd.get("value2");
    if (c.kind === "boolean") f.value = v === "true";
    else if (c.kind === "state") f.value = String(v ?? "");
    else if (c.kind === "relation") {
      f.value = relationPick?.id ?? null;
      f.label = relationPick ? relationPick.title || "Untitled" : "empty";
    } else if (f.op !== "empty") {
      // Dates are typed or picked as text; anything that is not a date is refused here.
      const typed = (x: FormDataEntryValue | null) =>
        c.kind === "date" || c.kind === "timestamp" ? (parseTyped(String(x ?? ""), c.kind === "timestamp") ?? null) : x;
      f.value = typedValue(c, typed(v));
      if (f.op === "between") f.value2 = typedValue(c, typed(v2));
      const inputs = $$<HTMLInputElement>("input", values);
      const missing = f.value == null ? inputs[0] : f.op === "between" && f.value2 == null ? inputs[1] : null;
      if (f.value == null || (f.op === "between" && f.value2 == null)) {
        if (missing?.dataset.picker) missing.setAttribute("aria-invalid", "true");
        missing?.focus();
        return;
      }
    }
    close();
    apply(f);
  });
  renderOps();
  positionPopover(anchor, pop);
  document.addEventListener("mousedown", outside, true);
}
