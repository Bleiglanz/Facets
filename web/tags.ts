// Tags: the picker behind the tag line of an object, the tag button of a message, the tag
// filter of the search page and of views, and the colour swatches of the tag dialog.
//
// For an object, choosing a tag saves at once: the server answers with the tag line, which
// replaces every tag line of that object on the page. Tags the reader cannot see are kept
// by the server; the picker never sends them.

import { $$, escapeHtml, iconMarkup, positionPopover, request, toastError } from "./ui";
import { CHOICE_COLORS } from "./logic/cells";
import { cleanName, createOffer, optionHint, toggleTag, type Tag, type TagOption } from "./logic/tags";
import iCheck from "./icons/check.svg";
import iPlus from "./icons/plus.svg";

export type { Tag };

const COLOR_NAMES: Record<string, string> = {
  gray: "Gray",
  blue: "Blue",
  green: "Green",
  amber: "Amber",
  red: "Red",
  purple: "Purple",
  pink: "Pink",
  teal: "Teal",
};

const colorOf = (c: string) => ((CHOICE_COLORS as readonly string[]).includes(c) ? c : "gray");

/** A tag as a chip that leads to its page. */
export function tagChip(t: Tag, link = true): string {
  const name = escapeHtml(t.name);
  return link
    ? `<a class="chip chip--tag chip--link tag-chip" data-color="${colorOf(t.color)}" href="/g/${t.id}" data-tag="${t.id}" title="Tag: ${name}">${name}</a>`
    : `<span class="chip chip--tag" data-color="${colorOf(t.color)}">${name}</span>`;
}

export function tagChips(tags: Tag[] | null | undefined): string {
  return (tags ?? []).map((t) => tagChip(t)).join("");
}

interface Options {
  current: Tag[];
  tags: TagOption[];
  space: { id: string; title: string } | null;
  can_create: boolean;
}

export interface TagPickerOptions {
  /** The object whose tags are chosen: each choice is saved at once. */
  object?: string;
  /** Without an object: the tags chosen so far, and what to do when they change. */
  chosen?: Tag[];
  onChange?: (tags: Tag[]) => void;
  /** One tag is picked and the picker closes. */
  single?: boolean;
  onClose?: () => void;
}

let current: { el: HTMLElement; close: () => void } | null = null;

export function closeTagPicker() {
  current?.close();
}

/** Puts the tag line the server answered with in place of every tag line of the object. */
function replaceLines(obj: string, html: string) {
  for (const old of $$<HTMLElement>(`[data-tags-of="${obj}"]`)) {
    const t = document.createElement("template");
    t.innerHTML = html.trim();
    const fresh = t.content.firstElementChild;
    if (fresh) old.replaceWith(fresh);
  }
  document.dispatchEvent(new CustomEvent("facets:tags", { detail: { object: obj } }));
}

export function openTagPicker(anchor: HTMLElement, opts: TagPickerOptions) {
  closeTagPicker();
  const { object, single = false } = opts;
  let chosen: Tag[] = (opts.chosen ?? []).slice();
  let data: Options = { current: [], tags: [], space: null, can_create: false };
  let color = "gray";
  let active = 0;
  let seq = 0;
  let saving = Promise.resolve();

  const el = document.createElement("div");
  el.className = "popover relation-popover relation-popover--multi tag-popover";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-label", single ? "Choose a tag" : "Choose tags");
  el.innerHTML = `
    <input class="input input--sm" type="search" placeholder="${object ? "Search or create a tag…" : "Search tags…"}" aria-label="Search tags" autocomplete="off" maxlength="60">
    <div class="relation-popover__list" role="listbox"${single ? "" : ` aria-multiselectable="true"`}></div>
    <div class="tag-popover__create" hidden></div>
    ${single ? "" : `<div class="relation-popover__foot"><span class="faint" data-tag-count></span><button type="button" class="btn btn--primary btn--sm" data-done>Done</button></div>`}`;
  document.body.appendChild(el);
  const input = el.querySelector<HTMLInputElement>("input")!;
  const list = el.querySelector<HTMLElement>(".relation-popover__list")!;
  const createBox = el.querySelector<HTMLElement>(".tag-popover__create")!;
  const count = el.querySelector<HTMLElement>("[data-tag-count]");

  const close = () => {
    if (current?.el !== el) return;
    current = null;
    el.remove();
    document.removeEventListener("mousedown", outside, true);
    opts.onClose?.();
  };
  const outside = (ev: MouseEvent) => {
    if (!el.contains(ev.target as Node)) close();
  };
  current = { el, close };

  const options = () => $$<HTMLElement>(".relation-option", el);
  const highlight = (i: number) => {
    const all = options();
    if (!all.length) return;
    active = (i + all.length) % all.length;
    all.forEach((o, j) => o.classList.toggle("is-active", j === active));
    all[active].scrollIntoView({ block: "nearest" });
    input.setAttribute("aria-activedescendant", all[active].id);
  };

  const draw = () => {
    const offer = object ? createOffer(input.value, data.tags, data.space?.id ?? null, data.can_create) : null;
    list.innerHTML = data.tags.length
      ? data.tags
          .map((t, i) => {
            const sel = chosen.some((c) => c.id === t.id);
            const hint = optionHint(t, data.space?.id ?? null);
            return `<button type="button" class="relation-option${sel ? " is-selected" : ""}" role="option" id="tag-opt-${i}" aria-selected="${sel}" data-id="${t.id}">
              <span class="relation-option__title">${tagChip(t, false)}${hint ? ` <span class="faint tag-popover__space">${escapeHtml(hint)}</span>` : ""}</span>
              <span class="relation-option__check">${iconMarkup(iCheck, "icon icon--sm")}</span></button>`;
          })
          .join("")
      : `<div class="relation-popover__status">${input.value.trim() ? "No tag matches." : object && data.can_create ? "No tags yet. Type a name to create one." : "No tags yet."}</div>`;
    if (offer) {
      createBox.hidden = false;
      createBox.innerHTML = `
        <button type="button" class="relation-option tag-popover__new" role="option" id="tag-opt-new" aria-selected="false" data-create="${escapeHtml(offer)}">
          <span class="relation-option__title">${iconMarkup(iPlus, "icon icon--sm")} Create ${tagChip({ id: "", name: offer, color }, false)}${data.space ? ` <span class="faint tag-popover__space">in ${escapeHtml(data.space.title || "this space")}</span>` : ""}</span></button>
        <div class="tag-colors" role="radiogroup" aria-label="Colour of the new tag">${CHOICE_COLORS.map(
          (c) =>
            `<button type="button" class="swatch${c === color ? " is-selected" : ""}" data-color="${c}" role="radio" aria-checked="${c === color}" aria-label="${COLOR_NAMES[c]}" data-tooltip="${COLOR_NAMES[c]}" tabindex="${c === color ? 0 : -1}"></button>`,
        ).join("")}</div>`;
    } else {
      createBox.hidden = true;
      createBox.innerHTML = "";
    }
    if (count) count.textContent = chosen.length === 1 ? "1 tag" : `${chosen.length} tags`;
    highlight(Math.min(active, Math.max(0, options().length - 1)));
    positionPopover(anchor, el);
  };

  const load = async () => {
    const mine = ++seq;
    const q = new URLSearchParams({ q: cleanName(input.value) });
    if (object) q.set("for", object);
    try {
      const r: Options = await request("GET", `/ui/tags/options?${q}`);
      if (mine !== seq || current?.el !== el) return;
      data = r;
      if (object) chosen = r.current;
      draw();
    } catch (e) {
      if (mine !== seq || current?.el !== el) return;
      list.innerHTML = `<div class="relation-popover__status relation-popover__status--error" role="alert">The tags could not be loaded.</div>`;
      createBox.hidden = true;
      toastError(e);
    }
  };

  /** Saves the chosen tags of the object; requests follow one another. */
  const save = () => {
    if (!object) {
      opts.onChange?.(chosen);
      return;
    }
    const ids = chosen.map((t) => t.id);
    saving = saving.then(async () => {
      try {
        const html: string = await request("POST", `/ui/tags/of/${object}`, { tags: ids }, true);
        replaceLines(object, String(html));
      } catch (e) {
        toastError(e);
        if (current?.el === el) void load();
      }
    });
  };

  const pick = (t: Tag) => {
    if (single) {
      close();
      opts.onChange?.([t]);
      return;
    }
    chosen = toggleTag(chosen, t);
    save();
    draw();
  };

  const create = async (name: string) => {
    if (!data.space) return;
    try {
      const t: Tag = await request("POST", "/ui/tags", { space: data.space.id, name, color }, true);
      if (current?.el !== el) return;
      if (!chosen.some((c) => c.id === t.id)) chosen = [...chosen, t];
      save();
      input.value = "";
      color = "gray";
      // The list is read again with the object's tags: after they have been saved.
      await saving;
      if (current?.el !== el) return;
      await load();
      input.focus();
    } catch (e) {
      toastError(e);
    }
  };

  const activate = (o: HTMLElement | undefined) => {
    if (!o) return;
    if (o.dataset.create !== undefined) void create(o.dataset.create);
    else {
      const t = data.tags.find((x) => x.id === o.dataset.id);
      if (t) pick(t);
    }
  };

  let timer = 0;
  input.addEventListener("input", () => {
    window.clearTimeout(timer);
    active = 0;
    timer = window.setTimeout(() => void load(), 120);
  });
  el.addEventListener("keydown", (ev) => {
    const sw = (ev.target as HTMLElement).closest<HTMLElement>(".swatch");
    if (sw && (ev.key === "ArrowLeft" || ev.key === "ArrowRight")) {
      const all = $$<HTMLElement>(".swatch", createBox);
      const next = all[(all.indexOf(sw) + (ev.key === "ArrowRight" ? 1 : -1) + all.length) % all.length];
      color = next.dataset.color!;
      draw();
      $$<HTMLElement>(".swatch.is-selected", createBox)[0]?.focus();
    } else if (ev.key === "ArrowDown") highlight(active + 1);
    else if (ev.key === "ArrowUp") highlight(active - 1);
    else if (ev.key === "Enter" && !sw) activate(options()[active]);
    else if (ev.key === "Escape") {
      close();
      anchor.focus();
    } else return;
    ev.preventDefault();
    ev.stopPropagation();
  });
  el.addEventListener("click", (ev) => {
    const t = ev.target as HTMLElement;
    const sw = t.closest<HTMLElement>(".swatch");
    if (sw) {
      color = sw.dataset.color!;
      draw();
      $$<HTMLElement>(".swatch.is-selected", createBox)[0]?.focus();
      return;
    }
    if (t.closest("[data-done]")) {
      close();
      anchor.focus();
      return;
    }
    activate(t.closest<HTMLElement>(".relation-option") ?? undefined);
    input.focus();
  });
  document.addEventListener("mousedown", outside, true);
  list.innerHTML = `<div class="relation-popover__status">Loading…</div>`;
  positionPopover(anchor, el);
  input.focus();
  void load();
}

/** The clicks that open the picker, and the swatches of the tag dialog. */
export function initTags() {
  document.addEventListener("click", (ev) => {
    const t = ev.target as HTMLElement;
    const edit = t.closest<HTMLElement>("[data-tag-edit]");
    if (edit) {
      const line = edit.closest<HTMLElement>("[data-tags-of]");
      if (!line) return;
      ev.preventDefault();
      const obj = line.dataset.tagsOf!;
      openTagPicker(edit, {
        object: obj,
        // The line was replaced meanwhile: the focus goes to its new button.
        onClose: () => $$<HTMLElement>(`[data-tags-of="${obj}"] [data-tag-edit]`)[0]?.focus(),
      });
      return;
    }
    const filter = t.closest<HTMLElement>("[data-tag-filter]");
    if (filter) {
      const host = filter.closest<HTMLElement>("[data-search-tag]");
      if (!host) return;
      ev.preventDefault();
      openTagPicker(filter, {
        single: true,
        onChange: ([tag]) => {
          if (tag) window.location.assign(`${host.dataset.url}&tag=${tag.id}`);
        },
      });
      return;
    }
    const sw = t.closest<HTMLElement>("[data-tag-colors] .swatch");
    if (sw) choose(sw);
  });
  document.addEventListener("keydown", (ev) => {
    const sw = (ev.target as HTMLElement).closest?.<HTMLElement>("[data-tag-colors] .swatch");
    if (!sw || (ev.key !== "ArrowLeft" && ev.key !== "ArrowRight")) return;
    const all = $$<HTMLElement>(".swatch", sw.parentElement!);
    const next = all[(all.indexOf(sw) + (ev.key === "ArrowRight" ? 1 : -1) + all.length) % all.length];
    ev.preventDefault();
    choose(next);
    next.focus();
  });
}

/** Selects a swatch of a server-rendered colour group and writes it to the hidden field. */
function choose(sw: HTMLElement) {
  const group = sw.closest<HTMLElement>("[data-tag-colors]")!;
  for (const s of $$<HTMLElement>(".swatch", group)) {
    const on = s === sw;
    s.classList.toggle("is-selected", on);
    s.setAttribute("aria-checked", String(on));
    s.tabIndex = on ? 0 : -1;
  }
  const field = group.querySelector<HTMLInputElement>("input[name=color]");
  if (field) field.value = sw.dataset.color!;
}
