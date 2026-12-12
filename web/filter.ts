// Filters of a row source: the conditions each kind of column has, the popover that adds
// one, and the chip that shows one. Shared by the grid and the other view renderers.

import { closeDatePicker, attachDatePicker } from "./datepicker";
import {
  OPS,
  buildFilter,
  chipText,
  choiceLabel,
  choiceValue,
  filtersFromConfig,
  filtersToConfig,
  TAGS_COLUMN,
  stateColumn,
  valueControl,
  type Filter,
  type FilterColumn,
} from "./logic/filters";
import { openRelationPicker, type RelationValue } from "./relation";
import { openTagPicker, type Tag } from "./tags";
import { $$, escapeHtml, iconMarkup, positionPopover } from "./ui";
import iX from "./icons/x.svg";

export { OPS, TAGS_COLUMN, filtersFromConfig, filtersToConfig, stateColumn, type Filter, type FilterColumn };

export function filterChip(f: Filter, i: number, columns: FilterColumn[], removable = true): string {
  const chip = chipText(f, columns);
  if (!chip) return "";
  return `<span class="chip chip--filter">${escapeHtml(chip.name)} <span class="faint">${escapeHtml(chip.op)}</span> ${escapeHtml(chip.value)}
    ${removable ? `<button type="button" class="chip__remove" data-unfilter="${i}" aria-label="Remove filter">${iconMarkup(iX, "icon icon--sm")}</button>` : ""}</span>`;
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
  preset?: number | "state" | "tags",
) {
  document.querySelector(".filter-popover")?.remove();
  const cols = all.filter((c) => OPS[c.kind]?.length);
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
  let relationPick: RelationValue[] = [];
  let tagPick: Tag[] = [];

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
    relationPick = [];
    tagPick = [];
    const control = valueControl(c, op);
    if (control === "none") values.innerHTML = "";
    else if (control === "boolean")
      values.innerHTML = `<select class="select select--sm" name="value" aria-label="Value"><option value="true">Checked</option><option value="false">Unchecked</option></select>`;
    else if (control === "choice")
      values.innerHTML = `<select class="select select--sm filter-choice" name="value" aria-label="Value">${(c.choices ?? [])
        .map((s) => `<option value="${escapeHtml(String(choiceValue(s)))}">${escapeHtml(choiceLabel(s))}</option>`)
        .join("")}</select>`;
    else if (control === "relation")
      values.innerHTML = `<button type="button" class="btn btn--secondary btn--sm filter-relation" data-pick>Choose…</button>`;
    else if (control === "tags")
      values.innerHTML = `<button type="button" class="btn btn--secondary btn--sm filter-relation" data-pick-tags aria-haspopup="dialog">Choose tags…</button>`;
    else if (control === "between") values.innerHTML = inputFor(c, "value") + `<span class="faint">and</span>` + inputFor(c, "value2");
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
    // (The tag picker is a relation popover too.)
  };
  colSel.addEventListener("change", renderOps);
  opSel.addEventListener("change", renderValues);
  pop.addEventListener("click", (ev) => {
    const t = ev.target as HTMLElement;
    if (t.closest("[data-cancel]")) close();
    const tags = t.closest<HTMLElement>("[data-pick-tags]");
    if (tags) {
      openTagPicker(tags, {
        chosen: tagPick,
        onChange: (v) => {
          tagPick = v;
          tags.textContent = v.length ? v.map((x) => x.name).join(", ") : "Choose tags…";
        },
        onClose: () => tags.focus(),
      });
    }
    const pick = t.closest<HTMLElement>("[data-pick]");
    if (pick) {
      // Several rows can be named, whatever the column holds: "any of" and "all of".
      openRelationPicker(pick, source, current().id as number, relationPick, {
        multi: true,
        people: current().people,
        targetName: current().target_name,
        onChange: (v) => {
          relationPick = v;
          pick.textContent = v.length ? v.map((x) => x.title || "Untitled").join(", ") : "Choose…";
          pick.focus();
        },
        onClose: () => pick.focus(),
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
    const fd = new FormData(pop);
    const built = buildFilter(c, opSel.value, { value: fd.get("value"), value2: fd.get("value2"), relation: relationPick, tags: tagPick });
    if ("missing" in built) {
      // Dates are typed or picked as text; anything that is not a date is refused here.
      const missing = $$<HTMLInputElement>("input, [data-pick], [data-pick-tags], select", values)[built.missing];
      if (missing?.dataset.picker) missing.setAttribute("aria-invalid", "true");
      missing?.focus();
      return;
    }
    const f: Filter = built.filter;
    close();
    apply(f);
  });
  renderOps();
  positionPopover(anchor, pop);
  document.addEventListener("mousedown", outside, true);
}
