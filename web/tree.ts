// The sidebar tree: lazy children, remembered expansion, current page, inline rename,
// refresh on live events.

import htmx from "htmx.org";
import type Sortable from "sortablejs";
import { $$, request, toastError } from "./ui";
import { between } from "./logic/cells";

const EXPANDED_KEY = "facets.expanded";

function loadExpanded(): Set<string> {
  try {
    return new Set(JSON.parse(localStorage.getItem(EXPANDED_KEY) || "[]"));
  } catch {
    return new Set();
  }
}

function saveExpanded(set: Set<string>) {
  try {
    localStorage.setItem(EXPANDED_KEY, JSON.stringify([...set].slice(-200)));
  } catch {
    /* ignore */
  }
}

const expanded = loadExpanded();

function depthOf(item: HTMLElement): number {
  return parseInt(item.style.getPropertyValue("--depth") || "0", 10) || 0;
}

export function itemsFor(id: string): HTMLElement[] {
  return $$<HTMLElement>(`.tree-item[data-id="${id}"]`, document.getElementById("sidebar-nav") || document);
}

/** Loads the children of a tree item into its list. */
async function loadChildren(item: HTMLElement): Promise<void> {
  const id = item.dataset.id!;
  const list = item.querySelector<HTMLElement>(":scope > .tree-children");
  if (!list) return;
  const depth = depthOf(item) + 1;
  if (!list.children.length) {
    list.innerHTML = `<li class="tree-skeleton" style="--depth:${depth}"><div class="skeleton-row"><span class="skeleton skeleton--icon"></span><span class="skeleton" style="width:55%"></span></div></li>`;
  }
  try {
    const html = await request("GET", `/ui/tree/${id}?depth=${depth}`);
    list.innerHTML = html;
    htmx.process(list);
    markCurrent();
    mountSorting();
    // Re-open remembered descendants.
    for (const child of $$<HTMLElement>(":scope > .tree-item", list)) {
      if (expanded.has(child.dataset.id!) && child.hasAttribute("aria-expanded")) {
        child.setAttribute("aria-expanded", "true");
        void loadChildren(child);
      }
    }
  } catch (e: any) {
    if (e?.status === 404) {
      item.remove();
      return;
    }
    list.innerHTML = `<li class="tree-error" style="--depth:${depth}">Could not load. <button type="button" data-action="tree-retry">Retry</button></li>`;
  }
  notifyTreeChanged();
}

export async function setExpanded(item: HTMLElement, open: boolean) {
  if (!item.hasAttribute("aria-expanded")) return;
  const id = item.dataset.id!;
  item.setAttribute("aria-expanded", String(open));
  if (open) {
    expanded.add(id);
    await loadChildren(item);
  } else {
    expanded.delete(id);
    const list = item.querySelector<HTMLElement>(":scope > .tree-children");
    if (list) list.innerHTML = "";
    notifyTreeChanged();
  }
  saveExpanded(expanded);
}

/** Re-renders the children of a container wherever it is open in the tree. */
export async function refreshContainer(id: string) {
  if (id === "root") {
    await reloadRoot();
    return;
  }
  for (const item of itemsFor(id)) {
    if (item.getAttribute("aria-expanded") === "true") await loadChildren(item);
    else {
      // A leaf may have become expandable.
      try {
        const html: string = await request("GET", `/ui/tree/${id}?depth=${depthOf(item) + 1}`);
        const hasChildren = html.includes('class="tree-item"');
        if (hasChildren && !item.hasAttribute("aria-expanded") && item.dataset.facet !== "datatable") {
          await reloadRoot();
          return;
        }
        if (!hasChildren && item.hasAttribute("aria-expanded")) {
          item.removeAttribute("aria-expanded");
          const t = item.querySelector(":scope > .tree-row > .tree-toggle");
          if (t) t.outerHTML = '<span class="tree-toggle tree-toggle--leaf" aria-hidden="true"></span>';
        }
      } catch {
        /* ignore */
      }
    }
  }
}

/** Reloads the whole tree (keeps expansion). */
export async function reloadRoot() {
  const root = document.getElementById("tree-root");
  if (!root) return;
  const current = currentNode();
  try {
    const html = await request("GET", "/ui/tree/root" + (current ? `?current=${current}` : ""));
    root.outerHTML = html;
    const fresh = document.getElementById("tree-root");
    if (fresh) {
      htmx.process(fresh);
      restoreExpanded(fresh);
    }
    markCurrent();
    mountSorting();
  } catch {
    /* keep the old tree */
  }
  notifyTreeChanged();
}

function restoreExpanded(root: ParentNode) {
  for (const item of $$<HTMLElement>(".tree-item[aria-expanded='false']", root)) {
    if (expanded.has(item.dataset.id!)) void setExpanded(item, true);
  }
}

function currentNode(): string | null {
  return document.getElementById("page")?.dataset.node || null;
}

/** Highlights the current page and opens its ancestors. */
export async function markCurrent() {
  const page = document.getElementById("page");
  const current = page?.dataset.node || null;
  for (const row of $$(".tree-row.is-current")) row.classList.remove("is-current");
  for (const a of $$("#sidebar-nav .tree-link[aria-current]")) a.removeAttribute("aria-current");
  // Sidebar links to pages that are not in the tree (trash, my tickets).
  for (const link of $$<HTMLElement>("[data-nav]")) {
    if (page?.dataset.kind === link.dataset.nav) link.setAttribute("aria-current", "page");
    else link.removeAttribute("aria-current");
  }
  if (!current) return;
  for (const item of itemsFor(current)) {
    item.querySelector(":scope > .tree-row")?.classList.add("is-current");
    item.querySelector(":scope > .tree-row > .tree-link")?.setAttribute("aria-current", "page");
  }
}

/** Expands the ancestors of the current page (after an htmx navigation). */
export async function revealCurrent() {
  const page = document.getElementById("page");
  const path = (page?.dataset.path || "").split(",").filter(Boolean);
  for (const id of path.slice(0, -1)) {
    const item = itemsFor(id)[0];
    if (item && item.getAttribute("aria-expanded") === "false") await setExpanded(item, true);
  }
  markCurrent();
}

let changeListeners: Array<() => void> = [];
export function onTreeChanged(f: () => void) {
  changeListeners.push(f);
}
function notifyTreeChanged() {
  for (const f of changeListeners) f();
}

/** Ids the sidebar wants live updates for: expanded containers first, then visible items. */
export function treeScopes(): string[] {
  const nav = document.getElementById("sidebar-nav");
  if (!nav) return [];
  const open = $$<HTMLElement>(".tree-item[aria-expanded='true']", nav).map((i) => i.dataset.id!);
  const visible = $$<HTMLElement>(".tree-item", nav).map((i) => i.dataset.id!);
  return [...new Set([...open, ...visible])];
}

// ---------------------------------------------------------------------------
// Manual order: siblings are dragged, or moved with Alt and the up and down arrow keys
// ---------------------------------------------------------------------------

const sorted = new WeakMap<HTMLElement, Sortable>();
const siblings = (list: Element) => $$<HTMLElement>(":scope > .tree-item", list);
const positionOf = (el: Element | null | undefined) => (el instanceof HTMLElement && el.dataset.position ? Number(el.dataset.position) : null);

/** Stores the place `item` now has among its siblings; a refusal puts the list back. */
async function savePlace(item: HTMLElement) {
  const list = item.parentElement!;
  const all = siblings(list);
  const i = all.indexOf(item);
  const position = between(positionOf(all[i - 1]), positionOf(all[i + 1]));
  if (position === null) return;
  try {
    await request("POST", `/ui/nodes/${item.dataset.id}/reorder`, { position: String(position) });
    item.dataset.position = String(position);
  } catch (e) {
    toastError(e);
    await refreshContainer(item.dataset.container || "root");
  }
}

/** Moves a tree item one place up or down among its siblings. */
export async function moveInTree(item: HTMLElement, step: -1 | 1) {
  if (!item.hasAttribute("data-movable")) return;
  const list = item.parentElement!;
  const all = siblings(list);
  const other = all[all.indexOf(item) + step];
  if (!other) return;
  if (step < 0) list.insertBefore(item, other);
  else list.insertBefore(item, other.nextSibling);
  item.querySelector<HTMLElement>(":scope > .tree-row > .tree-link")?.focus();
  await savePlace(item);
}

/** Makes every list of the tree that is not sortable yet sortable among its own items. */
function mountSorting() {
  const nav = document.getElementById("sidebar-nav");
  if (!nav) return;
  const lists = $$<HTMLElement>(".tree[data-container='root'], .tree[data-container='root'] .tree-children", nav).filter((l) => !sorted.has(l));
  if (!lists.length) return;
  void import("sortablejs").then(({ default: SortableJs }) => {
    for (const list of lists) {
      if (sorted.has(list) || !list.isConnected) continue;
      sorted.set(
        list,
        SortableJs.create(list, {
          animation: 120,
          // Among its siblings only: another container is "Move to…".
          group: { name: "tree", pull: false, put: false },
          draggable: ".tree-item[data-movable]",
          filter: ".tree-actions, .tree-toggle, .tree-rename",
          preventOnFilter: false,
          delay: 150,
          delayOnTouchOnly: true,
          fallbackTolerance: 4,
          ghostClass: "is-ghost",
          chosenClass: "is-chosen",
          onEnd: (ev) => {
            const item = ev.item as HTMLElement;
            if (ev.from !== ev.to || ev.oldIndex === ev.newIndex) return;
            void savePlace(item);
          },
        }),
      );
    }
  });
}

// ---------------------------------------------------------------------------
// Inline rename
// ---------------------------------------------------------------------------

export function startRename(id: string) {
  const item = itemsFor(id)[0];
  const link = item?.querySelector<HTMLAnchorElement>(":scope > .tree-row > .tree-link");
  const titleEl = link?.querySelector<HTMLElement>(".tree-title");
  if (!item || !link || !titleEl) return;
  const old = titleEl.textContent || "";
  const input = document.createElement("input");
  input.className = "tree-rename";
  input.value = old === "Untitled" ? "" : old;
  input.placeholder = "Untitled";
  input.setAttribute("aria-label", "New name");
  link.hidden = true;
  link.insertAdjacentElement("afterend", input);
  input.focus();
  input.select();
  let done = false;
  const finish = async (save: boolean) => {
    if (done) return;
    done = true;
    const value = input.value.trim();
    input.remove();
    link.hidden = false;
    if (!save || value === old) {
      link.focus();
      return;
    }
    try {
      const r = await request("POST", `/ui/nodes/${id}/rename`, { title: value });
      applyTitle(id, r?.title ?? value);
    } catch (e) {
      toastError(e);
    }
    link.focus();
  };
  input.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter") {
      ev.preventDefault();
      void finish(true);
    } else if (ev.key === "Escape") {
      ev.preventDefault();
      ev.stopPropagation();
      void finish(false);
    }
  });
  input.addEventListener("blur", () => void finish(true));
}

/** Updates a title everywhere it is shown (sidebar, breadcrumb, lists, page title). */
export function applyTitle(id: string, title: string, exceptInput?: HTMLElement) {
  const shown = title.trim() || "Untitled";
  for (const el of $$(`[data-title-of="${id}"]`)) el.textContent = shown;
  for (const el of $$<HTMLTextAreaElement>(`[data-title-input][data-id="${id}"]`)) {
    if (el !== exceptInput && document.activeElement !== el) {
      el.value = title;
      el.dispatchEvent(new Event("autosize"));
    }
  }
  const page = document.getElementById("page");
  if (page?.dataset.node === id) document.title = `${shown} · Facets`;
}

// ---------------------------------------------------------------------------

export function initTree() {
  document.addEventListener("click", (ev) => {
    const t = ev.target as HTMLElement;
    const toggle = t.closest<HTMLElement>("[data-action='tree-toggle']");
    if (toggle) {
      ev.preventDefault();
      const item = toggle.closest<HTMLElement>(".tree-item")!;
      void setExpanded(item, item.getAttribute("aria-expanded") !== "true");
      return;
    }
    const retry = t.closest<HTMLElement>("[data-action='tree-retry']");
    if (retry) {
      const item = retry.closest<HTMLElement>(".tree-item");
      if (item) void loadChildren(item);
    }
  });
  // Keyboard: arrows move between items, Right/Left expand and collapse.
  document.getElementById("sidebar-nav")?.addEventListener("keydown", (ev) => {
    const link = (ev.target as HTMLElement).closest<HTMLElement>(".tree-link");
    if (!link) return;
    const item = link.closest<HTMLElement>(".tree-item")!;
    const links = $$<HTMLElement>(".tree-link", document.getElementById("sidebar-nav")!).filter((l) => l.offsetParent !== null);
    const i = links.indexOf(link);
    if (ev.altKey && (ev.key === "ArrowUp" || ev.key === "ArrowDown")) {
      ev.preventDefault();
      void moveInTree(item, ev.key === "ArrowUp" ? -1 : 1);
    } else if (ev.key === "ArrowDown") {
      ev.preventDefault();
      links[i + 1]?.focus();
    } else if (ev.key === "ArrowUp") {
      ev.preventDefault();
      links[i - 1]?.focus();
    } else if (ev.key === "ArrowRight") {
      ev.preventDefault();
      if (item.getAttribute("aria-expanded") === "false") void setExpanded(item, true);
      else links[i + 1]?.focus();
    } else if (ev.key === "ArrowLeft") {
      ev.preventDefault();
      if (item.getAttribute("aria-expanded") === "true") void setExpanded(item, false);
      else item.parentElement?.closest<HTMLElement>(".tree-item")?.querySelector<HTMLElement>(".tree-link")?.focus();
    } else if (ev.key === "F2") {
      ev.preventDefault();
      startRename(item.dataset.id!);
    }
  });
  const root = document.getElementById("tree-root");
  if (root) restoreExpanded(root);
  mountSorting();
  document.body.addEventListener("htmx:afterSettle", (ev: any) => {
    if (ev.target?.id === "tree-root" || ev.detail?.elt?.id === "tree-root") {
      const fresh = document.getElementById("tree-root");
      if (fresh) restoreExpanded(fresh);
      markCurrent();
      mountSorting();
      notifyTreeChanged();
    }
  });
}
