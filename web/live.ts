// Live updates: one EventSource for the page's scopes and the sidebar's containers.
// Events carry ids only; listeners refetch what changed through the normal endpoints.
//
// A browser opens at most six HTTP/1.1 connections to a host, and an event stream holds
// one for as long as its page lives. So a page gives its stream up when it is hidden for
// good (navigation, back/forward cache), and the server ends the oldest stream of a session
// that holds more than a few.
//
// Every event has an id. A stream that opens after another says which id the page saw
// last, and the server sends what was missed in between; when it cannot (it restarted, too
// much happened, its own connection to the database was interrupted) it sends "resync",
// and the listeners refetch what is on screen.

export interface LiveEvent {
  object: string;
  container: string;
}

import { initial, loginUrl, scopeKey, scopeList, step, streamUrl, type Effect, type Input, type Stream } from "./logic/stream";

type Listener = (e: LiveEvent) => void;

let source: EventSource | null = null;
/** The id of the last event any stream of this page delivered. */
let lastId = "";
let state: Stream = initial();
let pageScopes: string[] = [];
let treeScopesFn: () => string[] = () => [];
/** Further scopes: lists of messages, the open thread, the caller's own principal id. */
const scopeSources = new Set<() => string[]>();
const listeners = new Set<Listener>();
const resyncListeners = new Set<() => void>();
let offlineTimer: number | undefined;
let reconnectTimer: number | undefined;
let returnTimer: number | undefined;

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

const scopes = (): string[] => scopeList(pageScopes, [...scopeSources].flatMap((f) => f()), treeScopesFn());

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
  clearTimeout(reconnectTimer);
  source?.close();
  source = null;
}

/** Tells the state machine what happened and does what it says. */
function dispatch(input: Input) {
  const [next, effects] = step(state, input);
  state = next;
  for (const e of effects) run(e);
}

function each(fs: Set<() => void>) {
  for (const f of fs) {
    try {
      f();
    } catch (err) {
      console.error(err);
    }
  }
}

function run(e: Effect) {
  switch (e.do) {
    case "open":
      openSource();
      break;
    case "close":
      closeSource();
      break;
    case "wait":
      clearTimeout(reconnectTimer);
      reconnectTimer = window.setTimeout(() => dispatch({ type: "timer" }), e.ms);
      break;
    case "check":
      void check();
      break;
    case "login":
      window.location.href = loginUrl(location.pathname + location.search);
      break;
    case "opened":
      each(openListeners);
      break;
    case "resync":
      resync();
      break;
    case "trouble":
      reportConnectionTrouble();
      break;
    case "ok":
      reportConnectionOk();
      break;
    case "return-later":
      // A displaced page asks again when it is used, or after a while when it is visible.
      clearTimeout(returnTimer);
      if (document.visibilityState === "visible") returnTimer = window.setTimeout(comeBack, e.ms);
      break;
  }
}

/** The stream was refused or ended for good: is the session still there? */
async function check() {
  let status = 0;
  try {
    const res = await fetch("/ui/unread", { credentials: "same-origin", headers: { Accept: "application/json" } });
    status = res.status;
  } catch {
    /* not reached: status 0 */
  }
  dispatch({ type: "status", status });
}

function connect() {
  dispatch({ type: "scopes", key: scopeKey(scopes()) });
}

function openSource() {
  closeSource();
  const es = new EventSource(streamUrl(state.key, lastId));
  source = es;
  const seen = (msg: Event) => {
    const id = (msg as MessageEvent).lastEventId;
    if (es === source && id) lastId = id;
  };
  es.onopen = () => {
    // With an id the server catches the stream up; this also holds when the browser
    // reconnects by itself, which sends the id of its own accord.
    if (es === source) dispatch({ type: "opened", caught: lastId !== "" });
  };
  // Where the stream stands: sent when it opens and now and then while nothing of its
  // own happens.
  es.addEventListener("hello", seen);
  // The server cannot say what was missed.
  es.addEventListener("resync", (msg) => {
    seen(msg);
    if (es === source) resync();
  });
  // A newer stream of this session took our place (other tabs, pages the browser keeps
  // alive).
  es.addEventListener("replaced", () => {
    if (es === source) dispatch({ type: "replaced" });
  });
  es.onmessage = (msg) => {
    seen(msg);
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
    // The stream ended (lifetime, restart, network), or was refused (for example a 401).
    if (es === source) dispatch({ type: "error", closed: es.readyState === EventSource.CLOSED });
  };
}

function comeBack() {
  clearTimeout(returnTimer);
  dispatch({ type: "return" });
}

window.addEventListener("online", () => dispatch({ type: "online" }));

// Leaving the page, also into the back/forward cache: give the connection back at once.
window.addEventListener("pagehide", () => {
  clearTimeout(pending);
  dispatch({ type: "suspend" });
});
window.addEventListener("pageshow", () => {
  dispatch({ type: "resume" });
  // The scopes may have changed while the page was away.
  connect();
});
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible") comeBack();
  else clearTimeout(returnTimer);
});
window.addEventListener("focus", comeBack);
document.addEventListener("pointerdown", comeBack, true);
document.addEventListener("keydown", comeBack, true);
