// Lists of messages: comments below an object, a channel, a thread. The server renders
// every message; this module groups them by day and author, loads older pages, patches
// live changes in place, and runs the composer and the message actions.

import type { JSONContent } from "@tiptap/core";
import type { Island } from "./app";
import { addScopeSource, onLive, onResync, type LiveEvent } from "./live";
import { $, $$, confirmDialog, HttpError, errorMessage, toast, toastError, withBusy } from "./ui";
import type { Composer } from "./composer";

/** Consecutive messages of one author within this time share one avatar and name. */
const GROUP_MS = 5 * 60 * 1000;

const dayFmt = new Intl.DateTimeFormat(undefined, { weekday: "long", day: "numeric", month: "long" });
const dayFmtYear = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "long", year: "numeric" });
const clockFmt = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" });

function dayLabel(d: Date): string {
  const today = new Date();
  const start = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((start(today) - start(d)) / 86_400_000);
  if (diff === 0) return "Today";
  if (diff === 1) return "Yesterday";
  return d.getFullYear() === today.getFullYear() ? dayFmt.format(d) : dayFmtYear.format(d);
}

/** Day dividers, author groups and local clock times for a list of messages. */
export function regroup(list: HTMLElement) {
  for (const d of $$(".msg-day", list)) d.remove();
  let prev = null as { author: string; ts: number; day: string } | null;
  for (const m of $$<HTMLElement>(":scope > .msg", list)) {
    const ts = Date.parse(m.dataset.ts || "");
    const date = new Date(ts);
    const day = isNaN(ts) ? "" : `${date.getFullYear()}-${date.getMonth()}-${date.getDate()}`;
    if (day && day !== prev?.day) {
      const div = document.createElement("div");
      div.className = "msg-day";
      div.setAttribute("role", "separator");
      div.innerHTML = "<span></span>";
      div.firstElementChild!.textContent = dayLabel(date);
      m.before(div);
    }
    const cont = !!prev && prev.day === day && prev.author === m.dataset.author && ts - prev.ts < GROUP_MS && !m.classList.contains("is-editing");
    m.classList.toggle("msg--cont", cont);
    for (const t of $$<HTMLTimeElement>("time[data-clock]", m)) {
      if (!isNaN(ts)) {
        t.textContent = clockFmt.format(date);
        t.title = date.toLocaleString();
      }
    }
    prev = { author: m.dataset.author || "", ts, day };
  }
}

async function fetchHtml(url: string, init?: RequestInit): Promise<{ status: number; html: string }> {
  let res: Response;
  try {
    res = await fetch(url, { credentials: "same-origin", ...init });
  } catch {
    throw new HttpError(0, errorMessage(0, ""));
  }
  if (res.status === 401) {
    window.location.href = "/login?next=" + encodeURIComponent(location.pathname + location.search);
    throw new HttpError(401, errorMessage(401, ""));
  }
  return { status: res.status, html: await res.text() };
}

function parse(html: string): HTMLElement[] {
  const t = document.createElement("template");
  t.innerHTML = html;
  return [...t.content.children] as HTMLElement[];
}

function postJson(url: string, body: unknown): Promise<{ status: number; html: string }> {
  return fetchHtml(url, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
}

export interface MessagesHooks {
  /** A message was added below the others (by anyone). */
  added?: (el: HTMLElement, own: boolean) => void;
  /** The user asked to open the thread of a message. */
  thread?: (id: string) => void;
}

const hooks = new WeakMap<HTMLElement, MessagesHooks>();
/** Lets the page around a list (the channel page) react to what happens in it. */
export function setHooks(root: HTMLElement, h: MessagesHooks) {
  hooks.set(root, h);
}

export function mountMessages(root: HTMLElement): Island {
  const container = root.dataset.messages!;
  const viewer = root.dataset.viewer || "";
  const list = $<HTMLElement>("[data-msg-list]", root)!;
  const empty = $<HTMLElement>("[data-msg-empty]", root);
  let composer: Composer | null = null;
  let editing: { el: HTMLElement; composer: Composer; body: HTMLElement } | null = null;
  let destroyed = false;

  const sync = () => {
    regroup(list);
    if (empty) empty.hidden = !!list.querySelector(".msg");
  };
  sync();

  /** Puts a rendered message where it belongs: in place of its old self, or by its id. */
  const place = (el: HTMLElement): boolean => {
    const id = el.dataset.id!;
    const old = list.querySelector<HTMLElement>(`.msg[data-id="${CSS.escape(id)}"]`);
    if (old) {
      if (old.classList.contains("is-editing")) return false;
      old.replaceWith(el);
      return false;
    }
    // Ids are time-ordered: insert before the first message with a greater id.
    const after = $$<HTMLElement>(":scope > .msg", list).find((m) => (m.dataset.id || "") > id);
    if (after) after.before(el);
    else list.append(el);
    return !after;
  };

  const refresh = async (id: string) => {
    let r: { status: number; html: string };
    try {
      r = await fetchHtml(`/ui/message/${id}`);
    } catch {
      return;
    }
    if (destroyed) return;
    if (r.status === 404) {
      const old = list.querySelector<HTMLElement>(`.msg[data-id="${CSS.escape(id)}"]`);
      if (old) {
        if (editing?.el === old) stopEditing();
        old.remove();
        sync();
      }
      return;
    }
    if (r.status !== 200) return;
    const el = parse(r.html)[0];
    // Only messages of this list (a reply to one of them belongs to its thread).
    if (!el || el.dataset.container !== container) return;
    const appended = place(el);
    sync();
    if (appended) hooks.get(root)?.added?.(el, el.dataset.author === viewer);
  };

  const offLive = onLive((e: LiveEvent) => {
    if (e.container === container) void refresh(e.object);
  });
  const offScopes = addScopeSource(() => [container]);
  /** After a gap in the event stream: fetch the newest page again and merge it. */
  const offResync = onResync(async () => {
    try {
      const r = await fetchHtml(`/ui/messages/${container}`);
      if (r.status !== 200 || destroyed) return;
      const fresh = parse(r.html).filter((el) => el.classList.contains("msg"));
      const ids = new Set(fresh.map((el) => el.dataset.id));
      const oldest = fresh[0]?.dataset.id || "";
      // Messages of the refetched range that are gone were deleted meanwhile.
      for (const m of $$<HTMLElement>(":scope > .msg", list)) {
        if ((m.dataset.id || "") >= oldest && !ids.has(m.dataset.id) && !m.classList.contains("is-editing")) m.remove();
      }
      for (const el of fresh) place(el);
      sync();
    } catch {
      /* the next event or reload brings it */
    }
  });

  // --- Older pages -------------------------------------------------------------------
  const loadOlder = async (btn: HTMLElement) => {
    await withBusy(btn, async () => {
      try {
        const r = await fetchHtml(`/ui/messages/${container}?before=${btn.dataset.before}`);
        if (r.status !== 200) throw new HttpError(r.status, errorMessage(r.status, r.html));
        const scroller = list.closest<HTMLElement>(".scroll, .panel__body, .msgs__scroll");
        const before = scroller ? scroller.scrollHeight - scroller.scrollTop : 0;
        const nodes = parse(r.html);
        btn.replaceWith(...nodes);
        sync();
        // Keep what the reader was looking at in place.
        if (scroller) scroller.scrollTop = scroller.scrollHeight - before;
      } catch (e) {
        toastError(e);
      }
    });
  };

  // --- Composer ----------------------------------------------------------------------
  const host = $<HTMLElement>("[data-composer]", root);
  const sendBtn = host ? $<HTMLButtonElement>("[data-composer-send]", host) : null;

  const post = async (doc: JSONContent): Promise<boolean> => {
    try {
      const r = await postJson(`/ui/messages/${container}`, { content: doc });
      if (r.status !== 201) throw new HttpError(r.status, errorMessage(r.status, r.html));
      const el = parse(r.html)[0];
      if (el) {
        const appended = place(el);
        sync();
        if (appended) hooks.get(root)?.added?.(el, true);
      }
      return true;
    } catch (e) {
      toastError(e);
      return false;
    }
  };

  const editLast = () => {
    const own = $$<HTMLElement>(":scope > .msg", list).filter((m) => m.dataset.author === viewer);
    const last = own[own.length - 1];
    if (last) void startEditing(last);
  };

  if (host) {
    void (async () => {
      const { mountComposer } = await import("./composer");
      if (destroyed) return;
      composer = mountComposer($<HTMLElement>("[data-composer-editor]", host)!, {
        placeholder: host.dataset.placeholder || "Write a message",
        submit: post,
        editLast,
        changed: (isEmpty) => {
          if (sendBtn) sendBtn.disabled = isEmpty;
        },
      });
      host.classList.add("is-ready");
      if (host.hasAttribute("data-autofocus")) composer.focus();
    })();
    sendBtn?.addEventListener("click", () => void composer?.send());
  }

  // --- Editing a message in place ----------------------------------------------------
  function stopEditing() {
    if (!editing) return;
    const { el, composer: c, body } = editing;
    editing = null;
    c.destroy();
    el.querySelector(".msg__edit")?.remove();
    body.hidden = false;
    el.classList.remove("is-editing");
    sync();
  }

  async function startEditing(el: HTMLElement) {
    if (editing?.el === el) return;
    stopEditing();
    const id = el.dataset.id!;
    let source: JSONContent;
    try {
      const res = await fetch(`/ui/message/${id}/source`, { credentials: "same-origin" });
      if (!res.ok) throw new HttpError(res.status, errorMessage(res.status, await res.text()));
      source = await res.json();
    } catch (e) {
      toastError(e);
      return;
    }
    const { mountComposer } = await import("./composer");
    if (destroyed || !el.isConnected) return;
    const body = $<HTMLElement>(".msg__body", el)!;
    const box = document.createElement("div");
    box.className = "msg__edit composer is-ready";
    box.innerHTML = `<div class="composer__editor"></div>
      <div class="composer__bar"><span class="composer__hint"><kbd>Enter</kbd> to save, <kbd>Esc</kbd> to cancel</span>
      <span class="composer__actions"><button type="button" class="btn btn--secondary btn--sm" data-edit-cancel>Cancel</button>
      <button type="button" class="btn btn--primary btn--sm" data-edit-save>Save</button></span></div>`;
    body.hidden = true;
    body.after(box);
    el.classList.add("is-editing");
    const save = async (doc: JSONContent): Promise<boolean> => {
      try {
        const r = await postJson(`/ui/messages/${id}/edit`, { content: doc });
        if (r.status !== 200) throw new HttpError(r.status, errorMessage(r.status, r.html));
        stopEditing();
        const fresh = parse(r.html)[0];
        if (fresh) el.replaceWith(fresh);
        sync();
        composer?.focus();
      } catch (e) {
        toastError(e);
      }
      // The edit composer is gone or keeps its text; never cleared by the caller.
      return false;
    };
    const c = mountComposer($<HTMLElement>(".composer__editor", box)!, {
      placeholder: "Edit message",
      content: source,
      submit: save,
      cancel: () => {
        stopEditing();
        composer?.focus();
      },
    });
    editing = { el, composer: c, body };
    $<HTMLElement>("[data-edit-cancel]", box)!.addEventListener("click", () => {
      stopEditing();
      composer?.focus();
    });
    $<HTMLElement>("[data-edit-save]", box)!.addEventListener("click", () => void c.send());
    sync();
    c.focus();
  }

  // --- Actions -----------------------------------------------------------------------
  const remove = async (el: HTMLElement) => {
    const replies = Number($<HTMLElement>("[data-reply-count]", el)?.dataset.replyCount || 0);
    const ok = await confirmDialog(
      "Delete this message?",
      replies ? `The message and its ${replies === 1 ? "reply" : replies + " replies"} are removed for everyone. This cannot be undone.` : "The message is removed for everyone. This cannot be undone.",
      "Delete",
    );
    if (!ok) return;
    try {
      const r = await fetchHtml(`/ui/messages/${el.dataset.id}/delete`, { method: "POST" });
      if (r.status !== 204) throw new HttpError(r.status, errorMessage(r.status, r.html));
      if (editing?.el === el) stopEditing();
      el.remove();
      sync();
    } catch (e) {
      toastError(e);
    }
  };

  const copyLink = async (el: HTMLElement) => {
    const url = `${location.origin}/m/${el.dataset.id}`;
    try {
      await navigator.clipboard.writeText(url);
      toast("Link copied");
    } catch {
      toast("Could not copy the link", { kind: "error" });
    }
  };

  const onClick = (ev: MouseEvent) => {
    const t = ev.target as HTMLElement;
    const more = t.closest<HTMLElement>("[data-msg-more]");
    if (more && root.contains(more)) {
      void loadOlder(more);
      return;
    }
    const action = t.closest<HTMLElement>("[data-msg-action]");
    const msg = action?.closest<HTMLElement>(".msg");
    if (!action || !msg || msg.parentElement !== list) return;
    switch (action.dataset.msgAction) {
      case "edit":
        void startEditing(msg);
        break;
      case "delete":
        void remove(msg);
        break;
      case "link":
        void copyLink(msg);
        break;
      case "thread":
        hooks.get(root)?.thread?.(msg.dataset.id!);
        break;
    }
  };
  root.addEventListener("click", onClick);

  return {
    el: root,
    destroy() {
      destroyed = true;
      offLive();
      offScopes();
      offResync();
      root.removeEventListener("click", onClick);
      stopEditing();
      composer?.destroy();
      composer = null;
    },
  };
}
