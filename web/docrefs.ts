// References inside rich text: the mention node (people as "@name", other objects as a
// link chip) and the embedded view block. The document stores ids only; names, titles and
// views are asked from the server under the rights of whoever is looking, so someone who
// cannot read a target sees "No access" in its place.

import { Node, mergeAttributes, type Editor, type Range } from "@tiptap/core";
import Mention from "@tiptap/extension-mention";
import { navigate, type Island } from "./app";
import { mentionMenu, refIcon, searchMentions, isPerson, type MentionItem } from "./mentions";
import { addScopeSource } from "./live";
import { escapeHtml, iconMarkup, openDialogs } from "./ui";
import { isId } from "./logic/links";

import iLock from "./icons/lock.svg";
import iX from "./icons/x.svg";
import iSearch from "./icons/search.svg";
import iTable from "./icons/table-2.svg";
import iBoard from "./icons/square-kanban.svg";
import iCalendar from "./icons/calendar-days.svg";
import iChart from "./icons/chart-column.svg";
import iFolder from "./icons/folder.svg";
import iOpen from "./icons/arrow-up-right.svg";
import iAlert from "./icons/circle-alert.svg";
import iBack from "./icons/chevron-left.svg";

// ---------------------------------------------------------------------------
// Resolving ids
// ---------------------------------------------------------------------------

interface Ref {
  id: string;
  facet: string;
  title: string;
  url: string | null;
}

const known = new Map<string, Promise<Ref | null>>();
let wanted: { id: string; done: (r: Ref | null) => void }[] = [];
let timer: number | undefined;

async function flush() {
  const batch = wanted;
  wanted = [];
  const ids = [...new Set(batch.map((w) => w.id))];
  let found: Ref[] = [];
  try {
    const res = await fetch("/ui/refs?ids=" + ids.join(","), { credentials: "same-origin", headers: { Accept: "application/json" } });
    if (res.ok) found = await res.json();
    else for (const id of ids) known.delete(id);
  } catch {
    for (const id of ids) known.delete(id);
  }
  for (const w of batch) w.done(found.find((r) => r.id === w.id) ?? null);
}

/** What the viewer may see of an id; null when they cannot read it. Asked in batches. */
function resolveRef(id: string): Promise<Ref | null> {
  // Only an id goes into an address; anything else in a document names nothing.
  if (!isId(id)) return Promise.resolve(null);
  let p = known.get(id);
  if (!p) {
    p = new Promise<Ref | null>((done) => {
      wanted.push({ id, done });
      window.clearTimeout(timer);
      timer = window.setTimeout(() => void flush(), 30);
    });
    known.set(id, p);
    // Titles change: ask again after a while.
    window.setTimeout(() => known.get(id) === p && known.delete(id), 60_000);
  }
  return p;
}

function paintRef(dom: HTMLElement, ref: Ref | null) {
  dom.classList.remove("ref-chip--pending");
  if (ref && isPerson(ref.facet)) {
    dom.className = "mention";
    dom.textContent = "@" + ref.title;
    return;
  }
  dom.className = "ref-chip" + (ref ? "" : " ref-chip--none");
  dom.innerHTML = `${iconMarkup(ref ? refIcon(ref.facet) : iLock, "icon icon--sm")}<span></span>`;
  dom.lastElementChild!.textContent = ref ? ref.title || "Untitled" : "No access";
  if (ref?.url) {
    dom.dataset.href = ref.url;
    dom.setAttribute("role", "link");
    dom.title = "Open " + (ref.title || "Untitled");
  }
}

/** The mention node of documents: only the id is kept in the document. */
export const DocMention = Mention.extend({
  addAttributes() {
    return {
      id: {
        default: null,
        parseHTML: (el: HTMLElement) => el.getAttribute("data-id"),
        renderHTML: (attrs: Record<string, unknown>) => (attrs.id ? { "data-id": attrs.id } : {}),
      },
    };
  },
  addNodeView() {
    return ({ node }) => {
      const dom = document.createElement("span");
      dom.className = "ref-chip ref-chip--pending";
      dom.dataset.type = "mention";
      dom.dataset.id = node.attrs.id ?? "";
      dom.textContent = "…";
      dom.contentEditable = "false";
      const id: string | null = node.attrs.id;
      if (id) void resolveRef(id).then((r) => dom.isConnected !== false && paintRef(dom, r));
      else paintRef(dom, null);
      dom.addEventListener("click", (ev) => {
        const href = dom.dataset.href;
        if (!href) return;
        ev.preventDefault();
        if (ev.ctrlKey || ev.metaKey || ev.shiftKey) window.open(href, "_blank", "noopener");
        else navigate(href);
      });
      return { dom };
    };
  },
}).configure({
  deleteTriggerWithBackspace: true,
  renderText: () => "@",
  renderHTML: ({ options, node }) => ["span", mergeAttributes({ class: "ref-chip", "data-id": node.attrs.id }, options.HTMLAttributes), "@"],
  suggestion: {
    char: "@",
    allowSpaces: false,
    items: ({ query }) => searchMentions(query),
    command: ({ editor, range, props }) => {
      const item = props as unknown as MentionItem;
      editor
        .chain()
        .focus()
        .insertContentAt(range, [
          { type: "mention", attrs: { id: item.id } },
          { type: "text", text: " " },
        ])
        .run();
    },
    render: mentionMenu,
  },
});

// ---------------------------------------------------------------------------
// Embedded views
// ---------------------------------------------------------------------------

interface Embedded {
  id: string;
  name: string;
  renderer: string;
  config: unknown;
  source: string;
  source_title: string;
  tickets: boolean;
  url: string;
  saved: boolean;
}

const RENDERER_ICONS: Record<string, string> = { grid: iTable, board: iBoard, calendar: iCalendar, chart: iChart };

async function mountEmbed(dom: HTMLElement, id: string): Promise<Island | null> {
  dom.innerHTML = `<div class="embed__loading" aria-busy="true" aria-label="Loading the view"><span class="skeleton"></span><span class="skeleton"></span><span class="skeleton"></span></div>`;
  let e: Embedded;
  try {
    // Only an id goes into an address: anything else is shown like a view that is gone.
    const res = isId(id)
      ? await fetch(`/ui/embed/${id}`, { credentials: "same-origin", headers: { Accept: "application/json" } })
      : null;
    if (!res || res.status === 404) {
      dom.classList.add("embed--none");
      dom.innerHTML = `<div class="embed__none">${iconMarkup(iLock)}<div><div class="embed__none-title">No access</div>
        <div class="embed__none-text">This view was deleted, or you cannot see what it shows.</div></div></div>`;
      return null;
    }
    if (!res.ok) throw new Error(String(res.status));
    e = await res.json();
  } catch {
    dom.innerHTML = `<div class="embed__none" role="alert">${iconMarkup(iAlert)}<div><div class="embed__none-title">This view could not be loaded</div>
      <button type="button" class="btn btn--secondary btn--sm" data-embed-retry>Try again</button></div></div>`;
    return null;
  }
  if (!dom.isConnected) return null;
  dom.classList.remove("embed--none");
  // Where the view lives: the controls of the selected block open it.
  dom.dataset.url = e.url;
  const title = e.saved ? e.name : e.source_title || "Untitled";
  dom.innerHTML = `
    <div class="embed__head">
      <span class="embed__icon">${iconMarkup(RENDERER_ICONS[e.renderer] ?? iTable)}</span>
      <span class="embed__name truncate">${escapeHtml(title)}</span>
      ${e.saved ? `<span class="embed__source truncate">${escapeHtml(e.source_title || "Untitled")}</span>` : ""}
      <span class="embed__spacer"></span>
      <a class="btn btn--subtle btn--sm" href="${escapeHtml(e.url)}" data-embed-open>${iconMarkup(iOpen)}<span>Open</span></a>
    </div>
    <div class="embed__body"></div>`;
  const body = dom.querySelector<HTMLElement>(".embed__body")!;
  const host = document.createElement("div");
  host.dataset.readonly = "";
  host.dataset.config = JSON.stringify(e.config ?? {});
  host.dataset.mounted = "1";
  let inner: Island;
  if (e.renderer === "grid") {
    host.className = "grid-host";
    host.dataset.table = e.source;
    host.dataset.viewId = e.saved ? e.id : `embed-${e.id}`;
    body.appendChild(host);
    const { mountGrid } = await import("./grid");
    if (!dom.isConnected) return null;
    inner = mountGrid(host);
  } else {
    host.className = "view-host";
    host.dataset.source = e.source;
    host.dataset.renderer = e.renderer;
    body.appendChild(host);
    const { mountView } = await import("./views");
    if (!dom.isConnected) return null;
    inner = mountView(host);
  }
  // Changes of the source arrive while the document is open.
  const offScope = addScopeSource(() => [e.source]);
  return {
    el: host,
    destroy() {
      offScope();
      inner.destroy();
    },
  };
}

/** A view shown live inside a document: read-only, with a link to where it lives. */
export const EmbeddedView = Node.create({
  name: "embeddedView",
  group: "block",
  atom: true,
  selectable: true,
  draggable: true,
  addAttributes() {
    return {
      id: {
        default: null,
        parseHTML: (el: HTMLElement) => el.getAttribute("data-embed"),
        renderHTML: (attrs: Record<string, unknown>) => (attrs.id ? { "data-embed": attrs.id } : {}),
      },
    };
  },
  parseHTML() {
    return [{ tag: "div[data-embed]" }];
  },
  renderHTML({ HTMLAttributes }) {
    return ["div", mergeAttributes({ class: "embed" }, HTMLAttributes)];
  },
  addNodeView() {
    return ({ node, editor, getPos }) => {
      const dom = document.createElement("div");
      dom.className = "embed";
      dom.contentEditable = "false";
      dom.dataset.embed = node.attrs.id ?? "";
      let island: Island | null = null;
      let gone = false;
      const load = () => {
        void mountEmbed(dom, String(node.attrs.id ?? "")).then((i) => {
          if (gone) i?.destroy();
          else island = i;
        });
      };
      dom.addEventListener("click", (ev) => {
        const t = ev.target as HTMLElement;
        if (t.closest("[data-embed-retry]")) load();
        // A click on the head (not on a control in it) selects the block as a whole.
        if (t.closest(".embed__head, .embed__none") && !t.closest("a, button")) {
          const pos = getPos();
          if (typeof pos === "number") editor.commands.setNodeSelection(pos);
        }
        const open = t.closest<HTMLAnchorElement>("[data-embed-open]");
        if (open && !(ev.ctrlKey || ev.metaKey || ev.shiftKey)) {
          ev.preventDefault();
          navigate(open.getAttribute("href")!);
        }
      });
      load();
      return {
        dom,
        // What happens inside belongs to the view, not to the text.
        stopEvent: () => true,
        ignoreMutation: () => true,
        destroy() {
          gone = true;
          island?.destroy();
        },
      };
    };
  },
});

// ---------------------------------------------------------------------------
// The picker: a table or a space, then one of its views
// ---------------------------------------------------------------------------

export function openEmbedPicker(editor: Editor, range?: Range) {
  const root = document.getElementById("dialog-root");
  if (!root) return;
  if (range) editor.chain().focus().deleteRange(range).run();
  const at = editor.state.selection.from;
  root.innerHTML = `
    <dialog class="dialog embed-picker" data-dialog aria-labelledby="embed-picker-title">
      <div class="dialog__form">
        <div class="dialog__header">
          <h2 class="dialog__title" id="embed-picker-title">Embed a view</h2>
          <button type="button" class="icon-btn" data-close aria-label="Close">${iconMarkup(iX)}</button>
        </div>
        <div class="dialog__body">
          <label class="embed-picker__search">${iconMarkup(iSearch, "icon icon--sm")}
            <input class="input" type="search" placeholder="Find a table or a space" aria-label="Find a table or a space" autocomplete="off"></label>
          <div class="embed-picker__list" role="listbox" aria-label="Tables and spaces"></div>
        </div>
      </div>
    </dialog>`;
  openDialogs(root);
  const d = root.querySelector("dialog")!;
  const input = d.querySelector<HTMLInputElement>("input")!;
  const list = d.querySelector<HTMLElement>(".embed-picker__list")!;
  const search = d.querySelector<HTMLElement>(".embed-picker__search")!;
  let seq = 0;

  const item = (id: string, icon: string, name: string, hint: string, attr: string) =>
    `<button type="button" class="slash-item" role="option" ${attr}="${escapeHtml(id)}">
      <span class="slash-item__icon">${iconMarkup(icon)}</span><span class="slash-item__name">${escapeHtml(name || "Untitled")}</span>
      <span class="slash-item__hint">${escapeHtml(hint)}</span></button>`;
  const message = (text: string) => `<div class="slash-menu__empty">${escapeHtml(text)}</div>`;

  const sources = async () => {
    const mine = ++seq;
    search.hidden = false;
    list.setAttribute("aria-busy", "true");
    try {
      const res = await fetch("/ui/embed-sources?q=" + encodeURIComponent(input.value), { credentials: "same-origin" });
      if (mine !== seq) return;
      if (!res.ok) throw new Error();
      const rows: { id: string; facet: string; title: string; hint: string }[] = await res.json();
      list.innerHTML = rows.length
        ? rows.map((r) => item(r.id, r.facet === "space" ? iFolder : iTable, r.title, r.hint, "data-source")).join("")
        : message(input.value ? "No table or space matches" : "There are no tables or spaces yet");
    } catch {
      if (mine === seq) list.innerHTML = message("The list could not be loaded. Try again.");
    } finally {
      if (mine === seq) list.removeAttribute("aria-busy");
    }
  };
  const viewsOf = async (source: string, title: string) => {
    const mine = ++seq;
    search.hidden = true;
    list.innerHTML = `<button type="button" class="embed-picker__back" data-back>${iconMarkup(iBack, "icon icon--sm")}<span class="truncate">${escapeHtml(title || "Untitled")}</span></button>`;
    try {
      const res = await fetch(`/ui/embed-views/${source}`, { credentials: "same-origin" });
      if (mine !== seq) return;
      if (!res.ok) throw new Error();
      const rows: { id: string; name: string; renderer: string }[] = await res.json();
      list.insertAdjacentHTML("beforeend", `<div class="menu-label">Views</div>` + rows.map((r) => item(r.id, RENDERER_ICONS[r.renderer] ?? iTable, r.name, r.renderer, "data-view-pick")).join(""));
      list.querySelector<HTMLElement>("[data-view-pick]")?.focus();
    } catch {
      if (mine === seq) list.insertAdjacentHTML("beforeend", message("The views could not be loaded. Try again."));
    }
  };

  let typing: number | undefined;
  input.addEventListener("input", () => {
    window.clearTimeout(typing);
    typing = window.setTimeout(() => void sources(), 150);
  });
  input.addEventListener("keydown", (ev) => {
    if (ev.key === "ArrowDown" || ev.key === "Enter") {
      ev.preventDefault();
      list.querySelector<HTMLElement>(".slash-item")?.focus();
    }
  });
  list.addEventListener("keydown", (ev) => {
    const items = [...list.querySelectorAll<HTMLElement>("button")];
    const i = items.indexOf(document.activeElement as HTMLElement);
    if (ev.key === "ArrowDown") {
      ev.preventDefault();
      items[Math.min(i + 1, items.length - 1)]?.focus();
    } else if (ev.key === "ArrowUp") {
      ev.preventDefault();
      if (i <= 0 && !search.hidden) input.focus();
      else items[Math.max(i - 1, 0)]?.focus();
    }
  });
  list.addEventListener("click", (ev) => {
    const t = ev.target as HTMLElement;
    if (t.closest("[data-back]")) {
      void sources().then(() => input.focus());
      return;
    }
    const src = t.closest<HTMLElement>("[data-source]");
    if (src) {
      // A search still on its way must not put the list of sources back.
      window.clearTimeout(typing);
      void viewsOf(src.dataset.source!, src.querySelector(".slash-item__name")?.textContent ?? "");
      return;
    }
    const pick = t.closest<HTMLElement>("[data-view-pick]");
    if (pick) {
      d.close();
      if (editor.isDestroyed) return;
      const pos = Math.min(at, editor.state.doc.content.size);
      editor.chain().focus().insertContentAt(pos, { type: "embeddedView", attrs: { id: pick.dataset.viewPick } }).run();
    }
  });
  void sources();
  input.focus();
}
