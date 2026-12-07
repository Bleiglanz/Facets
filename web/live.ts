// Live updates: one EventSource for the page's scopes and the sidebar's containers.
// Events carry ids only; listeners refetch what changed through the normal endpoints.

export interface LiveEvent {
  object: string;
  container: string;
}

type Listener = (e: LiveEvent) => void;

const MAX_SCOPES = 50;
let source: EventSource | null = null;
let currentKey = "";
let pageScopes: string[] = [];
let treeScopesFn: () => string[] = () => [];
const listeners = new Set<Listener>();
let offlineTimer: number | undefined;
let reconnectTimer: number | undefined;

export function onLive(f: Listener): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}

export function setTreeScopes(f: () => string[]) {
  treeScopesFn = f;
}

export function setPageScopes(scopes: string[]) {
  pageScopes = scopes;
  resubscribe();
}

function scopes(): string[] {
  const all = [...pageScopes, ...treeScopesFn()];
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

function connect() {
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
  es.onopen = () => reportConnectionOk();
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

window.addEventListener("online", () => {
  currentKey = "";
  connect();
});
