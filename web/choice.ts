// Select columns: an option as a coloured chip, the dropdown that picks one, and the
// editor of a column's options (add, rename, recolour, reorder, remove).

import type Sortable from "sortablejs";
import { $$, HttpError, escapeHtml, iconMarkup, openDialogs, positionPopover, request, toastError } from "./ui";
import { CHOICE_COLORS, moveTarget, type CellChoice } from "./logic/cells";
import iCheck from "./icons/check.svg";
import iGrip from "./icons/grip-vertical.svg";
import iPlus from "./icons/plus.svg";
import iTrash from "./icons/trash-2.svg";
import iX from "./icons/x.svg";

export type Choice = CellChoice;

const COLOR_NAMES: Record<string, string> = {
  gray: "Grey",
  blue: "Blue",
  green: "Green",
  amber: "Amber",
  red: "Red",
  purple: "Purple",
  pink: "Pink",
  teal: "Teal",
};

const colorOf = (c: string) => ((CHOICE_COLORS as readonly string[]).includes(c) ? c : "gray");

/** An option as a chip in its colour; nothing for no option. */
export function choiceChip(c: Choice | null | undefined): string {
  return c ? `<span class="chip chip--tag" data-color="${colorOf(c.color)}">${escapeHtml(c.label)}</span>` : "";
}

let current: { el: HTMLElement; close: (picked: boolean) => void } | null = null;

export function closeChoicePicker() {
  current?.close(false);
}

/**
 * Opens the dropdown under `anchor`: "Empty", then the options in their order. `onPick`
 * receives the id of the option, or null for "Empty"; `onClose` runs when it closes
 * without a choice.
 */
export function openChoicePicker(
  anchor: HTMLElement,
  choices: Choice[],
  value: number | null,
  onPick: (id: number | null) => void,
  onClose: () => void = () => {},
) {
  closeChoicePicker();
  const el = document.createElement("div");
  el.className = "popover choice-popover";
  el.setAttribute("role", "listbox");
  el.setAttribute("aria-label", "Choose an option");
  el.tabIndex = -1;
  const option = (id: string, inner: string, selected: boolean) =>
    `<button type="button" class="choice-option${selected ? " is-selected" : ""}" role="option" aria-selected="${selected}" data-id="${id}" tabindex="-1">${inner}${
      selected ? iconMarkup(iCheck, "icon icon--sm choice-option__check") : ""
    }</button>`;
  el.innerHTML =
    option("", `<span class="faint">Empty</span>`, value == null) + choices.map((c) => option(String(c.id), choiceChip(c), c.id === value)).join("");
  document.body.appendChild(el);
  const options = () => $$<HTMLElement>(".choice-option", el);
  let active = Math.max(
    0,
    options().findIndex((o) => o.classList.contains("is-selected")),
  );

  const close = (picked: boolean) => {
    if (current?.el !== el) return;
    current = null;
    el.remove();
    document.removeEventListener("mousedown", outside, true);
    if (!picked) onClose();
  };
  const outside = (ev: MouseEvent) => {
    if (!el.contains(ev.target as Node)) close(false);
  };
  current = { el, close };
  const highlight = (i: number) => {
    const opts = options();
    active = (i + opts.length) % opts.length;
    opts.forEach((o, j) => o.classList.toggle("is-active", j === active));
    opts[active].focus({ preventScroll: true });
    opts[active].scrollIntoView({ block: "nearest" });
  };
  const choose = (o: HTMLElement) => {
    close(true);
    onPick(o.dataset.id ? Number(o.dataset.id) : null);
  };
  el.addEventListener("keydown", (ev) => {
    if (ev.key === "ArrowDown") highlight(active + 1);
    else if (ev.key === "ArrowUp") highlight(active - 1);
    else if (ev.key === "Home") highlight(0);
    else if (ev.key === "End") highlight(options().length - 1);
    else if (ev.key === "Enter" || ev.key === " ") choose(options()[active]);
    else if (ev.key === "Escape" || ev.key === "Tab") close(false);
    else if (ev.key.length === 1) {
      // A letter goes to the next option that starts with it.
      const opts = options();
      const k = ev.key.toLowerCase();
      const from = active + 1;
      const hit = opts.findIndex((_, j) => (opts[(from + j) % opts.length].textContent ?? "").trim().toLowerCase().startsWith(k));
      if (hit >= 0) highlight(from + hit);
    } else return;
    ev.preventDefault();
    ev.stopPropagation();
  });
  el.addEventListener("click", (ev) => {
    const o = (ev.target as HTMLElement).closest<HTMLElement>(".choice-option");
    if (o) choose(o);
  });
  document.addEventListener("mousedown", outside, true);
  positionPopover(anchor, el);
  highlight(active);
}

// ---------------------------------------------------------------------------
// The options of a column
// ---------------------------------------------------------------------------

/** An option being edited; one that is not stored yet has no id. */
export interface DraftChoice {
  id?: number;
  label: string;
  color: string;
}

export interface OptionsEditor {
  /** The options as they stand, without blank ones. */
  get(): DraftChoice[];
  destroy(): void;
}

/**
 * Fills `host` with the editor. Without `column` the options are a draft that the caller
 * reads with `get()` (a column that is being created); with it, every change is stored at
 * once and `changed` runs after each.
 */
export function optionsEditor(host: HTMLElement, initial: DraftChoice[], column?: number, changed: () => void = () => {}): OptionsEditor {
  let items: DraftChoice[] = initial.map((c) => ({ ...c }));
  let sortable: Sortable | null = null;
  host.classList.add("options-editor");
  host.innerHTML = `<div class="options-editor__list" role="list" aria-label="Options"></div>
    <div class="options-editor__empty faint" hidden>No options yet</div>
    <button type="button" class="btn btn--ghost btn--sm options-editor__add" data-add>${iconMarkup(iPlus)}Add an option</button>`;
  const list = host.querySelector<HTMLElement>(".options-editor__list")!;
  const empty = host.querySelector<HTMLElement>(".options-editor__empty")!;

  const swatches = (color: string) =>
    CHOICE_COLORS.map(
      (c) =>
        `<button type="button" class="swatch${c === color ? " is-selected" : ""}" data-color="${c}" role="radio" aria-checked="${c === color}" aria-label="${COLOR_NAMES[c]}" data-tooltip="${COLOR_NAMES[c]}" tabindex="${c === color ? 0 : -1}"></button>`,
    ).join("");
  const draw = (focus?: number) => {
    list.innerHTML = items
      .map(
        (c, i) => `<div class="option-row" role="listitem" data-index="${i}">
          <button type="button" class="option-row__grip" aria-label="Move ${escapeHtml(c.label || "option")}: Alt with the up and down arrow keys" data-tooltip="Drag to reorder">${iconMarkup(iGrip, "icon icon--sm")}</button>
          <input class="input input--sm option-row__label" type="text" maxlength="80" value="${escapeHtml(c.label)}" placeholder="Option" aria-label="Name of option ${i + 1}" autocomplete="off">
          <div class="option-row__colors" role="radiogroup" aria-label="Colour of ${escapeHtml(c.label || "option")}">${swatches(colorOf(c.color))}</div>
          <button type="button" class="icon-btn icon-btn--xs option-row__remove" aria-label="Remove ${escapeHtml(c.label || "option")}" data-tooltip="Remove">${iconMarkup(iTrash, "icon icon--sm")}</button>
        </div>`,
      )
      .join("");
    empty.hidden = items.length > 0;
    if (focus !== undefined) $$<HTMLInputElement>(".option-row__label", list)[focus]?.focus();
  };
  const fail = (e: unknown) => {
    toastError(e);
    // The dialog shows what is stored: a refused change is taken back.
    if (column !== undefined && e instanceof HttpError) void reload();
  };
  const reload = async () => {
    try {
      items = await request("GET", `/api/columns/${column}/choices`);
      draw();
    } catch {
      /* what is shown stays */
    }
  };
  const store = async (run: () => Promise<unknown>) => {
    if (column === undefined) return true;
    try {
      await run();
      changed();
      return true;
    } catch (e) {
      fail(e);
      return false;
    }
  };
  const indexOf = (el: Element) => Number(el.closest<HTMLElement>(".option-row")!.dataset.index);

  const add = async () => {
    // Each new option takes the next colour, so that a fresh list is not all grey.
    const color = CHOICE_COLORS[items.length % CHOICE_COLORS.length];
    if (column === undefined) {
      items.push({ label: "", color });
      draw(items.length - 1);
      return;
    }
    const label = nextName(items);
    try {
      const made: DraftChoice = await request("POST", `/api/columns/${column}/choices`, { label, color }, true);
      items.push(made);
      changed();
      draw(items.length - 1);
      $$<HTMLInputElement>(".option-row__label", list)[items.length - 1]?.select();
    } catch (e) {
      fail(e);
    }
  };
  const move = async (from: number, to: number, focusGrip = false) => {
    const next = moveTarget(items, from, to);
    if (next === items) return;
    items = next;
    draw();
    if (focusGrip) $$<HTMLElement>(".option-row__grip", list)[to]?.focus();
    await store(() => request("POST", `/api/columns/${column}/choices/order`, { order: items.map((c) => c.id) }, true));
  };

  host.addEventListener("click", (ev) => {
    const t = ev.target as HTMLElement;
    if (t.closest("[data-add]")) {
      void add();
      return;
    }
    const sw = t.closest<HTMLElement>(".swatch");
    if (sw) {
      const i = indexOf(sw);
      const c = items[i];
      if (c.color === sw.dataset.color) return;
      c.color = sw.dataset.color!;
      for (const s of $$<HTMLElement>(".swatch", sw.parentElement!)) {
        const on = s === sw;
        s.classList.toggle("is-selected", on);
        s.setAttribute("aria-checked", String(on));
        s.tabIndex = on ? 0 : -1;
      }
      void store(() => request("PATCH", `/api/choices/${c.id}`, { label: c.label, color: c.color }, true));
      return;
    }
    const rm = t.closest<HTMLElement>(".option-row__remove");
    if (rm) {
      const i = indexOf(rm);
      const c = items[i];
      void (async () => {
        // An option that rows still hold is refused by the server, which says how many.
        if (!(await store(() => request("DELETE", `/api/choices/${c.id}`)))) return;
        items.splice(i, 1);
        draw();
        ($$<HTMLElement>(".option-row__label", list)[Math.min(i, items.length - 1)] ?? host.querySelector<HTMLElement>("[data-add]"))?.focus();
      })();
    }
  });
  host.addEventListener("change", (ev) => {
    const input = ev.target as HTMLInputElement;
    if (!input.matches(".option-row__label")) return;
    const c = items[indexOf(input)];
    const label = input.value.trim();
    if (column !== undefined && !label) {
      // A stored option keeps a name.
      input.value = c.label;
      return;
    }
    if (label === c.label) return;
    c.label = label;
    void store(() => request("PATCH", `/api/choices/${c.id}`, { label: c.label, color: c.color }, true));
  });
  host.addEventListener("input", (ev) => {
    const input = ev.target as HTMLInputElement;
    if (column === undefined && input.matches(".option-row__label")) items[indexOf(input)].label = input.value;
  });
  host.addEventListener("keydown", (ev) => {
    const t = ev.target as HTMLElement;
    if (t.matches(".option-row__label") && ev.key === "Enter") {
      // Enter moves on: to the next option, or to a new one after the last.
      ev.preventDefault();
      ev.stopPropagation();
      const i = indexOf(t);
      (t as HTMLInputElement).blur();
      const inputs = $$<HTMLInputElement>(".option-row__label", list);
      if (inputs[i + 1]) inputs[i + 1].focus();
      else if ((t as HTMLInputElement).value.trim()) void add();
      return;
    }
    if (t.matches(".option-row__grip") && ev.altKey && (ev.key === "ArrowUp" || ev.key === "ArrowDown")) {
      ev.preventDefault();
      const i = indexOf(t);
      void move(i, i + (ev.key === "ArrowUp" ? -1 : 1), true);
      return;
    }
    if (t.matches(".swatch") && (ev.key === "ArrowLeft" || ev.key === "ArrowRight")) {
      ev.preventDefault();
      const all = $$<HTMLElement>(".swatch", t.parentElement!);
      const next = all[(all.indexOf(t) + (ev.key === "ArrowRight" ? 1 : all.length - 1)) % all.length];
      next.focus();
      next.click();
    }
  });
  void import("sortablejs").then(({ default: SortableJs }) => {
    if (!host.isConnected) return;
    sortable = SortableJs.create(list, {
      animation: 120,
      handle: ".option-row__grip",
      draggable: ".option-row",
      ghostClass: "is-ghost",
      onEnd: (ev) => {
        if (ev.oldIndex == null || ev.newIndex == null) return;
        void move(ev.oldIndex, ev.newIndex);
      },
    });
  });
  draw();

  return {
    get: () => items.map((c) => ({ ...c, label: c.label.trim() })).filter((c) => c.label),
    destroy: () => sortable?.destroy(),
  };
}

/** A name for a new option that no other option has. */
export function nextName(items: { label: string }[]): string {
  const taken = new Set(items.map((c) => c.label.trim().toLowerCase()));
  for (let n = items.length + 1; ; n++) {
    const name = `Option ${n}`;
    if (!taken.has(name.toLowerCase())) return name;
  }
}

/** The dialog "Edit options" of a select column; `done` runs when it closes after a change. */
export function openOptionsDialog(column: { id: number; name: string; choices?: Choice[] }, done: () => void) {
  const root = document.getElementById("dialog-root")!;
  root.innerHTML = `<dialog class="dialog" data-dialog aria-labelledby="options-title">
      <div class="dialog__form">
        <div class="dialog__header">
          <h2 class="dialog__title" id="options-title">Options of ${escapeHtml(column.name)}</h2>
          <button type="button" class="icon-btn" data-close aria-label="Close">${iconMarkup(iX)}</button>
        </div>
        <div class="dialog__body">
          <p class="hint dialog__hint">Changes are saved as you make them. An option that rows still hold cannot be removed.</p>
          <div data-options></div>
        </div>
        <div class="dialog__footer"><button type="button" class="btn btn--primary" data-close>Done</button></div>
      </div>
    </dialog>`;
  const d = root.querySelector<HTMLDialogElement>("dialog")!;
  let dirty = false;
  const editor = optionsEditor(d.querySelector<HTMLElement>("[data-options]")!, column.choices ?? [], column.id, () => (dirty = true));
  d.addEventListener("close", () => {
    editor.destroy();
    if (dirty) done();
  });
  openDialogs(root);
}
