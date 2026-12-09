// Quick-open palette (Ctrl/Cmd+K): type to search titles and document text, arrows to move,
// Enter to open, Esc to close. An empty query lists recently changed objects.

import { $$, iconMarkup } from "./ui";
import { TYPES, enterTarget, groups, moveSelection, openHow, ownClick, resultCount, resultsUrl, type Entry } from "./logic/palette";
import iSearch from "./icons/search.svg";
import iEnter from "./icons/corner-down-left.svg";
import iUp from "./icons/arrow-up.svg";
import iDown from "./icons/arrow-down.svg";
import iLoader from "./icons/loader-circle.svg";

let dialog: HTMLDialogElement | null = null;
let go: (url: string) => void = (url) => (location.href = url);
let seq = 0;
let timer = 0;
/** The type filter: a facet name, or "" for everything. */
let kind = "";

function items(): HTMLAnchorElement[] {
  return dialog ? $$<HTMLAnchorElement>(".palette__item", dialog) : [];
}

function select(i: number) {
  const all = items();
  if (!all.length || i < 0) return;
  const n = Math.min(i, all.length - 1);
  all.forEach((a, k) => a.setAttribute("aria-selected", k === n ? "true" : "false"));
  const input = dialog!.querySelector<HTMLInputElement>(".palette__input")!;
  input.setAttribute("aria-activedescendant", all[n].id);
  all[n].scrollIntoView({ block: "nearest" });
}

function current(): number {
  return items().findIndex((a) => a.getAttribute("aria-selected") === "true");
}

async function load(q: string) {
  const my = ++seq;
  const results = dialog!.querySelector<HTMLElement>(".palette__results")!;
  results.setAttribute("aria-busy", "true");
  try {
    const res = await fetch(resultsUrl(q, kind), { credentials: "same-origin" });
    if (my !== seq || !dialog) return;
    if (res.status === 401) {
      location.href = "/login?next=" + encodeURIComponent(location.pathname);
      return;
    }
    results.innerHTML = res.ok
      ? await res.text()
      : `<div class="palette__section">Search failed. Try again.</div>`;
  } catch {
    if (my !== seq || !dialog) return;
    results.innerHTML = `<div class="palette__section">You appear to be offline.</div>`;
  } finally {
    results.removeAttribute("aria-busy");
  }
  // The list as the server grouped it: headings, and the results under each.
  const entries: Entry[] = $$<HTMLElement>(".palette__section, .palette__item", results).map((el) =>
    el.matches(".palette__item") ? { id: el.id, facet: el.dataset.facet } : { heading: el.textContent?.trim() ?? "" },
  );
  if (resultCount(groups(entries))) select(0);
}

function open(a: HTMLAnchorElement, newTab: boolean) {
  const how = openHow(a.dataset.facet, newTab);
  if (how === "tab") {
    window.open(a.href, "_blank", "noopener");
    return;
  }
  dialog?.close();
  // A message's address redirects to its page at the message: a full navigation.
  if (how === "full") location.href = a.href;
  else go(a.getAttribute("href")!);
}

export function openPalette(navigate: (url: string) => void) {
  go = navigate;
  if (dialog?.open) {
    dialog.querySelector<HTMLInputElement>(".palette__input")?.select();
    return;
  }
  document.querySelector<HTMLDialogElement>("dialog[open]")?.close();
  const d = document.createElement("dialog");
  d.className = "dialog palette";
  d.setAttribute("aria-label", "Quick open");
  d.innerHTML = `
    <div class="palette__search">
      ${iconMarkup(iSearch)}
      <input class="palette__input" type="text" role="combobox" aria-expanded="true" aria-controls="palette-results"
        aria-autocomplete="list" placeholder="Search or jump to…" aria-label="Search or jump to" autocomplete="off" spellcheck="false">
      <span class="palette__spinner">${iconMarkup(iLoader, "icon spin")}</span>
    </div>
    <div class="palette__types" role="group" aria-label="Type">
      ${TYPES.map(([k, l]) => `<button type="button" class="chip chip--choice" data-type="${k}" aria-pressed="${k === "" ? "true" : "false"}">${l}</button>`).join("")}
    </div>
    <div class="palette__results" id="palette-results" role="listbox" aria-label="Results">
      <div class="skeleton-row"><span class="skeleton skeleton--icon"></span><span class="skeleton" style="width:55%"></span></div>
      <div class="skeleton-row"><span class="skeleton skeleton--icon"></span><span class="skeleton" style="width:40%"></span></div>
      <div class="skeleton-row"><span class="skeleton skeleton--icon"></span><span class="skeleton" style="width:62%"></span></div>
    </div>
    <div class="palette__footer" aria-hidden="true">
      <span>${iconMarkup(iUp, "icon icon--sm")}${iconMarkup(iDown, "icon icon--sm")} to move</span>
      <span>${iconMarkup(iEnter, "icon icon--sm")} to open</span>
      <span><kbd>Esc</kbd> to close</span>
    </div>`;
  document.body.appendChild(d);
  dialog = d;
  const input = d.querySelector<HTMLInputElement>(".palette__input")!;

  input.addEventListener("input", () => {
    clearTimeout(timer);
    timer = window.setTimeout(() => void load(input.value.trim()), 120);
  });
  input.addEventListener("keydown", (ev) => {
    if (ev.key === "ArrowDown") {
      ev.preventDefault();
      select(moveSelection(current(), items().length, 1));
    } else if (ev.key === "ArrowUp") {
      ev.preventDefault();
      select(moveSelection(current(), items().length, -1));
    } else if (ev.key === "Enter") {
      ev.preventDefault();
      const a = items()[enterTarget(current(), items().length)];
      if (a) open(a, ev.ctrlKey || ev.metaKey);
    }
  });
  kind = "";
  d.addEventListener("click", (ev) => {
    if (ev.target === d) {
      d.close();
      return;
    }
    const type = (ev.target as HTMLElement).closest<HTMLButtonElement>("[data-type]");
    if (type) {
      kind = type.dataset.type || "";
      for (const b of $$<HTMLButtonElement>("[data-type]", d)) b.setAttribute("aria-pressed", String(b === type));
      input.focus();
      void load(input.value.trim());
      return;
    }
    const a = (ev.target as HTMLElement).closest<HTMLAnchorElement>(".palette__item");
    if (a && ownClick(ev)) {
      ev.preventDefault();
      open(a, false);
    }
  });
  let lastX = -1;
  let lastY = -1;
  d.addEventListener("mousemove", (ev) => {
    // Only a real pointer movement changes the selection, not results moving under it.
    if (ev.clientX === lastX && ev.clientY === lastY) return;
    const first = lastX < 0;
    lastX = ev.clientX;
    lastY = ev.clientY;
    if (first) return;
    const a = (ev.target as HTMLElement).closest<HTMLAnchorElement>(".palette__item");
    if (a) select(items().indexOf(a));
  });
  d.addEventListener("close", () => {
    seq++;
    clearTimeout(timer);
    if (dialog === d) dialog = null;
    setTimeout(() => d.remove(), 200);
  });
  d.showModal();
  input.focus();
  void load("");
}
