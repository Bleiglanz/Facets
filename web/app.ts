// The application shell: htmx setup, sidebar, menus, dialogs, panels, toasts, live updates,
// page titles, delete with undo, and the editor and grid islands (loaded on demand).

import htmx from "htmx.org";
import { $, $$, closeDialogs, closeMenu, conflictField, fieldError, initDialogs, initMenus, openDialogs, request, setBusy, submitControls, toast, toastError, withBusy } from "./ui";
import { applyTitle, initTree, itemsFor, markCurrent, onTreeChanged, refreshContainer, reloadRoot, revealCurrent, startRename, treeScopes } from "./tree";
import { initShare } from "./share";
import { initTags } from "./tags";
import { applyUnread, initUnread } from "./unread";
import { initSession } from "./session";
import { initFiles } from "./files";
import { initTickets } from "./tickets";
import { initViewBar } from "./viewbar";
import { initRowFormEvents, initRowForms } from "./rowform";
import { onLive, onResync, reportConnectionOk, reportConnectionTrouble, resubscribe, setPageScopes, setTreeScopes, type LiveEvent } from "./live";
import { accessChanged, type PageAccess } from "./logic/access";

htmx.config.allowEval = false;
htmx.config.allowScriptTags = false;
htmx.config.includeIndicatorStyles = false;
htmx.config.historyCacheSize = 0;
htmx.config.selfRequestsOnly = true;
htmx.config.scrollIntoViewOnBoost = false;
htmx.config.defaultSwapStyle = "innerHTML";

const isMac = /Mac|iPhone|iPad/.test(navigator.platform);

// ---------------------------------------------------------------------------
// Islands: editors and grids mount on demand and are destroyed with their page or panel.
// ---------------------------------------------------------------------------

export interface Island {
  el: HTMLElement;
  destroy(): void;
}

const islands: Island[] = [];

async function mountIslands(root: ParentNode) {
  const editors = $$<HTMLElement>("[data-editor]:not([data-mounted])", root);
  const grids = $$<HTMLElement>("[data-grid]:not([data-mounted])", root);
  const lists = $$<HTMLElement>("[data-messages]:not([data-mounted])", root);
  const views = $$<HTMLElement>("[data-view]:not([data-mounted])", root);
  const flows = $$<HTMLElement>("[data-workflow-editor]:not([data-mounted])", root);
  for (const el of [...editors, ...grids, ...lists, ...views, ...flows]) el.dataset.mounted = "1";
  if (flows.length) {
    const { mountWorkflowEditor } = await import("./workflows");
    for (const el of flows) islands.push(mountWorkflowEditor(el));
  }
  if (editors.length) {
    const { mountEditor } = await import("./editor");
    for (const el of editors) islands.push(mountEditor(el));
  }
  if (grids.length) {
    const { mountGrid } = await import("./grid");
    for (const el of grids) islands.push(mountGrid(el));
  }
  if (views.length) {
    const { mountView } = await import("./views");
    for (const el of views) islands.push(mountView(el));
  }
  if (lists.length) {
    const { mountMessages } = await import("./messages");
    for (const el of lists) islands.push(mountMessages(el));
  }
}

function destroyIslands(root: Element) {
  for (let i = islands.length - 1; i >= 0; i--) {
    if (root.contains(islands[i].el)) {
      try {
        islands[i].destroy();
      } catch (e) {
        console.error(e);
      }
      islands.splice(i, 1);
    }
  }
}

// ---------------------------------------------------------------------------
// Navigation
// ---------------------------------------------------------------------------

/** An htmx navigation (like a boosted link click). */
export function navigate(url: string) {
  const a = document.createElement("a");
  a.href = url;
  a.hidden = true;
  (document.getElementById("main") || document.body).appendChild(a);
  htmx.process(a);
  a.click();
  a.remove();
}

/** Re-fetches the current page and returns its parsed `#page`, without swapping. */
export async function fetchCurrentPage(): Promise<HTMLElement | null> {
  try {
    const res = await fetch(location.pathname + location.search, {
      headers: { "HX-Request": "true", "HX-Boosted": "true" },
      credentials: "same-origin",
    });
    if (!res.ok) return null;
    const doc = new DOMParser().parseFromString(await res.text(), "text/html");
    return doc.getElementById("page");
  } catch {
    return null;
  }
}

// ---------------------------------------------------------------------------
// Page titles: autosize, debounced save, Enter moves into the body.
// ---------------------------------------------------------------------------

function autosize(el: HTMLTextAreaElement) {
  el.style.height = "auto";
  el.style.height = el.scrollHeight + "px";
}

/** Moves the focus from the title into the body editor, once it has mounted. */
function focusBody(tries = 50) {
  const editor = document.querySelector<HTMLElement>("#page .editor-host.is-ready .ProseMirror");
  if (editor) editor.focus();
  else if (tries > 0 && document.querySelector("#page .editor-host")) setTimeout(() => focusBody(tries - 1), 100);
}

function initTitles(root: ParentNode) {
  for (const el of $$<HTMLTextAreaElement>("textarea[data-title-input]", root)) {
    autosize(el);
    el.addEventListener("autosize", () => autosize(el));
    if (el.readOnly) continue;
    const id = el.dataset.id!;
    let timer: number | undefined;
    let saved = el.value;
    const save = async () => {
      clearTimeout(timer);
      const value = el.value.replace(/\s*\n\s*/g, " ");
      if (value === saved) return;
      try {
        const r = await request("POST", `/ui/nodes/${id}/rename`, { title: value });
        saved = value;
        applyTitle(id, r?.title ?? value, el);
      } catch (e) {
        toastError(e);
      }
    };
    el.addEventListener("input", () => {
      autosize(el);
      applyTitle(id, el.value, el);
      clearTimeout(timer);
      timer = window.setTimeout(save, 600);
    });
    el.addEventListener("blur", () => void save());
    el.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter") {
        ev.preventDefault();
        void save();
        focusBody();
      }
    });
  }
}

/** The topic of a channel: saved when the field is left or Enter is pressed. */
function initTopics(root: ParentNode) {
  for (const el of $$<HTMLInputElement>("input[data-topic-input]", root)) {
    let saved = el.value;
    const save = async () => {
      const value = el.value.trim();
      if (value === saved) return;
      try {
        await request("POST", `/ui/channels/${el.dataset.id}/topic`, { topic: value });
        saved = value;
      } catch (e) {
        el.value = saved;
        toastError(e);
      }
    };
    el.addEventListener("blur", () => void save());
    el.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter") {
        ev.preventDefault();
        el.blur();
      } else if (ev.key === "Escape") {
        el.value = saved;
        el.blur();
      }
    });
  }
}

/** After creating an object (?new=1): focus the title, select "Untitled". */
function focusNewTitle() {
  const url = new URL(location.href);
  if (!url.searchParams.has("new")) return;
  url.searchParams.delete("new");
  history.replaceState(history.state, "", url.pathname + url.search + url.hash);
  const title = $<HTMLTextAreaElement>("#page textarea[data-title-input]");
  if (title && !title.readOnly) {
    title.focus();
    title.select();
  }
}

// ---------------------------------------------------------------------------
// Delete with undo, restore
// ---------------------------------------------------------------------------

async function deleteNode(id: string) {
  let r: { container: string | null; container_url: string | null };
  try {
    r = await request("POST", `/ui/nodes/${id}/delete`);
  } catch (e) {
    toastError(e);
    return;
  }
  for (const item of itemsFor(id)) item.remove();
  if (r.container) void refreshContainer(r.container);
  const page = document.getElementById("page");
  const path = (page?.dataset.path || "").split(",");
  const wasHere = location.pathname + location.search;
  const leave = page?.dataset.node === id || path.includes(id);
  if (leave) navigate(r.container_url || "/");
  for (const row of $$(`#children [data-id="${id}"]`)) row.closest("li")?.remove();
  toast("Moved to Trash", {
    action: {
      label: "Undo",
      run: async () => {
        try {
          await request("POST", `/ui/nodes/${id}/restore`);
          if (r.container) await refreshContainer(r.container);
          else await reloadRoot();
          if (leave) navigate(wasHere);
          else refreshPage();
          toast("Restored", { kind: "success" });
        } catch (e) {
          toastError(e);
        }
      },
    },
  });
}

async function restoreFromTrash(btn: HTMLElement) {
  const id = btn.dataset.id!;
  await withBusy(btn, async () => {
    try {
      await request("POST", `/ui/nodes/${id}/restore`);
      const li = btn.closest("li");
      li?.remove();
      toast("Restored", { kind: "success" });
      void reloadRoot();
      const list = document.getElementById("trash-list");
      if (list && !list.children.length) refreshPage();
    } catch (e) {
      toastError(e);
    }
  });
}

// ---------------------------------------------------------------------------
// Live updates per page kind
// ---------------------------------------------------------------------------

let refreshTimer: number | undefined;
/** Refreshes the dynamic parts of the current page (children, title, state, meta). */
/** What a page (shown, or fetched again) lets its reader edit. */
function pageAccess(page: HTMLElement): PageAccess {
  const title = page.querySelector<HTMLTextAreaElement>("textarea[data-title-input]");
  const editors: Record<string, boolean> = {};
  for (const h of page.querySelectorAll<HTMLElement>("[data-editor][data-object]")) {
    editors[`${h.dataset.object}/${h.dataset.column}`] = h.dataset.editable === "true";
  }
  return { title: title ? !title.readOnly : null, editors };
}

export function refreshPage() {
  clearTimeout(refreshTimer);
  refreshTimer = window.setTimeout(async () => {
    const fresh = await fetchCurrentPage();
    const page = document.getElementById("page");
    if (!page) return;
    if (!fresh) {
      // Gone or no longer readable.
      const res = await fetch(location.pathname, { method: "HEAD", credentials: "same-origin" }).catch(() => null);
      if (res && res.status === 404) navigate(location.pathname);
      return;
    }
    if (fresh.dataset.node !== page.dataset.node) return;
    // What the reader may change here is different now (rights were lowered or raised
    // while the page is open): the page is rendered again as the server gives it.
    if (accessChanged(pageAccess(page), pageAccess(fresh))) {
      void htmx.ajax("get", location.pathname + location.search, { target: "#page", swap: "outerHTML", headers: { "HX-Boosted": "true" } });
      return;
    }
    // The topic of a channel, unless it is being edited here.
    const topic = page.querySelector<HTMLInputElement>("input[data-topic-input]");
    const freshTopic = fresh.querySelector<HTMLInputElement>("input[data-topic-input]");
    if (topic && freshTopic && document.activeElement !== topic && topic.value !== freshTopic.value) {
      topic.replaceWith(freshTopic);
      initTopics(page);
    }
    for (const sel of ["#children", "nav.tabs", ".viewbar .subtabs", "#state-widget", ".page-meta", "#trash-list", ".channel__members", ".channel__topic--static"]) {
      const a = page.querySelector(sel);
      const b = fresh.querySelector(sel);
      if (a && b && a.outerHTML !== b.outerHTML) {
        a.replaceWith(b);
        htmx.process(b as HTMLElement);
      }
    }
    const title = fresh.querySelector<HTMLTextAreaElement>("textarea[data-title-input]");
    if (title && page.dataset.node) applyTitle(page.dataset.node, title.value);
    const crumbs = fresh.querySelector(".breadcrumb");
    const oldCrumbs = page.querySelector(".breadcrumb");
    if (crumbs && oldCrumbs && crumbs.outerHTML !== oldCrumbs.outerHTML) oldCrumbs.replaceWith(crumbs);
  }, 250);
}

function onPageEvent(e: LiveEvent) {
  const page = document.getElementById("page");
  if (!page) return;
  const node = page.dataset.node;
  const kind = page.dataset.kind;
  if (!node) return;
  // Also when something listed here changed elsewhere: moved out of this space.
  const listed = kind === "space" && !!page.querySelector(`#children [data-id="${CSS.escape(e.object)}"]`);
  if (kind === "space" && (e.container === node || e.object === node || listed)) refreshPage();
  if ((kind === "document" || kind === "row" || kind === "ticket" || kind === "table" || kind === "channel") && e.object === node) refreshPage();
}

const pendingTree = new Set<string>();
let treeTimer: number | undefined;
function onTreeEvent(e: LiveEvent) {
  const nav = document.getElementById("sidebar-nav");
  if (!nav) return;
  // A message in a channel changes nothing in the tree (its unread count is kept elsewhere).
  const inside = e.container ? itemsFor(e.container)[0] : undefined;
  if (inside?.dataset.facet === "channel" && !itemsFor(e.object).length) return;
  if (nav.querySelector(`.tree-item[data-id="${e.object}"]`) || nav.querySelector(`.tree-item[data-id="${e.container}"]`)) {
    // Title changes, new children, moves and deletions: refresh the affected containers.
    const inTree = itemsFor(e.object)[0];
    if (inTree?.dataset.container) pendingTree.add(inTree.dataset.container);
    else if (inTree && !inTree.dataset.container) pendingTree.add("root");
    if (e.container) pendingTree.add(e.container);
    clearTimeout(treeTimer);
    treeTimer = window.setTimeout(async () => {
      const ids = [...pendingTree];
      pendingTree.clear();
      if (ids.includes("root")) {
        await reloadRoot();
        return;
      }
      for (const id of ids) {
        if (itemsFor(id).length) await refreshContainer(id);
      }
    }, 200);
  }
}

// ---------------------------------------------------------------------------
// Page lifecycle
// ---------------------------------------------------------------------------

function initPage(page: HTMLElement) {
  initTitles(page);
  initTopics(page);
  applyUnread();
  // A thread belongs to its channel: it closes when another page is opened.
  const thread = document.querySelector<HTMLElement>("#panel-root [data-thread]");
  if (thread && thread.dataset.threadChannel !== page.dataset.node) closePanel();
  initRowForms(page);
  focusNewTitle();
  void mountIslands(page);
  const scopes = (page.dataset.scopes || "").split(",").filter(Boolean);
  setPageScopes(scopes);
  void revealCurrent();
  closeDrawer();
  updateRelativeTimes();
}

function updateRelativeTimes() {
  const now = Date.now();
  for (const el of $$<HTMLTimeElement>("time[data-relative]")) {
    const t = Date.parse(el.dateTime);
    if (!isNaN(t)) el.textContent = relative(now - t, new Date(t));
  }
}

function relative(ms: number, d: Date): string {
  const s = Math.round(ms / 1000);
  if (s < 45) return "just now";
  const m = Math.round(s / 60);
  if (m < 60) return m <= 1 ? "1 minute ago" : `${m} minutes ago`;
  const h = Math.floor(m / 60);
  if (h < 24) return h === 1 ? "1 hour ago" : `${h} hours ago`;
  const days = Math.floor(h / 24);
  if (days === 1) return "yesterday";
  if (days < 7) return `${days} days ago`;
  return d.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" });
}

// ---------------------------------------------------------------------------
// Sidebar, drawer, theme, keyboard
// ---------------------------------------------------------------------------

function toggleSidebar() {
  if (window.matchMedia("(max-width: 899px)").matches) {
    document.documentElement.classList.toggle("drawer-open");
    return;
  }
  const collapsed = document.documentElement.classList.toggle("sidebar-collapsed");
  try {
    localStorage.setItem("facets.sidebar", collapsed ? "collapsed" : "open");
  } catch {
    /* ignore */
  }
}

function closeDrawer() {
  document.documentElement.classList.remove("drawer-open");
}

function setTheme(choice: string) {
  const root = document.documentElement;
  if (choice === "light" || choice === "dark") root.dataset.theme = choice;
  else delete root.dataset.theme;
  try {
    if (choice === "system") localStorage.removeItem("facets.theme");
    else localStorage.setItem("facets.theme", choice);
  } catch {
    /* ignore */
  }
  window.dispatchEvent(new Event("facets:theme"));
}

async function openPalette() {
  const { openPalette } = await import("./palette");
  openPalette(navigate);
}

// ---------------------------------------------------------------------------
// Side panel (#panel-root)
// ---------------------------------------------------------------------------

export function closePanel() {
  const root = document.getElementById("panel-root");
  const panel = root?.querySelector<HTMLElement>(".panel");
  if (!root || !panel) return;
  panel.classList.remove("is-open");
  destroyIslands(root);
  setTimeout(() => {
    // Only this panel: another one may have been opened meanwhile.
    if (!panel.classList.contains("is-open")) panel.remove();
  }, 220);
}

function openPanels(root: ParentNode) {
  for (const p of $$<HTMLElement>(".panel", root)) {
    requestAnimationFrame(() => p.classList.add("is-open"));
    p.querySelector<HTMLElement>("[autofocus], .panel__header button")?.focus({ preventScroll: true });
  }
}

// ---------------------------------------------------------------------------

function init() {
  // First: every later request is looked at.
  initSession();
  initMenus();
  initDialogs();
  initTree();
  setTreeScopes(treeScopes);
  onTreeChanged(() => resubscribe());
  initUnread();
  initFiles();
  initTickets();
  initViewBar();
  onTreeChanged(() => applyUnread());
  onLive(onPageEvent);
  onLive(onTreeEvent);
  // After a gap in the event stream: refetch the page and the open tree containers.
  onResync(() => {
    refreshPage();
    void (async () => {
      for (const id of treeScopes()) await refreshContainer(id);
    })();
  });
  initRowFormEvents();
  initShare();
  initTags();

  if (isMac) for (const k of $$("[data-mod-key]")) k.textContent = "⌘K";

  document.addEventListener("click", (ev) => {
    const t = (ev.target as HTMLElement).closest<HTMLElement>("[data-action], [data-theme-choice], [data-close-panel]");
    if (!t) return;
    if (t.dataset.themeChoice) {
      setTheme(t.dataset.themeChoice);
      return;
    }
    if (t.hasAttribute("data-close-panel")) {
      closePanel();
      return;
    }
    switch (t.dataset.action) {
      case "toggle-sidebar":
        toggleSidebar();
        break;
      case "open-drawer":
        document.documentElement.classList.add("drawer-open");
        break;
      case "close-drawer":
        closeDrawer();
        break;
      case "palette":
        void openPalette();
        break;
      case "rename":
        closeMenu();
        startRename(t.dataset.id!);
        break;
      case "delete":
        closeMenu();
        void deleteNode(t.dataset.id!);
        break;
      case "restore":
        void restoreFromTrash(t);
        break;
      default:
        return;
    }
    ev.preventDefault();
  });

  document.addEventListener("keydown", (ev) => {
    const mod = isMac ? ev.metaKey : ev.ctrlKey;
    if (mod && !ev.altKey && (ev.key === "k" || ev.key === "K")) {
      ev.preventDefault();
      void openPalette();
    } else if (mod && ev.key === "\\") {
      ev.preventDefault();
      toggleSidebar();
    } else if (ev.key === "Escape") {
      if (document.documentElement.classList.contains("drawer-open")) closeDrawer();
      else if (!document.querySelector("dialog[open]") && document.querySelector("#panel-root .panel.is-open")) closePanel();
    }
  });

  // Move dialog: Enter in the filter picks the only enabled match, never an arbitrary row.
  document.addEventListener("keydown", (ev) => {
    const input = ev.target as HTMLElement;
    if (ev.key !== "Enter" || !input.matches?.("[data-picker-filter]")) return;
    ev.preventDefault();
    const rows = $$<HTMLButtonElement>(".picker-row:not([disabled])", input.closest("dialog")!).filter(
      (b) => !b.closest(".picker-item[hidden]") && (b.closest<HTMLElement>(".picker-item")!.dataset.title || "").includes((input as HTMLInputElement).value.trim().toLowerCase()),
    );
    if (rows.length !== 1) return;
    // The dialog may have been swapped in a moment ago: make sure its controls are wired.
    htmx.process(input.closest("dialog")!);
    rows[0].click();
  });

  // Move dialog: filter the picker.
  document.addEventListener("input", (ev) => {
    const input = ev.target as HTMLInputElement;
    if (!input.matches("[data-picker-filter]")) return;
    const q = input.value.trim().toLowerCase();
    const dialog = input.closest("dialog")!;
    for (const li of $$<HTMLElement>(".picker-item", dialog)) {
      const own = (li.dataset.title || "").includes(q);
      const sub = $$<HTMLElement>(".picker-item", li).some((c) => (c.dataset.title || "").includes(q));
      li.hidden = !!q && !own && !sub;
    }
  });

  // htmx: errors become toasts; failed navigations still show their error page.
  document.body.addEventListener("htmx:beforeSwap", (ev: any) => {
    const d = ev.detail;
    const boosted = d.boosted || d.requestConfig?.boosted;
    if (boosted && d.xhr && [403, 404, 500].includes(d.xhr.status)) {
      d.shouldSwap = true;
      d.isError = false;
    }
    if (d.target?.id === "page") destroyIslands(d.target);
  });
  document.body.addEventListener("htmx:responseError", (ev: any) => {
    const xhr: XMLHttpRequest = ev.detail.xhr;
    if (xhr.status === 401) {
      window.location.href = "/login?next=" + encodeURIComponent(location.pathname);
      return;
    }
    const boosted = ev.detail.boosted || ev.detail.requestConfig?.boosted;
    if (boosted && [403, 404, 500].includes(xhr.status)) return;
    if (xhr.status === 409) {
      // A name that is taken: said at the field, not in a toast.
      const form = (ev.detail.elt as HTMLElement).closest<HTMLElement>("form");
      const field = form && conflictField(form);
      if (field) {
        fieldError(field, (xhr.responseText || "This already exists").slice(0, 300));
        return;
      }
    }
    const msg = xhr.status === 403 ? "You don't have permission to do that" : xhr.status === 503 ? "The server is busy. Try again in a moment." : xhr.status >= 500 ? "Something went wrong. Please try again." : (xhr.responseText || "That did not work.").slice(0, 300);
    toast(msg, { kind: "error" });
  });
  document.body.addEventListener("htmx:sendError", () => {
    reportConnectionTrouble();
    toast("You appear to be offline. Try again when the connection is back.", { kind: "error" });
  });
  document.body.addEventListener("htmx:afterRequest", (ev: any) => {
    if (ev.detail.successful) reportConnectionOk();
  });
  // Every control that sends a request is disabled and shows progress until the answer
  // is there, so a second click cannot send it again.
  const pending = new WeakMap<XMLHttpRequest, HTMLElement[]>();
  document.body.addEventListener("htmx:beforeRequest", (ev: any) => {
    const elt: HTMLElement = ev.detail.elt;
    const submitter: HTMLElement | undefined = ev.detail.requestConfig?.triggeringEvent?.submitter;
    const controls = submitControls(elt);
    if (submitter && !controls.includes(submitter)) controls.push(submitter);
    if (!controls.length || !ev.detail.xhr) return;
    for (const c of controls) setBusy(c, true);
    pending.set(ev.detail.xhr, controls);
  });
  document.body.addEventListener("htmx:afterRequest", (ev: any) => {
    const controls = ev.detail.xhr && pending.get(ev.detail.xhr);
    if (!controls) return;
    pending.delete(ev.detail.xhr);
    for (const c of controls) setBusy(c, false);
  });
  // Plain forms (sign in): the page is replaced by the answer.
  document.addEventListener("submit", (ev) => {
    const form = ev.target as HTMLFormElement;
    if (ev.defaultPrevented || form.method === "dialog" || form.matches("[hx-post], [hx-get], [hx-put], [hx-patch], [hx-delete]")) return;
    const controls = submitControls(form);
    setTimeout(() => controls.forEach((c) => setBusy(c, true)));
    window.addEventListener("pageshow", () => controls.forEach((c) => setBusy(c, false)), { once: true });
  });
  document.body.addEventListener("htmx:load", (ev: any) => {
    const elt: HTMLElement = ev.detail.elt;
    if (elt.id === "page") initPage(elt);
  });
  document.body.addEventListener("htmx:afterSwap", (ev: any) => {
    const target: HTMLElement = ev.detail.target;
    if (target.id === "dialog-root") {
      openDialogs(target);
    } else if (target.id === "panel-root") {
      openPanels(target);
      initRowForms(target);
      void mountIslands(target);
    }
  });
  // Server-sent triggers (HX-Trigger).
  document.body.addEventListener("toast", (ev: any) => toast(ev.detail.message, { kind: ev.detail.kind }));
  document.body.addEventListener("close-dialog", () => closeDialogs());
  document.body.addEventListener("moved", (ev: any) => {
    const d = ev.detail;
    for (const item of itemsFor(d.id)) item.remove();
    void (async () => {
      if (d.from) await refreshContainer(d.from);
      await refreshContainer(d.to);
      const page = document.getElementById("page");
      const path = (page?.dataset.path || "").split(",");
      if (page?.dataset.node === d.id || path.includes(d.id)) navigate(location.pathname);
      else refreshPage();
    })();
  });

  setInterval(updateRelativeTimes, 60_000);

  const page = document.getElementById("page");
  if (page) initPage(page);
  else void markCurrent();
}

if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", init);
else init();
