// A date picker for a text input: the value is typed (YYYY-MM-DD, or DD.MM.YYYY, with
// HH:MM for date-times) or picked from a month grid in a popover. Used by the grid's date
// and date-time cells, the row form and the filter popover. No native date control.
//
// Keys in the input: ArrowDown moves into the month grid, Enter commits, Escape cancels.
// Keys in the grid: arrows move by day and week, PageUp/PageDown by month, Home/End to the
// start and end of the week, Enter or Space picks, Escape goes back to the input.

import { escapeHtml, iconMarkup, positionPopover } from "./ui";
import iChevron from "./icons/chevron-right.svg";
import { addMonths, dateOf, hm, monthGrid, moveByKey, parseTime, parseTyped, toDisplay, ymd } from "./logic/dates";

export { parseTyped, toDisplay };

export interface DatePickerOptions {
  /** A date-time (YYYY-MM-DDTHH:MM, local time) instead of a date (YYYY-MM-DD). */
  time: boolean;
  /** The user finished with a valid value, or with none (null). */
  commit: (value: string | null) => void;
  /** The user gave up (Escape). */
  cancel?: () => void;
  /** The user left the field with text that is not a date. Default: mark it invalid. */
  invalid?: () => void;
  /** Enter was pressed in the field, after `commit` (a form that submits on Enter). */
  enter?: () => void;
  /** What the popover is placed under, when not the input (a form whose buttons must stay free). */
  anchor?: HTMLElement;
  /** Open the popover as soon as the picker is attached (grid cells). */
  open?: boolean;
}

export interface DatePicker {
  /** The canonical value of the text: a value, null when empty, undefined when invalid. */
  value(): string | null | undefined;
  close(): void;
  destroy(): void;
}

export const DATE_HINT = "YYYY-MM-DD";
export const TIME_HINT = "YYYY-MM-DD HH:MM";

let current: { input: HTMLInputElement; close: () => void } | null = null;

export function closeDatePicker() {
  current?.close();
}

export function attachDatePicker(input: HTMLInputElement, opts: DatePickerOptions): DatePicker {
  let pop: HTMLElement | null = null;
  // The month shown and the day that has the keyboard focus in the grid.
  let cursor = new Date();
  let destroyed = false;
  // Set while a commit or cancel is under way, so that the blur it causes is not a second one.
  let settling = false;
  // Set while the month grid is redrawn: the focused day is replaced, which is not leaving.
  let redrawing = false;

  input.autocomplete = "off";
  input.spellcheck = false;
  if (!input.placeholder) input.placeholder = opts.time ? TIME_HINT : DATE_HINT;
  input.setAttribute("aria-haspopup", "dialog");
  input.setAttribute("aria-expanded", "false");

  const value = () => parseTyped(input.value, opts.time);
  const datePart = () => {
    const v = value();
    return v ? v.slice(0, 10) : null;
  };
  const timePart = () => {
    const v = value();
    return v && opts.time ? v.slice(11, 16) : "00:00";
  };

  function render() {
    if (!pop) return;
    const selected = datePart();
    const today = ymd(new Date());
    const monday = new Date(2024, 0, 1);
    let head = "";
    for (let i = 0; i < 7; i++) {
      const d = new Date(monday);
      d.setDate(1 + i);
      const long = d.toLocaleDateString(undefined, { weekday: "long" });
      head += `<span class="date-popover__weekday" role="columnheader" aria-label="${escapeHtml(long)}">${escapeHtml(long.slice(0, 2))}</span>`;
    }
    let days = "";
    for (const day of monthGrid(cursor, selected, today)) {
      const cls = ["date-popover__day"];
      if (day.outside) cls.push("is-outside");
      if (day.today) cls.push("is-today");
      if (day.selected) cls.push("is-selected");
      const label = day.date.toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long", year: "numeric" });
      days += `<button type="button" class="${cls.join(" ")}" role="gridcell" data-date="${day.key}" tabindex="${day.focus ? 0 : -1}"
        aria-selected="${day.selected}" aria-label="${escapeHtml(label)}"${day.today ? ' aria-current="date"' : ""}>${day.date.getDate()}</button>`;
    }
    const month = cursor.toLocaleDateString(undefined, { month: "long", year: "numeric" });
    const grid = pop.querySelector<HTMLElement>(".date-popover__grid")!;
    const hadFocus = grid.contains(document.activeElement);
    pop.querySelector<HTMLElement>(".date-popover__month")!.textContent = month;
    redrawing = true;
    try {
      grid.innerHTML = `<div class="date-popover__week" role="row">${head}</div><div class="date-popover__days">${days}</div>`;
      if (hadFocus) grid.querySelector<HTMLElement>('[tabindex="0"]')?.focus();
    } finally {
      redrawing = false;
    }
  }

  function open() {
    if (pop || destroyed || input.readOnly || input.disabled) return;
    current?.close();
    const v = datePart();
    cursor = v ? dateOf(v) : new Date();
    pop = document.createElement("div");
    pop.className = "popover date-popover";
    pop.setAttribute("role", "dialog");
    pop.setAttribute("aria-label", opts.time ? "Choose a date and time" : "Choose a date");
    pop.innerHTML = `
      <div class="date-popover__header">
        <button type="button" class="icon-btn icon-btn--xs date-popover__prev" data-step="-1" aria-label="Previous month">${iconMarkup(iChevron, "icon icon--sm")}</button>
        <span class="date-popover__month" aria-live="polite"></span>
        <button type="button" class="icon-btn icon-btn--xs" data-step="1" aria-label="Next month">${iconMarkup(iChevron, "icon icon--sm")}</button>
      </div>
      <div class="date-popover__grid" role="grid"></div>
      ${opts.time ? `<label class="date-popover__time"><span>Time</span>
        <input class="input input--sm" type="text" inputmode="numeric" placeholder="HH:MM" maxlength="5" aria-label="Time" autocomplete="off" value="${v ? timePart() : ""}"></label>` : ""}
      <div class="date-popover__footer">
        <button type="button" class="btn btn--subtle btn--sm" data-set="today">${opts.time ? "Now" : "Today"}</button>
        <button type="button" class="btn btn--subtle btn--sm" data-set="clear">Clear</button>
      </div>`;
    document.body.appendChild(pop);
    render();
    positionPopover(opts.anchor ?? input, pop);
    input.setAttribute("aria-expanded", "true");
    current = { input, close };

    // Clicks in the popover keep the focus where it is (except in the time field).
    pop.addEventListener("mousedown", (ev) => {
      if (!(ev.target as HTMLElement).closest("input")) ev.preventDefault();
    });
    pop.addEventListener("click", onPopClick);
    pop.addEventListener("keydown", onPopKey);
    pop.addEventListener("focusout", onFocusOut);
    pop.querySelector<HTMLInputElement>(".date-popover__time input")?.addEventListener("input", onTimeInput);
    document.addEventListener("mousedown", onOutside, true);
  }

  function close() {
    if (!pop) return;
    const el = pop;
    pop = null;
    el.remove();
    document.removeEventListener("mousedown", onOutside, true);
    input.setAttribute("aria-expanded", "false");
    if (current?.input === input) current = null;
  }

  function setText(date: string, time?: string) {
    input.value = toDisplay(opts.time ? `${date}T${time ?? timePart()}` : date);
    input.removeAttribute("aria-invalid");
  }

  /** Ends the interaction with whatever the text says. */
  function finish() {
    if (settling || destroyed) return;
    const v = value();
    settling = true;
    close();
    try {
      if (v === undefined) {
        if (opts.invalid) opts.invalid();
        else input.setAttribute("aria-invalid", "true");
      } else {
        input.removeAttribute("aria-invalid");
        if (v) input.value = toDisplay(v);
        opts.commit(v);
      }
    } finally {
      settling = false;
    }
  }

  function giveUp() {
    if (settling || destroyed) return;
    settling = true;
    close();
    try {
      opts.cancel?.();
    } finally {
      settling = false;
    }
  }

  function pick(date: string) {
    setText(date);
    cursor = dateOf(date);
    if (opts.time) {
      // The time can still be changed; Enter or leaving the field commits.
      const t = pop?.querySelector<HTMLInputElement>(".date-popover__time input");
      if (t && !t.value) t.value = timePart();
      render();
      return;
    }
    input.focus({ preventScroll: true });
    finish();
  }

  function onPopClick(ev: MouseEvent) {
    const t = ev.target as HTMLElement;
    const day = t.closest<HTMLElement>("[data-date]");
    if (day) {
      pick(day.dataset.date!);
      return;
    }
    const step = t.closest<HTMLElement>("[data-step]");
    if (step) {
      moveMonths(Number(step.dataset.step));
      return;
    }
    const set = t.closest<HTMLElement>("[data-set]");
    if (!set) return;
    if (set.dataset.set === "clear") {
      input.value = "";
    } else {
      const now = new Date();
      setText(ymd(now), hm(now));
    }
    input.focus({ preventScroll: true });
    finish();
  }

  const gridFocus = () => pop?.querySelector<HTMLElement>('.date-popover__grid [tabindex="0"]')?.focus();

  function moveMonths(n: number) {
    cursor = addMonths(cursor, n);
    render();
  }

  function onPopKey(ev: KeyboardEvent) {
    const t = ev.target as HTMLElement;
    // Nothing typed in the popover reaches the grid cell or the dialog behind it.
    ev.stopPropagation();
    if (ev.key === "Escape") {
      ev.preventDefault();
      input.focus({ preventScroll: true });
      return;
    }
    if (ev.key === "Tab") {
      // The popover is one stop: Tab goes on from the input.
      const stops = Array.from(pop!.querySelectorAll<HTMLElement>('button:not([tabindex="-1"]), input'));
      const i = stops.indexOf(t);
      const next = stops[i + (ev.shiftKey ? -1 : 1)];
      ev.preventDefault();
      if (next) next.focus();
      else input.focus({ preventScroll: true });
      return;
    }
    if (t.matches(".date-popover__time input")) {
      if (ev.key === "Enter") {
        ev.preventDefault();
        input.focus({ preventScroll: true });
        finish();
      }
      return;
    }
    if (!t.matches("[data-date]")) return;
    const moved = moveByKey(cursor, ev.key, ev.shiftKey);
    if (moved) {
      ev.preventDefault();
      cursor = moved;
      render();
      gridFocus();
    } else if (ev.key === "Enter" || ev.key === " ") {
      ev.preventDefault();
      pick(t.dataset.date!);
      if (opts.time) pop?.querySelector<HTMLInputElement>(".date-popover__time input")?.focus();
    }
  }

  function onTimeInput(ev: Event) {
    const time = parseTime((ev.target as HTMLInputElement).value);
    if (time) setText(datePart() ?? ymd(cursor), time);
  }

  function onOutside(ev: MouseEvent) {
    const t = ev.target as Node;
    if (pop?.contains(t) || input.contains(t)) return;
    // The focus leaves with this click: the blur finishes the interaction. A popover whose
    // input is gone (its cell was rebuilt) is removed here.
    if (!input.isConnected || (document.activeElement !== input && !pop?.contains(document.activeElement))) close();
  }

  function onFocusOut(ev: FocusEvent) {
    if (settling || redrawing) return;
    const to = ev.relatedTarget as Node | null;
    if (to && (to === input || pop?.contains(to))) return;
    finish();
  }

  function onInput() {
    input.removeAttribute("aria-invalid");
    const v = datePart();
    if (v && pop) {
      cursor = dateOf(v);
      const t = pop.querySelector<HTMLInputElement>(".date-popover__time input");
      if (t && document.activeElement !== t) t.value = timePart();
      render();
    }
  }

  function onKey(ev: KeyboardEvent) {
    if (ev.key === "ArrowDown") {
      ev.preventDefault();
      ev.stopPropagation();
      open();
      pop?.querySelector<HTMLElement>('.date-popover__grid [tabindex="0"]')?.focus();
    } else if (ev.key === "Enter") {
      ev.preventDefault();
      finish();
      opts.enter?.();
    } else if (ev.key === "Escape") {
      // With the popover open, Escape belongs to the picker alone.
      ev.preventDefault();
      if (pop || !opts.anchor) ev.stopPropagation();
      giveUp();
    }
  }

  // The browser's own change event (fired on blur after typing) is replaced by `commit`.
  const onNativeChange = (ev: Event) => {
    if (ev.isTrusted) ev.stopPropagation();
  };
  const onFocus = () => open();

  input.addEventListener("input", onInput);
  input.addEventListener("keydown", onKey);
  input.addEventListener("focusout", onFocusOut);
  input.addEventListener("change", onNativeChange, true);
  input.addEventListener("focus", onFocus);
  input.addEventListener("click", onFocus);
  if (opts.open) open();

  return {
    value,
    close,
    destroy() {
      destroyed = true;
      close();
      input.removeEventListener("input", onInput);
      input.removeEventListener("keydown", onKey);
      input.removeEventListener("focusout", onFocusOut);
      input.removeEventListener("change", onNativeChange, true);
      input.removeEventListener("focus", onFocus);
      input.removeEventListener("click", onFocus);
    },
  };
}
