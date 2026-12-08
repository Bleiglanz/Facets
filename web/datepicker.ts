// A date picker for a text input: the value is typed (YYYY-MM-DD, or DD.MM.YYYY, with
// HH:MM for date-times) or picked from a month grid in a popover. Used by the grid's date
// and date-time cells, the row form and the filter popover. No native date control.
//
// Keys in the input: ArrowDown moves into the month grid, Enter commits, Escape cancels.
// Keys in the grid: arrows move by day and week, PageUp/PageDown by month, Home/End to the
// start and end of the week, Enter or Space picks, Escape goes back to the input.

import { escapeHtml, iconMarkup, positionPopover } from "./ui";
import iChevron from "./icons/chevron-right.svg";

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

const p2 = (n: number) => String(n).padStart(2, "0");
const ymd = (d: Date) => `${String(d.getFullYear()).padStart(4, "0")}-${p2(d.getMonth() + 1)}-${p2(d.getDate())}`;

function validDate(y: number, m: number, d: number): boolean {
  if (y < 1 || y > 9999 || m < 1 || m > 12 || d < 1) return false;
  const t = new Date(2000, 0, 1);
  t.setFullYear(y, m - 1, d);
  return t.getMonth() === m - 1 && t.getDate() === d;
}

function dateOf(s: string): Date {
  const t = new Date(2000, 0, 1);
  t.setFullYear(Number(s.slice(0, 4)), Number(s.slice(5, 7)) - 1, Number(s.slice(8, 10)));
  return t;
}

/**
 * The canonical value of typed text: "YYYY-MM-DD" or "YYYY-MM-DDTHH:MM"; null when the text
 * is empty; undefined when it is not a date.
 */
export function parseTyped(text: string, time: boolean): string | null | undefined {
  const s = text.trim();
  if (!s) return null;
  const m = /^(?:(\d{4})-(\d{1,2})-(\d{1,2})|(\d{1,2})\.(\d{1,2})\.(\d{4}))(?:[T ,]+(\d{1,2}):(\d{2}))?$/.exec(s);
  if (!m) return undefined;
  const y = Number(m[1] ?? m[6]);
  const mo = Number(m[2] ?? m[5]);
  const d = Number(m[3] ?? m[4]);
  if (!validDate(y, mo, d)) return undefined;
  const date = `${String(y).padStart(4, "0")}-${p2(mo)}-${p2(d)}`;
  if (!time) return m[7] === undefined ? date : undefined;
  const h = Number(m[7] ?? 0);
  const mi = Number(m[8] ?? 0);
  if (h > 23 || mi > 59) return undefined;
  return `${date}T${p2(h)}:${p2(mi)}`;
}

/** A canonical value as the text shown in the input. */
export function toDisplay(value: string | null | undefined): string {
  return value ? value.slice(0, 16).replace("T", " ") : "";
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
    const first = new Date(cursor.getFullYear(), cursor.getMonth(), 1);
    first.setFullYear(cursor.getFullYear());
    // Weeks start on Monday.
    const start = new Date(first);
    start.setDate(1 - ((first.getDay() + 6) % 7));
    const monday = new Date(2024, 0, 1);
    let head = "";
    for (let i = 0; i < 7; i++) {
      const d = new Date(monday);
      d.setDate(1 + i);
      const long = d.toLocaleDateString(undefined, { weekday: "long" });
      head += `<span class="date-popover__weekday" role="columnheader" aria-label="${escapeHtml(long)}">${escapeHtml(long.slice(0, 2))}</span>`;
    }
    let days = "";
    const at = ymd(cursor);
    for (let i = 0; i < 42; i++) {
      const d = new Date(start);
      d.setDate(start.getDate() + i);
      const key = ymd(d);
      const cls = ["date-popover__day"];
      if (d.getMonth() !== cursor.getMonth()) cls.push("is-outside");
      if (key === today) cls.push("is-today");
      if (key === selected) cls.push("is-selected");
      const label = d.toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long", year: "numeric" });
      days += `<button type="button" class="${cls.join(" ")}" role="gridcell" data-date="${key}" tabindex="${key === at ? 0 : -1}"
        aria-selected="${key === selected}" aria-label="${escapeHtml(label)}"${key === today ? ' aria-current="date"' : ""}>${d.getDate()}</button>`;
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
      setText(ymd(now), `${p2(now.getHours())}:${p2(now.getMinutes())}`);
    }
    input.focus({ preventScroll: true });
    finish();
  }

  function moveMonths(n: number) {
    const day = cursor.getDate();
    const next = new Date(cursor);
    next.setDate(1);
    next.setMonth(next.getMonth() + n);
    const last = new Date(next.getFullYear(), next.getMonth() + 1, 0).getDate();
    next.setDate(Math.min(day, last));
    if (next.getFullYear() < 1 || next.getFullYear() > 9999) return;
    cursor = next;
    render();
  }

  function moveDays(n: number) {
    const next = new Date(cursor);
    next.setDate(next.getDate() + n);
    if (next.getFullYear() < 1 || next.getFullYear() > 9999) return;
    cursor = next;
    render();
    pop?.querySelector<HTMLElement>('.date-popover__grid [tabindex="0"]')?.focus();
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
    const weekday = (cursor.getDay() + 6) % 7;
    const moves: Record<string, () => void> = {
      ArrowLeft: () => moveDays(-1),
      ArrowRight: () => moveDays(1),
      ArrowUp: () => moveDays(-7),
      ArrowDown: () => moveDays(7),
      Home: () => moveDays(-weekday),
      End: () => moveDays(6 - weekday),
      PageUp: () => {
        moveMonths(ev.shiftKey ? -12 : -1);
        pop?.querySelector<HTMLElement>('.date-popover__grid [tabindex="0"]')?.focus();
      },
      PageDown: () => {
        moveMonths(ev.shiftKey ? 12 : 1);
        pop?.querySelector<HTMLElement>('.date-popover__grid [tabindex="0"]')?.focus();
      },
    };
    const move = moves[ev.key];
    if (move) {
      ev.preventDefault();
      move();
    } else if (ev.key === "Enter" || ev.key === " ") {
      ev.preventDefault();
      pick(t.dataset.date!);
      if (opts.time) pop?.querySelector<HTMLInputElement>(".date-popover__time input")?.focus();
    }
  }

  function onTimeInput(ev: Event) {
    const t = (ev.target as HTMLInputElement).value.trim();
    const m = /^(\d{1,2}):(\d{2})$/.exec(t);
    const date = datePart() ?? ymd(cursor);
    if (m && Number(m[1]) < 24 && Number(m[2]) < 60) setText(date, `${p2(Number(m[1]))}:${m[2]}`);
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
