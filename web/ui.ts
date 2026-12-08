// Shared UI behaviour: requests, toasts, menus, dialogs, icons.

import xIcon from "./icons/x.svg";
import alertIcon from "./icons/circle-alert.svg";
import checkIcon from "./icons/check.svg";

export const $ = <T extends Element = HTMLElement>(sel: string, root: ParentNode = document) =>
  root.querySelector(sel) as T | null;
export const $$ = <T extends Element = HTMLElement>(sel: string, root: ParentNode = document) =>
  Array.from(root.querySelectorAll(sel)) as T[];

export function iconMarkup(svg: string, cls = "icon"): string {
  return svg.replace("<svg ", `<svg class="${cls}" aria-hidden="true" focusable="false" `);
}

export function escapeHtml(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);
}

/** A stable colour index (0..8) from a UUID; the server computes the same (views::color_index). */
export function colorIndex(id: string): number {
  const hex = id.replace(/-/g, "");
  let sum = 0;
  for (let i = 0; i < hex.length; i += 2) sum += parseInt(hex.slice(i, i + 2), 16);
  return sum % 8;
}

export function initials(name: string): string {
  const parts = name.split(/[\s._-]+/).filter(Boolean);
  if (parts.length === 0) return "?";
  if (parts.length === 1) return parts[0].slice(0, 2).toUpperCase();
  return (parts[0][0] + parts[parts.length - 1][0]).toUpperCase();
}

export class HttpError extends Error {
  constructor(public status: number, message: string) {
    super(message);
  }
}

/** The message a failed request shows to the user. */
export function errorMessage(status: number, body: string): string {
  switch (status) {
    case 0:
      return "You appear to be offline. Try again when the connection is back.";
    case 401:
      return "Your session has ended. Please sign in again.";
    case 403:
      return "You don't have permission to do that";
    case 404:
      return "This no longer exists, or you no longer have access to it.";
    case 429:
      return "Too many requests. Wait a moment and try again.";
    default:
      if (status === 503) return "The server is busy. Try again in a moment.";
      if (status >= 500) return "Something went wrong. Please try again.";
      return body.trim().slice(0, 300) || "That did not work.";
  }
}

/** fetch() with the session cookie; throws HttpError on failure. */
export async function request(method: string, url: string, body?: Record<string, string> | object, json = false): Promise<any> {
  const init: RequestInit = { method, credentials: "same-origin", headers: { Accept: "application/json" } };
  if (body !== undefined) {
    if (json) {
      (init.headers as Record<string, string>)["Content-Type"] = "application/json";
      init.body = JSON.stringify(body);
    } else {
      init.body = new URLSearchParams(body as Record<string, string>);
    }
  }
  let res: Response;
  try {
    res = await fetch(url, init);
  } catch {
    throw new HttpError(0, errorMessage(0, ""));
  }
  if (res.status === 401) {
    window.location.href = "/login?next=" + encodeURIComponent(location.pathname + location.search);
    throw new HttpError(401, errorMessage(401, ""));
  }
  const text = await res.text();
  if (!res.ok) throw new HttpError(res.status, errorMessage(res.status, text));
  if (!text) return null;
  try {
    return JSON.parse(text);
  } catch {
    return text;
  }
}

/** "1 column", "2 columns". */
export function plural(n: number, one: string, many = one + "s"): string {
  return `${n.toLocaleString()} ${n === 1 ? one : many}`;
}

// ---------------------------------------------------------------------------
// Busy controls: a control whose request is pending is disabled and shows progress.
// ---------------------------------------------------------------------------

type Control = HTMLElement & { disabled?: boolean };
const busyDepth = new WeakMap<HTMLElement, number>();

export function setBusy(el: Control, on: boolean) {
  const depth = (busyDepth.get(el) ?? 0) + (on ? 1 : -1);
  if (on) {
    busyDepth.set(el, depth);
    if (depth > 1) return;
    if (el.disabled) el.dataset.wasDisabled = "1";
    if (document.activeElement === el) el.dataset.hadFocus = "1";
    el.setAttribute("aria-busy", "true");
    el.classList.add("is-busy");
    if ("disabled" in el) el.disabled = true;
    else el.setAttribute("aria-disabled", "true");
    return;
  }
  if (depth > 0) {
    busyDepth.set(el, depth);
    return;
  }
  if (!busyDepth.has(el)) return;
  busyDepth.delete(el);
  el.removeAttribute("aria-busy");
  el.classList.remove("is-busy");
  if ("disabled" in el) el.disabled = el.dataset.wasDisabled === "1";
  else el.removeAttribute("aria-disabled");
  delete el.dataset.wasDisabled;
  // Disabling a control drops the focus; give it back if nothing else took it.
  if (el.dataset.hadFocus && el.isConnected && (!document.activeElement || document.activeElement === document.body)) el.focus({ preventScroll: true });
  delete el.dataset.hadFocus;
}

export const isBusy = (el: HTMLElement) => busyDepth.has(el);

/** Runs `run` with the controls busy; a control that is already busy means "not again". */
export async function withBusy<T>(controls: Control | Control[] | null | undefined, run: () => Promise<T>): Promise<T | undefined> {
  const list = (Array.isArray(controls) ? controls : controls ? [controls] : []).filter(Boolean);
  if (list.some(isBusy)) return undefined;
  for (const c of list) setBusy(c, true);
  try {
    return await run();
  } finally {
    for (const c of list) setBusy(c, false);
  }
}

/** The controls that submit `elt`: a form's submit buttons, or the control itself. */
export function submitControls(elt: HTMLElement): Control[] {
  if (elt instanceof HTMLFormElement) {
    const own = $$<HTMLButtonElement>("button[type=submit], button:not([type])", elt);
    const outside = elt.id ? $$<HTMLButtonElement>(`button[form="${elt.id}"]`) : [];
    return [...own, ...outside];
  }
  if (elt.matches("button, select, input[type=checkbox], input[type=radio]")) return [elt];
  return [];
}

// ---------------------------------------------------------------------------
// Field errors: a message under the field it is about (a name that is taken).
// ---------------------------------------------------------------------------

export function clearFieldError(input: HTMLElement) {
  input.removeAttribute("aria-invalid");
  const id = input.dataset.errorId;
  if (!id) return;
  document.getElementById(id)?.remove();
  delete input.dataset.errorId;
  input.removeAttribute("aria-describedby");
}

let fieldErrorSeq = 0;
export function fieldError(input: HTMLElement, message: string) {
  clearFieldError(input);
  const el = document.createElement("div");
  el.className = "field-error";
  el.id = `field-error-${++fieldErrorSeq}`;
  el.setAttribute("role", "alert");
  el.textContent = message;
  input.setAttribute("aria-invalid", "true");
  input.setAttribute("aria-describedby", el.id);
  input.dataset.errorId = el.id;
  // In a row of controls the message goes under the row.
  const host = input.closest<HTMLElement>(".field") ?? input.closest<HTMLElement>("form") ?? input.parentElement!;
  if (host.classList.contains("field")) host.appendChild(el);
  else host.insertAdjacentElement("afterend", el);
  input.addEventListener("input", () => clearFieldError(input), { once: true });
  (input as HTMLInputElement).focus?.();
  (input as HTMLInputElement).select?.();
}

/** The field a "this name is taken" answer is about: the form's name field. */
export function conflictField(form: HTMLElement): HTMLInputElement | null {
  return form.querySelector<HTMLInputElement>("input[name=name], input[name=title], input[type=text]:not([hidden]), input:not([type])");
}

// ---------------------------------------------------------------------------
// Toasts
// ---------------------------------------------------------------------------

export interface ToastOptions {
  kind?: "info" | "error" | "success";
  action?: { label: string; run: () => void };
  timeout?: number;
}

export function toast(message: string, opts: ToastOptions = {}): () => void {
  const host = document.getElementById("toasts");
  if (!host) return () => {};
  const el = document.createElement("div");
  el.className = "toast" + (opts.kind === "error" ? " toast--error" : "");
  el.setAttribute("role", opts.kind === "error" ? "alert" : "status");
  const icon = opts.kind === "error" ? alertIcon : opts.kind === "success" ? checkIcon : "";
  el.innerHTML =
    (icon ? `<span class="toast__icon">${iconMarkup(icon)}</span>` : "") +
    `<span class="toast__message">${escapeHtml(message)}</span>`;
  let closed = false;
  const close = () => {
    if (closed) return;
    closed = true;
    el.classList.add("is-leaving");
    setTimeout(() => el.remove(), 220);
  };
  if (opts.action) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "toast__action";
    b.textContent = opts.action.label;
    b.addEventListener("click", () => {
      close();
      opts.action!.run();
    });
    el.appendChild(b);
  }
  const x = document.createElement("button");
  x.type = "button";
  x.className = "toast__action";
  x.setAttribute("aria-label", "Dismiss");
  x.innerHTML = iconMarkup(xIcon, "icon icon--sm");
  x.addEventListener("click", close);
  el.appendChild(x);
  host.appendChild(el);
  while (host.children.length > 4) host.firstElementChild?.remove();
  setTimeout(close, opts.timeout ?? (opts.action ? 8000 : 4000));
  return close;
}

export function toastError(e: unknown) {
  const msg = e instanceof HttpError ? e.message : "Something went wrong. Please try again.";
  if (e instanceof HttpError && e.status === 401) return;
  toast(msg, { kind: "error" });
}

// ---------------------------------------------------------------------------
// Menus: a [data-menu-trigger] button followed by a .menu element.
// ---------------------------------------------------------------------------

let openMenu: { trigger: HTMLElement; menu: HTMLElement } | null = null;

function menuItems(menu: HTMLElement): HTMLElement[] {
  return $$<HTMLElement>(".menu-item:not([disabled])", menu).filter((el) => el.offsetParent !== null);
}

export function positionPopover(anchor: HTMLElement, pop: HTMLElement, placement = "bottom") {
  const r = anchor.getBoundingClientRect();
  const w = pop.offsetWidth;
  const h = pop.offsetHeight;
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  let top = placement === "top" ? r.top - h - 4 : r.bottom + 4;
  if (top + h > vh - 8) top = Math.max(8, r.top - h - 4);
  if (top < 8) top = Math.min(vh - h - 8, r.bottom + 4);
  let left = r.left;
  if (left + w > vw - 8) left = Math.max(8, r.right - w);
  pop.style.top = `${Math.round(top)}px`;
  pop.style.left = `${Math.round(left)}px`;
}

export function closeMenu(focusTrigger = false) {
  if (!openMenu) return;
  const { trigger, menu } = openMenu;
  openMenu = null;
  menu.classList.remove("is-open");
  menu.hidden = true;
  trigger.setAttribute("aria-expanded", "false");
  if (focusTrigger) trigger.focus();
}

function openMenuFor(trigger: HTMLElement, given?: HTMLElement) {
  const menu = given ?? (trigger.nextElementSibling as HTMLElement | null);
  if (!menu || !menu.classList.contains("menu")) return;
  closeMenu();
  menu.hidden = false;
  trigger.setAttribute("aria-expanded", "true");
  positionPopover(trigger, menu, menu.dataset.placement);
  requestAnimationFrame(() => menu.classList.add("is-open"));
  openMenu = { trigger, menu };
  syncThemeChoice(menu);
  menuItems(menu)[0]?.focus({ preventScroll: true });
}

export interface MenuEntry {
  label: string;
  icon?: string;
  danger?: boolean;
  checked?: boolean;
  separatorBefore?: boolean;
  run: () => void;
}

/** Opens a menu built from `entries` next to `trigger` (for menus made in code). */
export function popupMenu(trigger: HTMLElement, entries: MenuEntry[], label = "Menu") {
  if (openMenu?.trigger === trigger) {
    closeMenu();
    return;
  }
  let host = document.getElementById("popup-menus");
  if (!host) {
    host = document.createElement("div");
    host.id = "popup-menus";
    document.body.appendChild(host);
  }
  host.innerHTML = "";
  const menu = document.createElement("div");
  menu.className = "menu";
  menu.setAttribute("role", "menu");
  menu.setAttribute("aria-label", label);
  menu.hidden = true;
  for (const e of entries) {
    if (e.separatorBefore) {
      const sep = document.createElement("div");
      sep.className = "menu-sep";
      menu.appendChild(sep);
    }
    const b = document.createElement("button");
    b.type = "button";
    b.className = "menu-item" + (e.danger ? " menu-item--danger" : "");
    b.setAttribute("role", e.checked === undefined ? "menuitem" : "menuitemcheckbox");
    if (e.checked !== undefined) b.setAttribute("aria-checked", String(e.checked));
    b.innerHTML = (e.icon ? iconMarkup(e.icon) : "") + `<span>${escapeHtml(e.label)}</span>`;
    b.addEventListener("click", (ev) => {
      ev.stopPropagation();
      closeMenu();
      e.run();
    });
    menu.appendChild(b);
  }
  host.appendChild(menu);
  openMenuFor(trigger, menu);
}

function syncThemeChoice(menu: HTMLElement) {
  const current = localStorage.getItem("facets.theme") || "system";
  for (const b of $$<HTMLElement>("[data-theme-choice]", menu)) {
    b.setAttribute("aria-checked", String(b.dataset.themeChoice === current));
  }
}

export function initMenus() {
  document.addEventListener("click", (ev) => {
    const target = ev.target as HTMLElement;
    const trigger = target.closest<HTMLElement>("[data-menu-trigger]");
    if (trigger) {
      ev.preventDefault();
      ev.stopPropagation();
      if (openMenu?.trigger === trigger) closeMenu();
      else openMenuFor(trigger);
      return;
    }
    if (openMenu) {
      const item = target.closest(".menu-item");
      if (item && openMenu.menu.contains(item)) {
        // Let the item's own action run first.
        setTimeout(() => closeMenu(), 0);
      } else if (!openMenu.menu.contains(target)) {
        closeMenu();
      }
    }
  });
  document.addEventListener("keydown", (ev) => {
    if (!openMenu) return;
    const items = menuItems(openMenu.menu);
    const i = items.indexOf(document.activeElement as HTMLElement);
    if (ev.key === "Escape") {
      ev.preventDefault();
      ev.stopPropagation();
      closeMenu(true);
    } else if (ev.key === "ArrowDown") {
      ev.preventDefault();
      items[(i + 1) % items.length]?.focus();
    } else if (ev.key === "ArrowUp") {
      ev.preventDefault();
      items[(i - 1 + items.length) % items.length]?.focus();
    } else if (ev.key === "Home") {
      ev.preventDefault();
      items[0]?.focus();
    } else if (ev.key === "End") {
      ev.preventDefault();
      items[items.length - 1]?.focus();
    } else if (ev.key === "Tab") {
      closeMenu();
    }
  }, true);
  window.addEventListener("resize", () => closeMenu());
  document.addEventListener("scroll", (ev) => {
    if (openMenu && !openMenu.menu.contains(ev.target as Node)) closeMenu();
  }, true);
}

// ---------------------------------------------------------------------------
// Dialogs: <dialog data-dialog> swapped into #dialog-root opens modally.
// ---------------------------------------------------------------------------

export function openDialogs(root: ParentNode) {
  for (const d of $$<HTMLDialogElement>("dialog[data-dialog]", root)) {
    if (d.open) continue;
    d.addEventListener("close", () => setTimeout(() => d.remove(), 200));
    d.addEventListener("click", (ev) => {
      // A click on the backdrop closes the dialog.
      if (ev.target === d) d.close();
    });
    d.showModal();
    const auto = d.querySelector<HTMLElement>("[autofocus]");
    auto?.focus();
  }
}

/** Asks before something that cannot be undone. Resolves true when confirmed. */
export function confirmDialog(title: string, text: string, action: string): Promise<boolean> {
  const root = document.getElementById("dialog-root");
  if (!root) return Promise.resolve(false);
  const d = document.createElement("dialog");
  d.className = "dialog";
  d.dataset.dialog = "";
  d.setAttribute("aria-labelledby", "confirm-title");
  d.innerHTML = `
    <form method="dialog" class="dialog__form">
      <div class="dialog__header"><h2 class="dialog__title" id="confirm-title"></h2></div>
      <div class="dialog__body"><p class="dialog__text"></p></div>
      <div class="dialog__footer">
        <button type="button" class="btn btn--secondary" data-close>Cancel</button>
        <button type="submit" class="btn btn--danger" value="ok" autofocus></button>
      </div>
    </form>`;
  d.querySelector(".dialog__title")!.textContent = title;
  d.querySelector(".dialog__text")!.textContent = text;
  d.querySelector("button[type=submit]")!.textContent = action;
  root.replaceChildren(d);
  return new Promise((resolve) => {
    d.addEventListener("close", () => resolve(d.returnValue === "ok"));
    openDialogs(root);
  });
}

export function closeDialogs() {
  for (const d of $$<HTMLDialogElement>("dialog[open]")) d.close();
}

export function initDialogs() {
  document.addEventListener("click", (ev) => {
    const close = (ev.target as HTMLElement).closest("[data-close]");
    if (close) close.closest("dialog")?.close();
  });
}
