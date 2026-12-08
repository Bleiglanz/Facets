// Tickets in the browser: "New ticket", cards that open in the side panel, the board with
// drag and drop between states, and live refresh of boards, lists and state badges.

import htmx from "htmx.org";
import type Sortable from "sortablejs";
import { onLive, onResync, type LiveEvent } from "./live";
import { $$, HttpError, errorMessage, toastError, withBusy } from "./ui";

function openPanel(url: string) {
  void htmx.ajax("get", url, { target: "#panel-root", swap: "innerHTML" });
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
// The board
// ---------------------------------------------------------------------------

const boards = new WeakMap<HTMLElement, Sortable[]>();
let dragging = false;

function counts(board: HTMLElement) {
  for (const col of $$<HTMLElement>(".board-col", board)) {
    const n = col.querySelectorAll(".ticket-card").length;
    const el = col.querySelector<HTMLElement>("[data-count]");
    if (el) el.textContent = String(n);
  }
}

async function mountBoard(board: HTMLElement) {
  if (boards.has(board) || board.dataset.editable !== "true") return;
  boards.set(board, []);
  const { default: SortableJs } = await import("sortablejs");
  if (!board.isConnected) return;
  const list: Sortable[] = [];
  for (const cards of $$<HTMLElement>("[data-cards]", board)) {
    list.push(
      SortableJs.create(cards, {
        group: "board",
        animation: 120,
        sort: false,
        draggable: ".ticket-card",
        ghostClass: "is-ghost",
        chosenClass: "is-chosen",
        dragClass: "is-dragging",
        // A card that cannot move anywhere stays put.
        filter: (_ev, target) => !(target as HTMLElement | null)?.closest<HTMLElement>(".ticket-card")?.dataset.to,
        preventOnFilter: false,
        onStart: (ev) => {
          dragging = true;
          const card = ev.item as HTMLElement;
          const to = (card.dataset.to || "").split("|").filter(Boolean);
          board.classList.add("is-dragging");
          for (const col of $$<HTMLElement>(".board-col", board)) {
            const s = col.dataset.state;
            col.classList.toggle("is-refused", s !== card.dataset.state && !(s && to.includes(s)));
          }
        },
        onMove: (ev) => !(ev.to.closest(".board-col") as HTMLElement | null)?.classList.contains("is-refused"),
        onEnd: async (ev) => {
          dragging = false;
          board.classList.remove("is-dragging");
          for (const col of $$<HTMLElement>(".board-col", board)) col.classList.remove("is-refused");
          const card = ev.item as HTMLElement;
          const from = ev.from as HTMLElement;
          const state = (ev.to.closest(".board-col") as HTMLElement | null)?.dataset.state;
          const back = () => {
            from.insertBefore(card, from.children[ev.oldIndex ?? 0] ?? null);
            counts(board);
          };
          // The card goes where it was let go, not where it last fitted on the way there.
          const oe = (ev as unknown as { originalEvent?: MouseEvent | TouchEvent }).originalEvent;
          const point = oe && "changedTouches" in oe ? oe.changedTouches[0] : (oe as MouseEvent | undefined);
          const under = point ? (document.elementFromPoint(point.clientX, point.clientY)?.closest(".board-col") as HTMLElement | null) : null;
          if (under && under.dataset.state !== state) {
            if (ev.to !== from) back();
            if (under.dataset.state && under.dataset.state !== card.dataset.state) {
              toastError(new HttpError(422, `A ticket cannot go from “${card.dataset.state}” to “${under.dataset.state}” here`));
            }
            return;
          }
          if (ev.to === from || !state) return;
          counts(board);
          card.classList.add("is-saving");
          try {
            await post(`/ui/nodes/${card.dataset.ticket}/state`, { state });
            card.dataset.state = state;
          } catch (e) {
            // Refused: the card snaps back and the reason is shown.
            back();
            toastError(e);
          } finally {
            card.classList.remove("is-saving");
            refreshBoard(board);
          }
        },
      }),
    );
  }
  boards.set(board, list);
}

const boardTimers = new WeakMap<HTMLElement, number>();
function refreshBoard(board: HTMLElement) {
  window.clearTimeout(boardTimers.get(board));
  boardTimers.set(
    board,
    window.setTimeout(async () => {
      if (!board.isConnected) return;
      if (dragging || board.querySelector(".is-saving")) return refreshBoard(board);
      try {
        const res = await fetch(`/ui/board/${board.dataset.board}`, { credentials: "same-origin" });
        if (!res.ok || !board.isConnected || dragging) return;
        const t = document.createElement("template");
        t.innerHTML = await res.text();
        const fresh = t.content.firstElementChild as HTMLElement | null;
        if (!fresh || fresh.innerHTML === board.innerHTML) return;
        for (const s of boards.get(board) ?? []) s.destroy();
        boards.delete(board);
        const scroll = board.querySelector<HTMLElement>(".board__cols")?.scrollLeft ?? 0;
        board.replaceWith(fresh);
        const cols = fresh.querySelector<HTMLElement>(".board__cols");
        if (cols) cols.scrollLeft = scroll;
        void mountBoard(fresh);
        const count = document.querySelector<HTMLElement>(`[data-ticket-count="${CSS.escape(fresh.dataset.board || "")}"]`);
        if (count) count.textContent = String(fresh.querySelectorAll(".ticket-card").length);
      } catch {
        /* the next event brings it */
      }
    }, 250),
  );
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

/** Boards inside a freshly loaded page. */
export function initTicketPage(root: ParentNode) {
  for (const board of $$<HTMLElement>("[data-board]", root)) void mountBoard(board);
}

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
          for (const board of $$<HTMLElement>(`[data-board="${CSS.escape(create.dataset.newTicket!)}"]`)) refreshBoard(board);
          openPanel(made.panel);
        } catch (e) {
          toastError(e);
        }
      });
      return;
    }
    // A card opens its ticket in the side panel; with a modifier it is an ordinary link.
    const card = target.closest<HTMLAnchorElement>("a.ticket-card");
    if (card && !(ev as MouseEvent).ctrlKey && !(ev as MouseEvent).metaKey && !(ev as MouseEvent).shiftKey && (ev as MouseEvent).button === 0) {
      ev.preventDefault();
      ev.stopPropagation();
      openPanel(`/k/${card.dataset.ticket}?panel=1`);
    }
  }, true);

  onLive((e: LiveEvent) => {
    for (const board of $$<HTMLElement>("[data-board]")) {
      if (e.container === board.dataset.board || board.querySelector(`[data-ticket="${CSS.escape(e.object)}"]`)) refreshBoard(board);
    }
    if (document.getElementById("my-tickets")) refreshMine();
    if (document.querySelector(`[data-state-of="${CSS.escape(e.object)}"]`)) refreshState(e.object);
  });
  onResync(() => {
    for (const board of $$<HTMLElement>("[data-board]")) refreshBoard(board);
    refreshMine();
    for (const w of $$<HTMLElement>("[data-state-of]")) refreshState(w.dataset.stateOf!);
  });
}
