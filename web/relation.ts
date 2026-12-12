// A searchable list of rows of a relation's target table, fed by the lookup endpoint.
// Used by the grid's relation editor and by the row page's property list.

import { $$, escapeHtml, iconMarkup, positionPopover, request, toastError } from "./ui";
import iLock from "./icons/lock.svg";
import iFile from "./icons/paperclip.svg";
import iUpload from "./icons/upload.svg";
import iX from "./icons/x.svg";
import iCheck from "./icons/check.svg";
import { moveTarget, sameTargets, toggleTarget } from "./logic/cells";
import { pickFiles, uploadFile } from "./files";

export interface RelationValue {
  id: string;
  title: string | null;
  access: boolean;
  /** File columns: the file is an image that can be shown. */
  image?: boolean;
}

/** For a file column: the row whose attached files are offered and that uploads go to. */
export interface FileCell {
  row: string;
}

let current: { el: HTMLElement; close: (how: "commit" | "discard") => void } | null = null;

/** Closes the open picker; what was chosen in it so far is kept. */
export function closeRelationPicker() {
  current?.close("commit");
}

export interface PickerOptions {
  /** The cell holds any number of targets: choosing toggles, and the picker stays open. */
  multi?: boolean;
  file?: FileCell | null;
  people?: boolean;
  targetName?: string | null;
  /** The new list of the cell: at once for a single target, on closing for several. */
  onChange: (values: RelationValue[]) => void;
  /** The picker closed and the cell stays as it was. */
  onClose?: () => void;
}

const chipTitle = (v: RelationValue) => (v.access ? v.title || "Untitled" : "No access");

/**
 * Opens the picker under `anchor` with the targets the cell holds now.
 *
 * One target: choosing a row, or "Remove link", closes the picker. Several: the targets
 * stand as chips above the list, can be removed (the chip's button, Backspace or Delete)
 * and reordered (dragging, or Alt with the left and right arrow keys); rows of the list
 * toggle. Escape leaves the cell as it was; closing any other way keeps the changes.
 */
export function openRelationPicker(anchor: HTMLElement, table: string, column: number | string, values: RelationValue[], opts: PickerOptions) {
  closeRelationPicker();
  const { multi = false, file = null, people = false } = opts;
  let chosen = values.slice();
  const el = document.createElement("div");
  el.className = `popover relation-popover${multi ? " relation-popover--multi" : ""}`;
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-label", file ? "Choose files" : people ? (multi ? "Choose people" : "Choose a person") : multi ? "Choose rows" : "Choose a row");
  el.innerHTML = `
    ${multi ? `<div class="relation-popover__chips" role="list" aria-label="Chosen"></div>` : ""}
    <input class="input input--sm" type="search" placeholder="Search…" aria-label="${file ? "Search files of this row" : people ? "Search people" : "Search rows"}" autocomplete="off">
    <div class="relation-popover__list" role="listbox"${multi ? ` aria-multiselectable="true"` : ""}></div>
    ${multi ? `<div class="relation-popover__foot"><span class="faint">Drag the chips to reorder</span><button type="button" class="btn btn--primary btn--sm" data-done>Done</button></div>` : ""}`;
  document.body.appendChild(el);
  const input = el.querySelector<HTMLInputElement>("input")!;
  const list = el.querySelector<HTMLElement>(".relation-popover__list")!;
  const chips = el.querySelector<HTMLElement>(".relation-popover__chips");
  let active = 0;
  let seq = 0;
  let sortable: { destroy(): void } | null = null;

  const close = (how: "commit" | "discard" | "picked") => {
    if (current?.el !== el) return;
    current = null;
    sortable?.destroy();
    el.remove();
    document.removeEventListener("mousedown", outside, true);
    if (how === "picked") return;
    if (how === "commit" && multi && !sameTargets(chosen, values)) opts.onChange(chosen);
    else opts.onClose?.();
  };
  const outside = (ev: MouseEvent) => {
    if (!el.contains(ev.target as Node)) close("commit");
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

  // --- The chosen targets of a cell with several -------------------------------------
  const drawChips = (focus?: number) => {
    if (!chips) return;
    chips.innerHTML = chosen
      .map((v) => {
        // A target that cannot be read stays in the cell: it is neither removed nor moved.
        const fixed = !v.access;
        const title = escapeHtml(chipTitle(v));
        return `<span class="chip chip--picked${fixed ? " chip--muted" : ""}" role="listitem" tabindex="0" data-id="${v.id}"${fixed ? " data-fixed" : ""}>
          ${fixed ? iconMarkup(iLock, "icon icon--sm") : ""}<span class="chip__label">${title}</span>
          ${fixed ? "" : `<button type="button" class="chip__remove" tabindex="-1" aria-label="Remove ${title}">${iconMarkup(iX, "icon icon--sm")}</button>`}</span>`;
      })
      .join("");
    chips.hidden = !chosen.length;
    if (focus !== undefined) {
      const all = $$<HTMLElement>(".chip", chips);
      (all[Math.min(focus, all.length - 1)] ?? input).focus();
    }
    positionPopover(anchor, el);
  };
  const markOptions = () => {
    for (const o of options()) {
      if (!o.dataset.id) continue;
      const sel = chosen.some((v) => v.id === o.dataset.id);
      o.classList.toggle("is-selected", sel);
      o.setAttribute("aria-selected", String(sel));
    }
  };
  const remove = (id: string, focus?: number) => {
    chosen = chosen.filter((v) => v.id !== id);
    drawChips(focus);
    markOptions();
  };
  if (chips) {
    chips.addEventListener("click", (ev) => {
      const btn = (ev.target as HTMLElement).closest(".chip__remove");
      const chip = (ev.target as HTMLElement).closest<HTMLElement>(".chip");
      if (btn && chip) remove(chip.dataset.id!);
    });
    chips.addEventListener("keydown", (ev) => {
      const chip = (ev.target as HTMLElement).closest<HTMLElement>(".chip");
      if (!chip) return;
      const i = chosen.findIndex((v) => v.id === chip.dataset.id);
      const step = ev.key === "ArrowLeft" ? -1 : ev.key === "ArrowRight" ? 1 : 0;
      if (step && ev.altKey) {
        ev.preventDefault();
        if (chip.hasAttribute("data-fixed")) return;
        const to = i + step;
        chosen = moveTarget(chosen, i, to);
        drawChips(Math.max(0, Math.min(to, chosen.length - 1)));
      } else if (step) {
        ev.preventDefault();
        const all = $$<HTMLElement>(".chip", chips);
        (all[i + step] ?? (step > 0 ? input : all[i])).focus();
      } else if ((ev.key === "Backspace" || ev.key === "Delete") && !chip.hasAttribute("data-fixed")) {
        ev.preventDefault();
        remove(chip.dataset.id!, Math.max(0, i - (ev.key === "Backspace" ? 1 : 0)));
      } else if (ev.key === "ArrowDown") {
        ev.preventDefault();
        input.focus();
      }
    });
    void import("sortablejs").then(({ default: Sortable }) => {
      if (current?.el !== el) return;
      sortable = Sortable.create(chips, {
        animation: 120,
        draggable: ".chip:not([data-fixed])",
        filter: ".chip__remove",
        preventOnFilter: false,
        ghostClass: "is-ghost",
        onEnd: () => {
          const order = $$<HTMLElement>(".chip", chips).map((c) => c.dataset.id);
          chosen = order.map((id) => chosen.find((v) => v.id === id)!).filter(Boolean);
        },
      });
    });
    drawChips();
  }

  const upload = async () => {
    if (!file) return;
    const picked = await pickFiles("", multi);
    if (!picked.length || current?.el !== el) return;
    list.innerHTML = `<div class="relation-popover__status">Uploading…</div>`;
    try {
      const added: RelationValue[] = [];
      for (const f of picked) {
        const up = await uploadFile(file.row, f);
        added.push({ id: up.id, title: up.name, access: true, image: up.image });
      }
      if (multi) {
        // An upload is meant for the cell: it is added and the cell is saved at once.
        chosen = [...chosen, ...added];
        close("commit");
      } else {
        close("picked");
        opts.onChange(added.slice(0, 1));
      }
    } catch (e) {
      toastError(e);
      if (current?.el === el) void load();
    }
  };
  const choose = (o: HTMLElement) => {
    if (o.hasAttribute("data-upload")) {
      void upload();
      return;
    }
    const v: RelationValue | null = o.dataset.id ? { id: o.dataset.id, title: o.dataset.title ?? "", access: true, image: o.dataset.image === "true" } : null;
    if (multi) {
      if (!v) return;
      chosen = toggleTarget(chosen, v);
      drawChips();
      markOptions();
      return;
    }
    close("picked");
    opts.onChange(v ? [v] : []);
  };

  const load = async () => {
    const my = ++seq;
    list.innerHTML = `<div class="relation-popover__status">Loading…</div>`;
    try {
      const rows: { id: string; title: string; image?: boolean }[] = await request(
        "GET",
        `/api/tables/${table}/lookup?column=${column}&q=${encodeURIComponent(input.value)}${file ? `&row=${file.row}` : ""}`,
      );
      if (my !== seq) return;
      let html = "";
      if (file) {
        html += `<button type="button" class="relation-option relation-option--upload" role="option" data-upload>${iconMarkup(iUpload, "icon icon--sm")}Upload ${multi ? "files" : "a file"}…</button>`;
      }
      if (!multi && chosen.length) {
        html += `<button type="button" class="relation-option relation-option--clear" role="option" data-id="">${file ? "Clear the cell" : "Remove link"}</button>`;
      }
      for (const r of rows) {
        const sel = chosen.some((v) => v.id === r.id);
        html += `<button type="button" class="relation-option${sel ? " is-selected" : ""}" role="option" aria-selected="${sel}"
          data-id="${r.id}" data-title="${escapeHtml(r.title)}"${r.image ? ` data-image="true"` : ""}><span class="relation-option__title">${escapeHtml(r.title || "Untitled")}</span>${multi ? iconMarkup(iCheck, "icon icon--sm relation-option__check") : ""}</button>`;
      }
      if (!rows.length) {
        const t = emptyParts(pickerKind({ file: !!file, people }), input.value, opts.targetName);
        html += `<div class="relation-popover__status">${escapeHtml(t.before)}${t.name ? `<em>${escapeHtml(t.name)}</em>` : ""}${escapeHtml(t.after)}</div>`;
      }
      list.innerHTML = html;
      const selected = multi ? -1 : options().findIndex((o) => o.classList.contains("is-selected"));
      highlight(selected >= 0 ? selected : (!multi && chosen.length ? 1 : 0) + (file ? 1 : 0));
      positionPopover(anchor, el);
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
  input.addEventListener("keydown", (ev) => {
    // From the start of the search field, Backspace and the left arrow reach the chips.
    if (!chips || input.selectionStart !== 0 || input.selectionEnd !== 0) return;
    if (ev.key !== "Backspace" && ev.key !== "ArrowLeft") return;
    const all = $$<HTMLElement>(".chip", chips);
    if (!all.length) return;
    ev.preventDefault();
    ev.stopPropagation();
    all[all.length - 1].focus();
  });
  el.addEventListener("keydown", (ev) => {
    const inChips = !!(ev.target as HTMLElement).closest(".relation-popover__chips");
    if (ev.key === "Escape") {
      ev.preventDefault();
      close("discard");
    } else if (ev.key === "Tab" && !multi) {
      close("commit");
    } else if (!inChips && ev.key === "ArrowDown") {
      ev.preventDefault();
      highlight(active + 1);
    } else if (!inChips && ev.key === "ArrowUp") {
      ev.preventDefault();
      highlight(active - 1);
    } else if (ev.key === "Enter" && (ev.ctrlKey || ev.metaKey) && multi) {
      ev.preventDefault();
      close("commit");
    } else if (!inChips && ev.key === "Enter" && !(ev.target as HTMLElement).closest("[data-done]")) {
      ev.preventDefault();
      const o = options()[active];
      if (o) choose(o);
    }
    ev.stopPropagation();
  });
  list.addEventListener("mousedown", (ev) => ev.preventDefault());
  list.addEventListener("click", (ev) => {
    const o = (ev.target as HTMLElement).closest<HTMLElement>(".relation-option");
    if (o) choose(o);
  });
  el.querySelector("[data-done]")?.addEventListener("click", () => close("commit"));
  document.addEventListener("mousedown", outside, true);
  positionPopover(anchor, el);
  input.focus();
  void load();
}

// ---------------------------------------------------------------------------
// Cell values shown outside the grid too (row page, side panel)
// ---------------------------------------------------------------------------

export { formatDate, formatTimestamp, toLocalInput } from "./logic/cells";
import { emptyParts, pickerKind } from "./logic/pickertext";

/** One target of a relation or file cell as a chip: a link when it can be opened. */
export function relationChip(v: RelationValue | null, target: string | null, file = false): string {
  if (!v) return "";
  if (!v.access) return `<span class="chip chip--muted">${iconMarkup(iLock, "icon icon--sm")}No access</span>`;
  const title = escapeHtml(v.title || "Untitled");
  if (file) {
    const lead = v.image ? `<img class="chip__thumb" src="/f/${v.id}" alt="" loading="lazy">` : iconMarkup(iFile, "icon icon--sm");
    return `<a class="chip chip--link chip--file" href="/f/${v.id}/page" data-relation-link>${lead}<span>${title}</span></a>`;
  }
  return target
    ? `<a class="chip chip--link" href="/t/${target}/r/${v.id}" data-relation-link>${title}</a>`
    : `<span class="chip">${title}</span>`;
}

/** The targets of a cell as chips, in the order of the cell. */
export function relationChips(values: RelationValue[] | null | undefined, target: string | null, file = false): string {
  return (values ?? []).map((v) => relationChip(v, target, file)).join("");
}
