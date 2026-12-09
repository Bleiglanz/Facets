// Tickets in the browser: "New ticket", cards that open in the side panel, and live
// refresh of "My tickets" and of state badges. Boards are views (views.ts).

import htmx from "htmx.org";
import { onLive, onResync, type LiveEvent } from "./live";
import { $$, HttpError, errorMessage, toastError, withBusy } from "./ui";

function openPanel(url: string): Promise<void> {
  return htmx.ajax("get", url, { target: "#panel-root", swap: "innerHTML" });
}

/**
 * Opens a ticket that was just created in the side panel, its title focused and selected:
 * the name can be typed at once.
 */
export async function openNewTicket(panelUrl: string) {
  await openPanel(panelUrl);
  const focus = () => {
    const title = document.querySelector<HTMLTextAreaElement>("#panel-root .panel textarea[data-row-title]");
    if (!title || title.readOnly) return;
    title.focus({ preventScroll: true });
    title.select();
  };
  focus();
  // Once more after the panel's own opening, which puts the focus on its first button.
  requestAnimationFrame(focus);
}

async function post(url: string, form: Record<string, string>): Promise<Response> {
  const res = await fetch(url, {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/x-www-form-urlencoded", Accept: "application/json" },
    body: new URLSearchParams(form),
  });
  if (!res.ok) throw new HttpError(res.status, errorMessage(res.status, await res.text()));
  return res;
}

// ---------------------------------------------------------------------------
// "My tickets" and state badges
// ---------------------------------------------------------------------------

let mineTimer: number | undefined;
function refreshMine() {
  window.clearTimeout(mineTimer);
  mineTimer = window.setTimeout(async () => {
    const list = document.getElementById("my-tickets");
    if (!list) return;
    try {
      const res = await fetch("/my/tickets?list=1", { credentials: "same-origin" });
      if (!res.ok) return;
      const t = document.createElement("template");
      t.innerHTML = await res.text();
      const fresh = t.content.firstElementChild;
      if (fresh && fresh.outerHTML !== list.outerHTML) list.replaceWith(fresh);
    } catch {
      /* the next event brings it */
    }
  }, 300);
}

const stateTimers = new Map<string, number>();
function refreshState(id: string) {
  window.clearTimeout(stateTimers.get(id));
  stateTimers.set(
    id,
    window.setTimeout(async () => {
      stateTimers.delete(id);
      const widgets = $$<HTMLElement>(`[data-state-of="${CSS.escape(id)}"]`);
      if (!widgets.length) return;
      try {
        const res = await fetch(`/ui/nodes/${id}/state`, { credentials: "same-origin" });
        if (!res.ok) return;
        const html = await res.text();
        for (const w of widgets) {
          // An open menu is left alone.
          if (w.querySelector("[aria-expanded='true']")) continue;
          const t = document.createElement("template");
          t.innerHTML = html;
          const fresh = t.content.firstElementChild as HTMLElement | null;
          if (!fresh || fresh.outerHTML === w.outerHTML) continue;
          w.replaceWith(fresh);
          htmx.process(fresh);
        }
      } catch {
        /* the next event brings it */
      }
    }, 200),
  );
}

// ---------------------------------------------------------------------------

export function initTickets() {
  document.addEventListener("click", (ev) => {
    const target = ev.target as HTMLElement;
    const create = target.closest<HTMLElement>("[data-new-ticket]");
    if (create) {
      ev.preventDefault();
      void withBusy(create, async () => {
        try {
          const res = await post("/ui/tickets", { container: create.dataset.newTicket!, title: "" });
          const made: { panel: string } = await res.json();
          await openNewTicket(made.panel);
        } catch (e) {
          toastError(e);
        }
      });
      return;
    }
    // A card opens its ticket in the side panel; with a modifier it is an ordinary link.
    const card = target.closest<HTMLAnchorElement>("a.ticket-card, a.calendar-item");
    if (card && !(ev as MouseEvent).ctrlKey && !(ev as MouseEvent).metaKey && !(ev as MouseEvent).shiftKey && (ev as MouseEvent).button === 0) {
      ev.preventDefault();
      ev.stopPropagation();
      void openPanel(card.dataset.panel || `/k/${card.dataset.ticket}?panel=1`);
    }
  }, true);

  onLive((e: LiveEvent) => {
    if (document.getElementById("my-tickets")) refreshMine();
    if (document.querySelector(`[data-state-of="${CSS.escape(e.object)}"]`)) refreshState(e.object);
  });
  onResync(() => {
    refreshMine();
    for (const w of $$<HTMLElement>("[data-state-of]")) refreshState(w.dataset.stateOf!);
  });
}
