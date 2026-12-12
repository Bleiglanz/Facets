// Lists of messages: comments below an object, a channel, a thread. The server renders
// every message; this module groups them by day and author, loads older pages, patches
// live changes in place, and runs the composer and the message actions.

import { openTagPicker } from "./tags";
import type { JSONContent } from "@tiptap/core";
import htmx from "htmx.org";
import type { Island } from "./app";
import { addScopeSource, onLive, onResync, onStreamOpen, type LiveEvent } from "./live";
import { addToBatch, batchDelay, batchFetch, goneFrom, retryAfter } from "./logic/batch";
import { $, $$, confirmDialog, HttpError, errorMessage, toast, toastError, withBusy } from "./ui";
import type { Composer } from "./composer";
import { pickFiles, uploadFile } from "./files";
import { dayLabel, group } from "./logic/msggroup";
import { noteOwnMessage, noteRead } from "./unread";

const clockFmt = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" });

function divider(cls: string, text: string): HTMLElement {
  const div = document.createElement("div");
  div.className = cls;
  div.setAttribute("role", "separator");
  div.innerHTML = "<span></span>";
  div.firstElementChild!.textContent = text;
  return div;
}

/** Day dividers, author groups, local clock times, and the "New" line above `firstNew`. */
export function regroup(list: HTMLElement, firstNew?: string | null) {
  for (const d of $$(".msg-day, .msg-new", list)) d.remove();
  const els = $$<HTMLElement>(":scope > .msg", list);
  const placed = group(
    els.map((m) => ({
      id: m.dataset.id || "",
      author: m.dataset.author || "",
      ts: Date.parse(m.dataset.ts || ""),
      editing: m.classList.contains("is-editing"),
    })),
    firstNew,
  );
  const today = new Date();
  els.forEach((m, i) => {
    const p = placed[i];
    if (p.day) m.before(divider("msg-day", dayLabel(p.day, today)));
    if (p.isNew) m.before(divider("msg-new", "New"));
    m.classList.toggle("msg--cont", p.cont);
    const ts = Date.parse(m.dataset.ts || "");
    if (isNaN(ts)) return;
    const date = new Date(ts);
    for (const t of $$<HTMLTimeElement>("time[data-clock]", m)) {
      t.textContent = clockFmt.format(date);
      t.title = date.toLocaleString();
    }
  });
}

/** Opens the thread of a channel message in the side panel. */
export function openThread(id: string) {
  if (document.querySelector(`#panel-root [data-thread="${CSS.escape(id)}"]`)) return;
  void htmx.ajax("get", `/ui/thread/${id}`, { target: "#panel-root", swap: "innerHTML" });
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

export function mountMessages(root: HTMLElement): Island {
  const container = root.dataset.messages!;
  const viewer = root.dataset.viewer || "";
  const list = $<HTMLElement>("[data-msg-list]", root)!;
  const empty = $<HTMLElement>("[data-msg-empty]", root);
  let composer: Composer | null = null;
  let editing: { el: HTMLElement; composer: Composer; body: HTMLElement } | null = null;
  let destroyed = false;

  const kind = root.dataset.kind || "comments";
  // Channels and threads scroll on their own and stay pinned to the newest message.
  const scroller = kind === "comments" ? null : $<HTMLElement>("[data-msg-scroll]", root);
  const pill = $<HTMLElement>("[data-msg-pill]", root);
  const channel = kind === "channel" ? root.closest<HTMLElement>("[data-channel]") : null;
  /** The first message the reader has not seen: the "New" line stands above it. */
  let firstNew: string | null = null;
  if (channel?.dataset.lastRead) {
    const read = Date.parse(channel.dataset.lastRead);
    const first = $$<HTMLElement>(":scope > .msg", list).find((m) => m.dataset.author !== viewer && Date.parse(m.dataset.ts || "") > read);
    firstNew = first?.dataset.id ?? null;
  }
  /** Whether the list follows new messages (the reader is at the bottom). */
  let stick = true;
  /** Whether something may be unread on the server. */
  let dirty = kind === "channel";
  let loadingOlder = false;

  const atBottom = () => !scroller || scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 48;
  const toBottom = (smooth = false) => {
    if (!scroller) return;
    scroller.scrollTo({ top: scroller.scrollHeight, behavior: smooth ? "smooth" : "auto" });
    stick = true;
    if (pill) pill.hidden = true;
  };

  let readTimer: number | undefined;
  /** The channel counts as read when its newest message is on screen in a visible tab. */
  const canRead = () => !!channel && dirty && !destroyed && document.visibilityState === "visible" && atBottom();
  const sendRead = () => {
    if (!canRead()) return;
    dirty = false;
    noteRead(container);
    // keepalive: the marker is still set when the reader leaves the page right away.
    fetch(`/ui/read/${container}`, { method: "POST", credentials: "same-origin", keepalive: true }).catch(() => {
      dirty = true;
    });
  };
  const markRead = (now = false) => {
    if (!canRead()) return;
    clearTimeout(readTimer);
    if (now) sendRead();
    else readTimer = window.setTimeout(sendRead, 400);
  };

  const sync = () => {
    regroup(list, firstNew);
    if (empty) empty.hidden = !!list.querySelector(".msg");
  };
  sync();
  const threadRoot = kind === "thread" ? root.parentElement?.querySelector<HTMLElement>("[data-thread-root]") : null;
  if (threadRoot) regroup(threadRoot);

  /** What a message shows that can change: its text with the "edited" mark, its thread line, files, tags and what was made from it. */
  const PARTS = [".msg__body", ".msg__thread", ".msg__files", ".tag-line", ".msg__made"];
  const shown = (el: HTMLElement) => PARTS.map((part) => el.querySelector(part)?.innerHTML ?? "").join("|");

  /** Puts a rendered message where it belongs: in place of its old self, or by its id. */
  const place = (el: HTMLElement): boolean => {
    const id = el.dataset.id!;
    const old = list.querySelector<HTMLElement>(`.msg[data-id="${CSS.escape(id)}"]`);
    if (old) {
      if (old.classList.contains("is-editing")) return false;
      // Only what differs is touched: a message that is being used keeps its place.
      if (shown(old) === shown(el)) return false;
      // The focus stays on the action it was on.
      const action = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>(".msg [data-msg-action]");
      const focused = action && old.contains(action) ? action.dataset.msgAction : null;
      old.replaceWith(el);
      if (focused) el.querySelector<HTMLElement>(`[data-msg-action="${focused}"]`)?.focus();
      return false;
    }
    // Ids are time-ordered: insert before the first message with a greater id.
    const after = $$<HTMLElement>(":scope > .msg", list).find((m) => (m.dataset.id || "") > id);
    if (after) after.before(el);
    else list.append(el);
    return !after;
  };

  /** A message of this list is gone: out of the list, and its open thread with it. */
  const removeGone = (id: string) => {
    const old = list.querySelector<HTMLElement>(`.msg[data-id="${CSS.escape(id)}"]`);
    if (!old) return;
    if (editing?.el === old) stopEditing();
    if (old.dataset.id === firstNew) firstNew = (old.nextElementSibling as HTMLElement | null)?.dataset.id ?? null;
    old.remove();
    sync();
    document.querySelector<HTMLElement>(`#panel-root [data-thread="${CSS.escape(id)}"] [data-close-panel]`)?.click();
  };

  // Events name messages; what they named within a moment is fetched in one request, a
  // little later for each reader by chance (see logic/batch.ts).
  let changedIds: string[] = [];
  let batchTimer: number | undefined;
  const flush = async (attempt = 0) => {
    batchTimer = undefined;
    const what = batchFetch(container, changedIds);
    changedIds = [];
    if (what.how === "nothing") return;
    if (what.how === "page") return merge();
    let r: { status: number; html: string };
    try {
      r = await fetchHtml(what.url);
    } catch {
      r = { status: 0, html: "" };
    }
    if (destroyed) return;
    if (r.status !== 200) {
      // Not answered: the same messages are asked for again, with whatever comes meanwhile.
      const wait = retryAfter(attempt, r.status, Math.random());
      if (wait === null) return;
      for (const id of what.ids) changedIds = addToBatch(changedIds, id);
      window.clearTimeout(batchTimer);
      batchTimer = window.setTimeout(() => void flush(attempt + 1), wait);
      return;
    }
    // Only messages of this list (a reply to one of them belongs to its thread).
    const fresh = parse(r.html).filter((el) => el.classList.contains("msg") && el.dataset.container === container);
    for (const id of goneFrom(what.ids, fresh.map((el) => el.dataset.id || ""))) removeGone(id);
    const wasAtBottom = atBottom();
    let arrived: HTMLElement | null = null;
    for (const el of fresh) if (place(el)) arrived = el;
    if (arrived) added(arrived, arrived.dataset.author === viewer, wasAtBottom);
    else sync();
  };
  const refresh = (id: string) => {
    changedIds = addToBatch(changedIds, id);
    if (batchTimer === undefined) batchTimer = window.setTimeout(() => void flush(), batchDelay(Math.random()));
  };

  /** A message arrived below the others. */
  function added(el: HTMLElement, own: boolean, wasAtBottom: boolean) {
    const seen = own || (wasAtBottom && document.visibilityState === "visible");
    if (!seen && !firstNew && kind === "channel") firstNew = el.dataset.id ?? null;
    sync();
    if (!scroller) return;
    if (own || wasAtBottom) {
      toBottom();
      if (!own) {
        dirty = true;
        markRead();
      }
    } else {
      dirty = true;
      if (pill) pill.hidden = false;
    }
  }

  /** The message a thread hangs on, shown above its replies: kept current, closed when gone. */
  const refreshThreadRoot = async () => {
    if (!threadRoot) return;
    try {
      const r = await fetchHtml(`/ui/message/${container}`);
      if (destroyed) return;
      if (r.status === 404) root.closest(".panel")?.querySelector<HTMLElement>("[data-close-panel]")?.click();
      if (r.status !== 200) return;
      const el = parse(r.html)[0];
      if (el) threadRoot.replaceChildren(el);
      regroup(threadRoot);
    } catch {
      /* the next event brings it */
    }
  };

  const offLive = onLive((e: LiveEvent) => {
    if (e.container === container) refresh(e.object);
    else if (threadRoot && e.object === container) void refreshThreadRoot();
  });
  const offScopes = addScopeSource(() => [container]);
  /** After a gap in the event stream: fetch the newest page again and merge it. */
  const merge = async (attempt = 0) => {
    // A server too busy to answer is asked again: nothing else would bring what was missed.
    const again = (status: number) => {
      const wait = retryAfter(attempt, status, Math.random());
      if (wait !== null) window.setTimeout(() => !destroyed && void merge(attempt + 1), wait);
    };
    try {
      const r = await fetchHtml(`/ui/messages/${container}`);
      if (destroyed) return;
      if (r.status !== 200) return again(r.status);
      const fresh = parse(r.html).filter((el) => el.classList.contains("msg"));
      const ids = new Set(fresh.map((el) => el.dataset.id));
      const oldest = fresh[0]?.dataset.id || "";
      const wasAtBottom = atBottom();
      // Messages of the refetched range that are gone were deleted meanwhile.
      for (const m of $$<HTMLElement>(":scope > .msg", list)) {
        if ((m.dataset.id || "") >= oldest && !ids.has(m.dataset.id) && !m.classList.contains("is-editing")) m.remove();
      }
      let arrived: HTMLElement | null = null;
      for (const el of fresh) {
        if (place(el)) arrived = el;
      }
      if (arrived) added(arrived, arrived.dataset.author === viewer, wasAtBottom);
      else sync();
    } catch {
      again(0);
    }
  };
  const offResync = onResync(() => void merge());
  // The stream that covers this list opens a moment after the list was rendered (and again
  // whenever the page's scopes change): what was posted in between is fetched here.
  const offOpen = onStreamOpen(() => void merge());

  // --- Older pages -------------------------------------------------------------------
  const loadOlder = async (btn: HTMLElement) => {
    if (loadingOlder) return;
    loadingOlder = true;
    await withBusy(btn, async () => {
      try {
        const r = await fetchHtml(`/ui/messages/${container}?before=${btn.dataset.before}`);
        if (r.status !== 200) throw new HttpError(r.status, errorMessage(r.status, r.html));
        const box = scroller ?? list.closest<HTMLElement>(".panel__body, .scroll");
        const before = box ? box.scrollHeight - box.scrollTop : 0;
        const nodes = parse(r.html);
        btn.replaceWith(...nodes);
        sync();
        // Keep what the reader was looking at in place.
        if (box) box.scrollTop = box.scrollHeight - before;
      } catch (e) {
        toastError(e);
      }
    });
    loadingOlder = false;
  };

  // --- Scrolling: pinned to the newest message unless the reader scrolled up ------------
  const onScroll = () => {
    if (!scroller) return;
    stick = atBottom();
    if (stick) {
      if (pill) pill.hidden = true;
      markRead();
    }
    const more = scroller.scrollTop < 160 ? $<HTMLElement>(":scope > [data-msg-more]", list) : null;
    if (more) void loadOlder(more);
  };
  const onVisible = () => markRead();
  let resizes: ResizeObserver | null = null;
  if (scroller) {
    scroller.addEventListener("scroll", onScroll, { passive: true });
    document.addEventListener("visibilitychange", onVisible);
    window.addEventListener("focus", onVisible);
    pill?.addEventListener("click", () => toBottom(true));
    // Start at the message the address names, else at the first unread one, else at the end.
    const target = location.hash.startsWith("#m-") ? list.querySelector<HTMLElement>(`.msg[data-id="${CSS.escape(location.hash.slice(3))}"]`) : null;
    const line = list.querySelector<HTMLElement>(".msg-new");
    if (target) {
      target.classList.add("is-target");
      target.scrollIntoView({ block: "center" });
      stick = atBottom();
    } else if (line) {
      scroller.scrollTop = Math.max(0, line.offsetTop - scroller.offsetTop - 16);
      stick = atBottom();
    } else {
      toBottom();
    }
    // Content that changes height later (the composer growing, images) keeps the pin.
    resizes = new ResizeObserver(() => {
      if (stick) toBottom();
    });
    resizes.observe(list);
    resizes.observe(scroller);
    markRead(true);
    if (channel?.dataset.openThread) openThread(channel.dataset.openThread);
  }

  // --- Composer ----------------------------------------------------------------------
  const host = $<HTMLElement>("[data-composer]", root);
  const sendBtn = host ? $<HTMLButtonElement>("[data-composer-send]", host) : null;

  // Files waiting to go out with the next message.
  let pending: File[] = [];
  const fileBox = host ? $<HTMLElement>("[data-composer-files]", host) : null;
  const sendable = () => {
    if (sendBtn) sendBtn.disabled = (composer?.isEmpty() ?? true) && !pending.length;
  };
  const renderPending = () => {
    if (!fileBox) return;
    fileBox.hidden = !pending.length;
    fileBox.replaceChildren(
      ...pending.map((f, i) => {
        const chip = document.createElement("span");
        chip.className = "attach attach--pending";
        chip.dataset.attachment = String(i);
        const name = document.createElement("span");
        name.className = "attach__name";
        name.textContent = f.name || "file";
        const take = document.createElement("button");
        take.type = "button";
        take.className = "attach__remove";
        take.setAttribute("aria-label", `Remove ${f.name || "file"}`);
        take.textContent = "×";
        take.addEventListener("click", () => {
          pending = pending.filter((x) => x !== f);
          renderPending();
        });
        chip.append(name, take);
        return chip;
      }),
    );
    sendable();
    if (stick) toBottom();
  };
  const addFiles = (files: File[]) => {
    pending = [...pending, ...files].slice(0, 10);
    renderPending();
    composer?.focus();
  };

  const post = async (doc: JSONContent): Promise<boolean> => {
    try {
      const files = pending;
      const r = await postJson(`/ui/messages/${container}`, { content: doc, attachments: files.length > 0 });
      if (r.status !== 201) throw new HttpError(r.status, errorMessage(r.status, r.html));
      pending = [];
      renderPending();
      const el = parse(r.html)[0];
      if (el) {
        const appended = place(el);
        if (appended) added(el, true, true);
        else sync();
      }
      const id = el?.dataset.id;
      if (id) noteOwnMessage(id);
      if (id && files.length) {
        // The message exists; its files follow, and it is shown again with them.
        for (const f of files) {
          try {
            await uploadFile(id, f);
          } catch (e) {
            toastError(e);
          }
        }
        // The writer's own message, with its files: fetched now, not with the next batch.
        if (!destroyed) {
          changedIds = addToBatch(changedIds, id);
          window.clearTimeout(batchTimer);
          await flush();
        }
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
        changed: () => sendable(),
        files: addFiles,
      });
      sendable();
      host.classList.add("is-ready");
      if (host.hasAttribute("data-autofocus")) composer.focus();
    })();
    sendBtn?.addEventListener("click", () => void composer?.send());
    $<HTMLElement>("[data-composer-attach]", host)?.addEventListener("click", async () => {
      const files = await pickFiles();
      if (files.length && !destroyed) addFiles(files);
    });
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
        openThread(msg.dataset.id!);
        break;
      case "tags":
        // The answer replaces the tag line below the message's text.
        openTagPicker(action, { object: msg.dataset.id!, onClose: () => action.focus() });
        break;
      case "ticket":
      case "document":
        void htmx.ajax("get", `/ui/derive/${msg.dataset.id}?to=${action.dataset.msgAction}`, { target: "#dialog-root", swap: "innerHTML" });
        break;
    }
  };
  root.addEventListener("click", onClick);

  return {
    el: root,
    destroy() {
      destroyed = true;
      window.clearTimeout(batchTimer);
      offLive();
      offScopes();
      offResync();
      offOpen();
      root.removeEventListener("click", onClick);
      scroller?.removeEventListener("scroll", onScroll);
      document.removeEventListener("visibilitychange", onVisible);
      window.removeEventListener("focus", onVisible);
      resizes?.disconnect();
      clearTimeout(readTimer);
      stopEditing();
      composer?.destroy();
      composer = null;
    },
  };
}
