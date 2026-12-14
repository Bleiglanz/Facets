// Unread counts in the sidebar and the "Direct messages" section. Channels shown in the
// sidebar and the caller's own principal id are live scopes: a message in one of them, a
// read marker set in another tab, or a conversation someone opened refreshes the counts.

import htmx from "htmx.org";
import { addScopeSource, onLive, onResync, onStreamOpen, resubscribe, type LiveEvent } from "./live";
import { $$ } from "./ui";
import { badgeText, concerns, empty, fromServer, insideMarks, markRead, shown, watchChanged, type Unread } from "./logic/unread";

let state: Unread = empty();
let timer: number | undefined;
/** Messages the caller sent from this page: their events are not counted. */
const own = new Set<string>();

const me = () => document.body.dataset.user || "";

/** The caller sent this message from this page. */
export function noteOwnMessage(id: string) {
  own.add(id);
}

/** The caller read this channel to its end: it counts nothing until the server counts again. */
export function noteRead(channel: string) {
  const next = markRead(state, channel);
  if (next === state) return;
  state = next;
  applyUnread();
}

function channelIds(): string[] {
  const tree = $$<HTMLElement>('#sidebar-nav .tree-item[data-facet="channel"]').map((el) => el.dataset.id || "");
  const dms = $$<HTMLElement>("#sidebar-nav .dm-item").map((el) => el.dataset.channel || "");
  return [...new Set([...tree, ...dms, ...state.watch])].filter(Boolean);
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
  badge.textContent = badgeText(n);
  badge.setAttribute("aria-label", `${n} unread`);
}

/** Shows the known counts on the channels of the sidebar, and marks the open conversation. */
export function applyUnread() {
  setBadge(document.querySelector<HTMLElement>('.sidebar-link[data-nav="inbox"]'), state.inbox);
  const page = document.getElementById("page");
  const open = page?.dataset.kind === "channel" ? page.dataset.node : undefined;
  // The channel being read does not flash a badge while its messages arrive.
  const reading = open && document.visibilityState === "visible" ? open : undefined;
  for (const item of $$<HTMLElement>('#sidebar-nav .tree-item[data-facet="channel"]')) {
    const id = item.dataset.id || "";
    const row = item.querySelector<HTMLElement>(":scope > .tree-row");
    setBadge(row, shown(state, id, reading), row?.querySelector(".tree-actions"));
  }
  // An unread channel that is not on screen marks the nearest place that is.
  const inTree = (id: string) => document.querySelector<HTMLElement>(`#sidebar-nav .tree-item[data-id="${CSS.escape(id)}"] > .tree-row`);
  for (const row of $$<HTMLElement>("#sidebar-nav .tree-row.has-unread-inside")) {
    row.classList.remove("has-unread-inside");
    row.querySelector(":scope > .unread-dot")?.remove();
  }
  for (const place of insideMarks(state, (id) => !!inTree(id), reading)) {
    const row = inTree(place);
    if (!row) continue;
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
    setBadge(link, shown(state, id, reading));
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
      const next = fromServer(await unread.json());
      const rewatch = watchChanged(state, next);
      state = next;
      if (rewatch) resubscribe();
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
    if (concerns(e, me(), channelIds(), own)) schedule();
  });
  onResync(schedule);
  onStreamOpen(schedule);
  document.addEventListener("visibilitychange", applyUnread);
  // Opening a notification marks it read. The link itself only leads to its target (a
  // GET changes nothing), so the mark is a request of its own that outlives the page.
  const markRead = (ev: MouseEvent) => {
    if (ev.type === "auxclick" && ev.button !== 1) return;
    const item = (ev.target as Element | null)?.closest?.<HTMLElement>("a.inbox-item[data-notification]");
    const id = item?.dataset.notification;
    if (!item || !id || !/^[0-9]+$/.test(id)) return;
    item.classList.remove("is-unread");
    void fetch(`/ui/inbox/${id}/read`, { method: "POST", credentials: "same-origin", keepalive: true }).catch(() => undefined);
  };
  document.addEventListener("click", markRead, true);
  document.addEventListener("auxclick", markRead, true);
  schedule();
}
