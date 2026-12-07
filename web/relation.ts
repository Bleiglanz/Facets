// A searchable list of rows of a relation's target table, fed by the lookup endpoint.
// Used by the grid's relation editor and by the row page's property list.

import { $$, escapeHtml, iconMarkup, positionPopover, request, toastError } from "./ui";
import iLock from "./icons/lock.svg";

export interface RelationValue {
  id: string;
  title: string | null;
  access: boolean;
}

let current: { el: HTMLElement; close: (picked: boolean) => void } | null = null;

export function closeRelationPicker() {
  current?.close(false);
}

/**
 * Opens the picker under `anchor`. `onPick` receives the chosen row, or null for "clear".
 * `onClose` runs when the picker closes without a choice.
 */
export function openRelationPicker(
  anchor: HTMLElement,
  table: string,
  column: number | string,
  value: RelationValue | null,
  onPick: (v: RelationValue | null) => void,
  onClose: () => void = () => {},
) {
  closeRelationPicker();
  const el = document.createElement("div");
  el.className = "popover relation-popover";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-label", "Choose a row");
  el.innerHTML = `
    <input class="input input--sm" type="search" placeholder="Search…" aria-label="Search rows" autocomplete="off">
    <div class="relation-popover__list" role="listbox"></div>`;
  document.body.appendChild(el);
  const input = el.querySelector<HTMLInputElement>("input")!;
  const list = el.querySelector<HTMLElement>(".relation-popover__list")!;
  let active = 0;
  let seq = 0;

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

  const options = () => $$<HTMLElement>(".relation-option", list);
  const highlight = (i: number) => {
    const opts = options();
    if (!opts.length) return;
    active = (i + opts.length) % opts.length;
    opts.forEach((o, j) => o.classList.toggle("is-active", j === active));
    opts[active].scrollIntoView({ block: "nearest" });
  };
  const choose = (o: HTMLElement) => {
    const v = o.dataset.id ? { id: o.dataset.id, title: o.dataset.title ?? "", access: true } : null;
    close(true);
    onPick(v);
  };

  const load = async () => {
    const my = ++seq;
    list.innerHTML = `<div class="relation-popover__status">Loading…</div>`;
    try {
      const rows: { id: string; title: string }[] = await request(
        "GET",
        `/api/tables/${table}/lookup?column=${column}&q=${encodeURIComponent(input.value)}`,
      );
      if (my !== seq) return;
      let html = "";
      if (value) {
        html += `<button type="button" class="relation-option relation-option--clear" role="option" data-id="">Remove link</button>`;
      }
      for (const r of rows) {
        const sel = value?.id === r.id;
        html += `<button type="button" class="relation-option${sel ? " is-selected" : ""}" role="option" aria-selected="${sel}"
          data-id="${r.id}" data-title="${escapeHtml(r.title)}">${escapeHtml(r.title || "Untitled")}</button>`;
      }
      if (!rows.length) {
        html += `<div class="relation-popover__status">${input.value ? "No matching rows" : "No rows to link to"}</div>`;
      }
      list.innerHTML = html;
      const selected = options().findIndex((o) => o.classList.contains("is-selected"));
      highlight(selected >= 0 ? selected : value ? 1 : 0);
    } catch (e) {
      if (my !== seq) return;
      list.innerHTML = `<div class="relation-popover__status relation-popover__status--error">Could not load rows</div>`;
      toastError(e);
    }
  };

  let timer: number | undefined;
  input.addEventListener("input", () => {
    clearTimeout(timer);
    timer = window.setTimeout(load, 150);
  });
  el.addEventListener("keydown", (ev) => {
    if (ev.key === "ArrowDown") {
      ev.preventDefault();
      highlight(active + 1);
    } else if (ev.key === "ArrowUp") {
      ev.preventDefault();
      highlight(active - 1);
    } else if (ev.key === "Enter") {
      ev.preventDefault();
      const o = options()[active];
      if (o) choose(o);
    } else if (ev.key === "Escape") {
      ev.preventDefault();
      ev.stopPropagation();
      close(false);
    } else if (ev.key === "Tab") {
      close(false);
    }
    ev.stopPropagation();
  });
  list.addEventListener("mousedown", (ev) => ev.preventDefault());
  list.addEventListener("click", (ev) => {
    const o = (ev.target as HTMLElement).closest<HTMLElement>(".relation-option");
    if (o) choose(o);
  });
  document.addEventListener("mousedown", outside, true);
  positionPopover(anchor, el);
  input.focus();
  void load();
}

// ---------------------------------------------------------------------------
// Cell values shown outside the grid too (row page, side panel)
// ---------------------------------------------------------------------------

export function formatDate(v: string): string {
  const d = new Date(v.length === 10 ? v + "T00:00:00Z" : v);
  if (isNaN(d.getTime())) return v;
  return d.toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric", timeZone: "UTC" });
}

export function formatTimestamp(v: string): string {
  const d = new Date(v);
  if (isNaN(d.getTime())) return v;
  return d.toLocaleString(undefined, { day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit" });
}

/** An ISO timestamp as the value of a datetime-local input. */
export function toLocalInput(v: string): string {
  const d = new Date(v);
  if (isNaN(d.getTime())) return "";
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}`;
}

export function relationChip(v: RelationValue | null, target: string | null): string {
  if (!v) return "";
  if (!v.access) return `<span class="chip chip--muted">${iconMarkup(iLock, "icon icon--sm")}No access</span>`;
  const title = escapeHtml(v.title || "Untitled");
  return target
    ? `<a class="chip chip--link" href="/t/${target}/r/${v.id}" data-relation-link>${title}</a>`
    : `<span class="chip">${title}</span>`;
}

