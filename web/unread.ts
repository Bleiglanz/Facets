// Unread counts in the sidebar and the "Direct messages" section. Channels shown in the
// sidebar and the caller's own principal id are live scopes: a message in one of them, a
// read marker set in another tab, or a conversation someone opened refreshes the counts.

import htmx from "htmx.org";
import { addScopeSource, onLive, onResync, onStreamOpen, resubscribe, type LiveEvent } from "./live";
import { $$ } from "./ui";

let counts: Record<string, number> = {};
/** Channels to listen to, also when their space is collapsed in the sidebar. */
let watch: string[] = [];
/** For each unread channel, the places it is inside, outermost first. */
let parents: Record<string, string[]> = {};
let timer: number | undefined;
/** Unread notifications. */
let inbox = 0;

const me = () => document.body.dataset.user || "";

function channelIds(): string[] {
  const tree = $$<HTMLElement>('#sidebar-nav .tree-item[data-facet="channel"]').map((el) => el.dataset.id || "");
  const dms = $$<HTMLElement>("#sidebar-nav .dm-item").map((el) => el.dataset.channel || "");
  return [...new Set([...tree, ...dms, ...watch])].filter(Boolean);
}

function setBadge(row: HTMLElement | null, n: number, before?: Element | null) {
  if (!row) return;
  let badge = row.querySelector<HTMLElement>(":scope > .unread-badge");
  row.classList.toggle("is-unread", n > 0);
  if (n <= 0) {
    badge?.remove();
    return;
  }
  if (!badge) {
    badge = document.createElement("span");
    badge.className = "unread-badge";
    if (before) before.before(badge);
    else row.append(badge);
  }
  badge.textContent = n > 99 ? "99+" : String(n);
  badge.setAttribute("aria-label", `${n} unread`);
}

/** Shows the known counts on the channels of the sidebar, and marks the open conversation. */
export function applyUnread() {
  setBadge(document.querySelector<HTMLElement>('.sidebar-link[data-nav="inbox"]'), inbox);
  const page = document.getElementById("page");
  const open = page?.dataset.kind === "channel" ? page.dataset.node : undefined;
  // The channel being read does not flash a badge while its messages arrive.
  const reading = (id: string) => id === open && document.visibilityState === "visible";
  for (const item of $$<HTMLElement>('#sidebar-nav .tree-item[data-facet="channel"]')) {
    const id = item.dataset.id || "";
    const row = item.querySelector<HTMLElement>(":scope > .tree-row");
    setBadge(row, reading(id) ? 0 : counts[id] || 0, row?.querySelector(".tree-actions"));
  }
  // An unread channel that is not on screen marks the nearest place that is.
  const inTree = (id: string) => document.querySelector<HTMLElement>(`#sidebar-nav .tree-item[data-id="${CSS.escape(id)}"] > .tree-row`);
  for (const row of $$<HTMLElement>("#sidebar-nav .tree-row.has-unread-inside")) {
    row.classList.remove("has-unread-inside");
    row.querySelector(":scope > .unread-dot")?.remove();
  }
  for (const [id, n] of Object.entries(counts)) {
    if (n <= 0 || reading(id) || inTree(id)) continue;
    const place = [...(parents[id] ?? [])].reverse().find((p) => inTree(p));
    const row = place ? inTree(place) : null;
    if (!row || row.classList.contains("has-unread-inside")) continue;
    row.classList.add("has-unread-inside");
    const dot = document.createElement("span");
    dot.className = "unread-dot";
    dot.setAttribute("role", "img");
    dot.setAttribute("aria-label", "Unread messages inside");
    const actions = row.querySelector(".tree-actions");
    if (actions) actions.before(dot);
    else row.append(dot);
  }
  for (const item of $$<HTMLElement>("#sidebar-nav .dm-item")) {
    const id = item.dataset.channel || "";
    const link = item.querySelector<HTMLElement>(".dm-link");
    setBadge(link, reading(id) ? 0 : counts[id] || 0);
    link?.classList.toggle("is-current", id === open);
    if (id === open) link?.setAttribute("aria-current", "page");
    else link?.removeAttribute("aria-current");
  }
}

async function refresh() {
  // The login page loads this script too; nobody is signed in there and there is no sidebar.
  if (!me()) return;
  try {
    const [unread, dms] = await Promise.all([
      fetch("/ui/unread", { credentials: "same-origin", headers: { Accept: "application/json" } }),
      fetch("/ui/dm", { credentials: "same-origin" }),
    ]);
    if (unread.ok) {
      const r = await unread.json();
      const before = watch.join(",");
      counts = r.channels ?? {};
      parents = r.parents ?? {};
      watch = r.watch ?? [];
      inbox = r.inbox ?? 0;
      if (watch.join(",") !== before) resubscribe();
    }
    if (dms.ok) {
      const html = await dms.text();
      const t = document.createElement("template");
      t.innerHTML = html;
      const fresh = t.content.firstElementChild as HTMLElement | null;
      const old = document.getElementById("dm-root");
      // Compared without the marks this module adds itself.
      const key = (el: Element) => $$<HTMLElement>(".dm-item", el).map((i) => i.dataset.channel + ":" + (i.querySelector(".tree-title")?.textContent ?? "")).join("|");
      if (fresh && old && (old.hasAttribute("hx-get") || key(fresh) !== key(old))) {
        old.replaceWith(fresh);
        htmx.process(fresh);
        resubscribe();
      }
    }
    // The inbox page shows the same notifications as a list.
    const list = document.getElementById("inbox-list");
    if (list) {
      const res = await fetch("/ui/inbox", { credentials: "same-origin" });
      const t = document.createElement("template");
      if (res.ok) t.innerHTML = await res.text();
      const fresh = t.content.firstElementChild as HTMLElement | null;
      const now = document.getElementById("inbox-list");
      if (fresh && now && fresh.outerHTML !== now.outerHTML) {
        now.replaceWith(fresh);
        htmx.process(fresh);
      }
    }
  } catch {
    /* offline: the next event or resync brings it */
  }
  applyUnread();
}

function schedule() {
  clearTimeout(timer);
  timer = window.setTimeout(() => void refresh(), 250);
}

export function initUnread() {
  addScopeSource(() => [me(), ...channelIds()].filter(Boolean));
  onLive((e: LiveEvent) => {
    if (e.object === me() || (e.container && channelIds().includes(e.container))) schedule();
  });
  onResync(schedule);
  onStreamOpen(schedule);
  document.addEventListener("visibilitychange", applyUnread);
  schedule();
}
