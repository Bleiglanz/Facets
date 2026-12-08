// Live updates: one EventSource for the page's scopes and the sidebar's containers.
// Events carry ids only; listeners refetch what changed through the normal endpoints.
//
// A browser opens at most six HTTP/1.1 connections to a host, and an event stream holds
// one for as long as its page lives. So a page gives its stream up when it is hidden for
// good (navigation, back/forward cache), and the server ends the oldest stream of a session
// that holds more than a few. After any gap the listeners are told to refetch.

export interface LiveEvent {
  object: string;
  container: string;
}

type Listener = (e: LiveEvent) => void;

const MAX_SCOPES = 100;
let source: EventSource | null = null;
let currentKey = "";
let pageScopes: string[] = [];
let treeScopesFn: () => string[] = () => [];
/** Further scopes: lists of messages, the open thread, the caller's own principal id. */
const scopeSources = new Set<() => string[]>();
const listeners = new Set<Listener>();
const resyncListeners = new Set<() => void>();
let offlineTimer: number | undefined;
let reconnectTimer: number | undefined;
/** The page is leaving or in the back/forward cache: no stream. */
let suspended = false;
/** The server ended our stream in favour of a newer one of this session. */
let displaced = false;
/** Events may have been missed since the last stream; refetch when the next one opens. */
let missed = false;
/** How long a displaced page that is visible waits before it asks for a stream again. */
const DISPLACED_RETRY_MS = 20_000;

export function onLive(f: Listener): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}

/** Registers `f` to run when events may have been missed: refetch what is on screen. */
export function onResync(f: () => void): () => void {
  resyncListeners.add(f);
  return () => resyncListeners.delete(f);
}

const openListeners = new Set<() => void>();
/**
 * Registers `f` to run whenever a stream has opened. Between the moment a page was
 * rendered and the moment its stream listens, events are lost: what must not miss one
 * (a list of messages) fetches its newest state again here.
 */
export function onStreamOpen(f: () => void): () => void {
  openListeners.add(f);
  return () => openListeners.delete(f);
}

function resync() {
  for (const f of resyncListeners) {
    try {
      f();
    } catch (err) {
      console.error(err);
    }
  }
}

export function setTreeScopes(f: () => string[]) {
  treeScopesFn = f;
}

export function setPageScopes(scopes: string[]) {
  pageScopes = scopes;
  resubscribe();
}

/** Adds scopes that are computed whenever the stream is (re)opened. Returns the remover. */
export function addScopeSource(f: () => string[]): () => void {
  scopeSources.add(f);
  resubscribe();
  return () => {
    scopeSources.delete(f);
    resubscribe();
  };
}

function scopes(): string[] {
  // The page and the dynamic sources first: the cap cuts the sidebar's containers last.
  const all = [...pageScopes, ...[...scopeSources].flatMap((f) => f()), ...treeScopesFn()];
  return [...new Set(all.filter((s) => /^[0-9a-f-]{36}$/.test(s)))].slice(0, MAX_SCOPES);
}

let pending: number | undefined;
/** Reconnects when the set of scopes changed (debounced). */
export function resubscribe() {
  clearTimeout(pending);
  pending = window.setTimeout(connect, 150);
}

function setOffline(offline: boolean) {
  const bar = document.getElementById("offline-bar");
  if (bar) bar.hidden = !offline;
  document.documentElement.classList.toggle("is-offline", offline);
}

/** Shows the "Reconnecting…" bar when the stream stays down for a while. */
export function reportConnectionTrouble() {
  clearTimeout(offlineTimer);
  offlineTimer = window.setTimeout(() => setOffline(true), 2500);
}

export function reportConnectionOk() {
  clearTimeout(offlineTimer);
  setOffline(false);
}

function closeSource() {
  clearTimeout(pending);
  clearTimeout(reconnectTimer);
  source?.close();
  source = null;
  currentKey = "";
}

function connect() {
  if (suspended || displaced) return;
  const list = scopes().sort();
  const key = list.join(",");
  if (source && key === currentKey && source.readyState !== EventSource.CLOSED) return;
  source?.close();
  source = null;
  currentKey = key;
  if (!list.length) return;
  const url = "/events?" + list.map((s) => "scope=" + s).join("&");
  const es = new EventSource(url);
  source = es;
  es.onopen = () => {
    reportConnectionOk();
    if (es === source) {
      for (const f of openListeners) {
        try {
          f();
        } catch (err) {
          console.error(err);
        }
      }
    }
    if (es === source && missed) {
      missed = false;
      resync();
    }
  };
  // A newer stream of this session took our place (other tabs, pages the browser keeps
  // alive). Do not reconnect at once, which would only displace another page in turn.
  es.addEventListener("replaced", () => {
    if (es !== source) return;
    closeSource();
    displaced = true;
    missed = true;
    scheduleReturn();
  });
  es.onmessage = (msg) => {
    let data: LiveEvent;
    try {
      data = JSON.parse(msg.data);
    } catch {
      return;
    }
    for (const f of listeners) {
      try {
        f(data);
      } catch (err) {
        console.error(err);
      }
    }
  };
  es.onerror = () => {
    if (es !== source) return;
    // The stream ended (lifetime, restart, network): events may be missed until it is back.
    missed = true;
    reportConnectionTrouble();
    if (es.readyState === EventSource.CLOSED) {
      // The browser gave up (for example after a 401): try again later.
      clearTimeout(reconnectTimer);
      reconnectTimer = window.setTimeout(() => {
        currentKey = "";
        connect();
      }, 3000);
    }
  };
}

let returnTimer: number | undefined;
/** A displaced page asks again when it is used, or after a while when it is visible. */
function scheduleReturn() {
  clearTimeout(returnTimer);
  if (document.visibilityState === "visible") returnTimer = window.setTimeout(comeBack, DISPLACED_RETRY_MS);
}

function comeBack() {
  clearTimeout(returnTimer);
  if (!displaced || suspended) return;
  displaced = false;
  connect();
}

window.addEventListener("online", () => {
  currentKey = "";
  connect();
});

// Leaving the page, also into the back/forward cache: give the connection back at once.
window.addEventListener("pagehide", () => {
  suspended = true;
  if (source) missed = true;
  closeSource();
});
window.addEventListener("pageshow", () => {
  if (!suspended) return;
  suspended = false;
  displaced = false;
  connect();
});
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible") comeBack();
  else clearTimeout(returnTimer);
});
window.addEventListener("focus", comeBack);
document.addEventListener("pointerdown", comeBack, true);
document.addEventListener("keydown", comeBack, true);
