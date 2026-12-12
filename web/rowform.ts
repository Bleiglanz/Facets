// The property list of a row (row page and side panel): inline editors that save each
// change at once, a relation picker, the title as the primary column, and live refresh.

import { $$, HttpError, iconMarkup, request, toastError } from "./ui";
import iPlus from "./icons/plus.svg";
import iPencil from "./icons/pencil.svg";
import { choiceChip, openChoicePicker, type Choice } from "./choice";
import { onLive, onResync } from "./live";
import { applyTitle } from "./tree";
import { openRelationPicker, relationChips, toLocalInput, type RelationValue } from "./relation";
import { attachDatePicker, parseTyped, toDisplay } from "./datepicker";

interface RowData {
  id: string;
  cells: Record<string, unknown>;
  relations: Record<string, RelationValue[] | null>;
}

function parse<T>(json: string | undefined, fallback: T): T {
  try {
    return json ? (JSON.parse(json) as T) : fallback;
  } catch {
    return fallback;
  }
}

function formOf(el: Element): HTMLElement | null {
  return el.closest<HTMLElement>("[data-rowform]");
}

function editable(form: HTMLElement): boolean {
  return form.dataset.editable === "true";
}

function inputValue(input: HTMLInputElement): unknown {
  const kind = input.dataset.kind;
  if (kind === "boolean") return input.checked;
  const v = input.value.trim();
  if (v === "") return null;
  if (kind === "integer" || kind === "numeric") return Number(v.replace(/,/g, ""));
  if (kind === "timestamp") {
    const local = parseTyped(v, true);
    const d = new Date(local ?? v);
    return isNaN(d.getTime()) ? v : d.toISOString();
  }
  if (kind === "date") return parseTyped(v, false) ?? v;
  return input.value;
}

const isNumber = (input: HTMLInputElement) => input.dataset.kind === "integer" || input.dataset.kind === "numeric";

/** Numbers read like the grid ("48,000") and are edited raw. */
function showNumber(input: HTMLInputElement, raw: string) {
  input.dataset.value = raw;
  const n = Number(raw);
  input.value = raw === "" || !isFinite(n) || input === document.activeElement ? raw : n.toLocaleString(undefined, { maximumFractionDigits: 20 });
}

async function patch(form: HTMLElement, values: Record<string, unknown>): Promise<RowData | null> {
  try {
    const fresh: RowData = await request("PATCH", `/api/tables/${form.dataset.table}/rows/${form.dataset.row}`, values, true);
    form.classList.remove("has-error");
    return fresh;
  } catch (e) {
    toastError(e);
    if (e instanceof HttpError && e.status !== 0) await refresh(form);
    return null;
  }
}

/** Writes server values into the inputs that do not have focus. */
function fill(form: HTMLElement, row: RowData) {
  for (const input of $$<HTMLInputElement>("input[data-col]", form)) {
    if (input === document.activeElement) continue;
    const v = row.cells[input.dataset.col!];
    if (input.dataset.kind === "boolean") input.checked = v === true;
    else if (input.dataset.kind === "timestamp") input.value = v ? toDisplay(toLocalInput(String(v))) : "";
    else if (isNumber(input)) showNumber(input, v == null ? "" : String(v));
    else input.value = v == null ? "" : String(v);
    input.dataset.saved = isNumber(input) ? input.dataset.value! : input.value;
  }
  for (const picker of $$<HTMLElement>("[data-choice]", form)) {
    const v = row.cells[picker.dataset.col!];
    const btn = picker.querySelector<HTMLElement>(".choice-picker__value")!;
    const chosen = parse<Choice[]>(picker.dataset.choices, []).find((c) => c.id === Number(v)) ?? null;
    if (v != null && !chosen) continue; // an option made since the page was drawn
    if (chosen) btn.dataset.value = String(chosen.id);
    else delete btn.dataset.value;
    btn.innerHTML = choiceChip(chosen) || `<span class="faint">Empty</span>`;
  }
  for (const picker of $$<HTMLElement>("[data-relation]", form)) {
    const values = row.relations[picker.dataset.col!] ?? [];
    picker.dataset.values = JSON.stringify(values);
    const isFile = picker.hasAttribute("data-file-col");
    picker.querySelector<HTMLElement>(".relation-picker__chips")!.innerHTML = relationChips(values, isFile ? null : (picker.dataset.target ?? null), isFile);
    const btn = picker.querySelector<HTMLButtonElement>(".relation-picker__value")!;
    btn.innerHTML = !values.length ? `<span class="faint">Empty</span>` : btn.disabled ? "" : iconMarkup(picker.hasAttribute("data-multi") ? iPlus : iPencil);
  }
  const title = form.querySelector<HTMLTextAreaElement>("textarea[data-row-title]");
  // Not while it has focus, and not while what was typed is still waiting to be saved.
  if (title && title !== document.activeElement && !unsavedTitles.has(title)) {
    const v = row.cells[title.dataset.col!];
    title.value = v == null ? "" : String(v);
    title.dispatchEvent(new Event("autosize"));
  }
  showTitle(form, title?.value ?? "");
}

/** The row's title in the breadcrumb and the document title (the panel shows it once, in the form). */
function showTitle(form: HTMLElement, value: string) {
  applyTitle(form.dataset.row!, value);
}

async function refresh(form: HTMLElement) {
  try {
    const res = await fetch(`/api/tables/${form.dataset.table}/rows/${form.dataset.row}`, {
      credentials: "same-origin",
      headers: { Accept: "application/json" },
    });
    if (res.status === 404) {
      form.classList.add("is-gone");
      for (const el of $$<HTMLInputElement | HTMLButtonElement | HTMLTextAreaElement>("input, button, textarea", form)) el.disabled = true;
      return;
    }
    if (res.ok) fill(form, await res.json());
  } catch {
    /* the live stream reports connection trouble */
  }
}

/** Prepares forms in `root` (initial values that need the browser's time zone). */
export function initRowForms(root: ParentNode) {
  for (const form of $$<HTMLElement>("[data-rowform]", root)) {
    for (const input of $$<HTMLInputElement>("input[data-kind=timestamp]", form)) {
      if (input.dataset.value) input.value = toDisplay(toLocalInput(input.dataset.value));
    }
    // Dates are typed or picked from the calendar popover; a finished value is a change.
    for (const input of $$<HTMLInputElement>("input[data-picker]", form)) {
      if (input.readOnly || input.dataset.pickerOn) continue;
      input.dataset.pickerOn = "1";
      attachDatePicker(input, {
        time: input.dataset.picker === "time",
        commit: () => input.dispatchEvent(new Event("change", { bubbles: true })),
        cancel: () => {
          input.value = input.dataset.saved ?? "";
          input.removeAttribute("aria-invalid");
        },
      });
    }
    for (const input of $$<HTMLInputElement>("input[data-col]", form)) {
      if (isNumber(input)) showNumber(input, input.dataset.value ?? "");
      input.dataset.saved = isNumber(input) ? input.dataset.value! : input.value;
    }
    const title = form.querySelector<HTMLTextAreaElement>("textarea[data-row-title]");
    if (title) {
      title.style.height = "auto";
      title.style.height = title.scrollHeight + "px";
      title.addEventListener("autosize", () => {
        title.style.height = "auto";
        title.style.height = title.scrollHeight + "px";
      });
      showTitle(form, title.value);
    }
  }
}

const titleTimers = new WeakMap<HTMLElement, number>();
const unsavedTitles = new WeakSet<HTMLElement>();

export function initRowFormEvents() {
  document.addEventListener("change", async (ev) => {
    const input = ev.target as HTMLInputElement;
    if (!input.matches?.("[data-rowform] input[data-col]")) return;
    const form = formOf(input)!;
    if (!editable(form)) return;
    const current = isNumber(input) ? input.value.replace(/,/g, "").trim() : input.value;
    if (input.dataset.kind !== "boolean" && current === input.dataset.saved) return;
    if (input.validity && !input.validity.valid) {
      input.setAttribute("aria-invalid", "true");
      return;
    }
    input.removeAttribute("aria-invalid");
    const fresh = await patch(form, { [input.dataset.col!]: inputValue(input) });
    if (!fresh) return;
    // `fill` leaves the focused input alone; what was just saved is its saved value.
    if (input === document.activeElement && !isNumber(input)) input.dataset.saved = current;
    fill(form, fresh);
  });

  // A choice (the priority of a ticket, a select column) is saved when it is made.
  document.addEventListener("click", (ev) => {
    const btn = (ev.target as HTMLElement).closest<HTMLButtonElement>("[data-rowform] .choice-picker__value");
    if (!btn || btn.disabled) return;
    ev.preventDefault();
    const form = formOf(btn)!;
    if (!editable(form)) return;
    const picker = btn.closest<HTMLElement>("[data-choice]")!;
    const value = btn.dataset.value ? Number(btn.dataset.value) : null;
    openChoicePicker(
      btn,
      parse<Choice[]>(picker.dataset.choices, []),
      value,
      async (id) => {
        btn.focus();
        if (id === value) return;
        const fresh = await patch(form, { [picker.dataset.col!]: id });
        if (fresh) fill(form, fresh);
      },
      () => btn.focus(),
    );
  });

  // Numbers: raw while editing, grouped otherwise.
  document.addEventListener("focusin", (ev) => {
    const input = ev.target as HTMLInputElement;
    if (input.matches?.("[data-rowform] input[data-col]") && isNumber(input) && !input.readOnly) {
      input.value = input.dataset.value ?? input.value;
    }
  });
  document.addEventListener("focusout", (ev) => {
    const input = ev.target as HTMLInputElement;
    if (!input.matches?.("[data-rowform] input[data-col]") || !isNumber(input)) return;
    // After the change handler: show the saved value, grouped.
    setTimeout(() => {
      if (input !== document.activeElement && !input.matches(":invalid")) showNumber(input, input.value.replace(/,/g, "").trim());
    });
  });

  // Text and numbers also save on Enter.
  document.addEventListener("keydown", (ev) => {
    const input = ev.target as HTMLElement;
    if (ev.key === "Enter" && input.matches?.("[data-rowform] input[data-col]")) {
      ev.preventDefault();
      (input as HTMLInputElement).blur();
    }
    if (ev.key === "Enter" && input.matches?.("[data-rowform] textarea[data-row-title]")) {
      ev.preventDefault();
      const next = formOf(input)?.querySelector<HTMLElement>(".props input:not([readonly]), .props button:not([disabled]), .ProseMirror");
      next?.focus();
    }
  });

  // The title is the primary column; saved after a pause.
  document.addEventListener("input", (ev) => {
    const t = ev.target as HTMLTextAreaElement;
    if (!t.matches?.("[data-rowform] textarea[data-row-title]")) return;
    const form = formOf(t)!;
    t.dispatchEvent(new Event("autosize"));
    showTitle(form, t.value);
    clearTimeout(titleTimers.get(t));
    unsavedTitles.add(t);
    titleTimers.set(
      t,
      window.setTimeout(async () => {
        const value = t.value.replace(/\s*\n\s*/g, " ");
        unsavedTitles.delete(t);
        await patch(form, { [t.dataset.col!]: value });
      }, 600),
    );
  });

  document.addEventListener("click", (ev) => {
    const btn = (ev.target as HTMLElement).closest<HTMLButtonElement>("[data-rowform] .relation-picker__value");
    if (!btn || btn.disabled) return;
    ev.preventDefault();
    const form = formOf(btn)!;
    const picker = btn.closest<HTMLElement>("[data-relation]")!;
    openRelationPicker(btn, form.dataset.table!, picker.dataset.col!, parse<RelationValue[]>(picker.dataset.values, []), {
      multi: picker.hasAttribute("data-multi"),
      file: picker.hasAttribute("data-file-col") ? { row: form.dataset.row! } : null,
      people: picker.hasAttribute("data-people"),
      targetName: picker.dataset.targetName,
      onChange: async (values) => {
        const fresh = await patch(form, { [picker.dataset.col!]: values.map((v) => v.id) });
        if (fresh) fill(form, fresh);
        btn.focus();
      },
      onClose: () => btn.focus(),
    });
  });

  onLive((e) => {
    for (const form of $$<HTMLElement>("[data-rowform]")) {
      if (form.dataset.row === e.object) void refresh(form);
    }
  });
  onResync(() => {
    for (const form of $$<HTMLElement>("[data-rowform]")) void refresh(form);
  });
}
