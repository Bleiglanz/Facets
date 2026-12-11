// The event-stream client as a state machine: which scopes it asks for, when it opens,
// how long it waits after a failure, and when it sends the browser to the login page.
// `step` is pure: it takes what happened and says what to do; live.ts does it.

export const MAX_SCOPES = 100;

const UUID = /^[0-9a-f-]{36}$/;

/**
 * The scopes a stream asks for: the page's first, then the dynamic ones (lists of messages,
 * the caller's own id), then the sidebar's containers, so that the cap cuts the sidebar
 * last. Only ids, each once.
 */
export function scopeList(page: string[], dynamic: string[], tree: string[]): string[] {
  const all = [...page, ...dynamic, ...tree].filter((s) => UUID.test(s));
  return [...new Set(all)].slice(0, MAX_SCOPES);
}

/** What identifies a set of scopes: a stream is reopened when it changes. */
export const scopeKey = (list: string[]): string => [...list].sort().join(",");

/** An event id as the server sends it: the start-up token of the server and a number. */
const EVENT_ID = /^[0-9a-f]{1,16}-[0-9]{1,20}$/;

/**
 * The address of the stream for a scope key. `last` is the id of the last event the page
 * saw: the server then sends first what these scopes would have received since.
 */
export const streamUrl = (key: string, last = ""): string =>
  "/events?" +
  key
    .split(",")
    .map((s) => "scope=" + s)
    .join("&") +
  (EVENT_ID.test(last) ? "&last=" + last : "");

/** The waits after the first, second, … failed attempt in a row. */
export const BACKOFF_MS = [1000, 2000, 4000, 8000, 15_000, 30_000];

export const backoff = (failures: number): number => BACKOFF_MS[Math.min(Math.max(0, failures), BACKOFF_MS.length - 1)];

/** How long a displaced page that is visible waits before it asks for a stream again. */
export const DISPLACED_RETRY_MS = 20_000;

export type Phase =
  /** No scopes: no stream. */
  | "idle"
  | "connecting"
  | "open"
  /** The stream was refused or broke off; asking the server whether we are still signed in. */
  | "checking"
  /** Waiting before the next attempt. */
  | "waiting"
  /** The server ended our stream in favour of a newer one of this session. */
  | "displaced"
  /** The page is leaving or in the back/forward cache. */
  | "suspended"
  /** The session is over: the browser goes to the login page. */
  | "signed-out";

export interface Stream {
  phase: Phase;
  /** The scope key wanted; "" for none. */
  key: string;
  /** Failed attempts in a row. */
  failures: number;
  /** Events may have been missed: refetch when the next stream opens without catching up. */
  missed: boolean;
}

export const initial = (): Stream => ({ phase: "idle", key: "", failures: 0, missed: false });

export type Input =
  /** The set of scopes wanted, as a key. */
  | { type: "scopes"; key: string }
  /**
   * A stream is open. `caught`: it was opened with the id of the last event seen, so the
   * server sends what was missed, or says that it cannot.
   */
  | { type: "opened"; caught?: boolean }
  /** The stream reported an error; `closed` when the browser will not retry by itself. */
  | { type: "error"; closed: boolean }
  /** The answer to the check: an HTTP status, 0 when the server was not reached. */
  | { type: "status"; status: number }
  | { type: "timer" }
  | { type: "replaced" }
  /** A displaced page is used again, or has waited long enough. */
  | { type: "return" }
  | { type: "suspend" }
  | { type: "resume" }
  | { type: "online" };

export type Effect =
  /** Open a stream for the key, in place of any other; pending waits are cancelled. */
  | { do: "open" }
  | { do: "close" }
  | { do: "wait"; ms: number }
  | { do: "check" }
  | { do: "login" }
  /** Tell the listeners that a stream is open that does not catch up by itself. */
  | { do: "opened" }
  | { do: "resync" }
  | { do: "trouble" }
  | { do: "ok" }
  | { do: "return-later"; ms: number };

const live = (p: Phase) => p === "connecting" || p === "open";

export function step(s: Stream, input: Input): [Stream, Effect[]] {
  const start = (from: Stream): [Stream, Effect[]] =>
    from.key ? [{ ...from, phase: "connecting" }, [{ do: "open" }]] : [{ ...from, phase: "idle" }, [{ do: "close" }]];

  switch (input.type) {
    case "scopes": {
      const next = { ...s, key: input.key };
      if (s.phase === "suspended" || s.phase === "displaced" || s.phase === "signed-out") return [next, []];
      if (input.key === s.key && s.phase !== "idle") return [next, []];
      if (!input.key) return s.phase === "idle" ? [next, []] : [{ ...next, phase: "idle" }, [{ do: "close" }]];
      return start(next);
    }
    case "opened": {
      if (!live(s.phase)) return [s, []];
      const effects: Effect[] = [{ do: "ok" }];
      // A stream that says what it saw last is sent what happened since, also for what
      // came on screen meanwhile. Without that, what was rendered a moment ago is fetched
      // again, and after a gap everything on screen may be stale.
      if (!input.caught) effects.push({ do: "opened" });
      if (s.missed && !input.caught) effects.push({ do: "resync" });
      return [{ ...s, phase: "open", failures: 0, missed: false }, effects];
    }
    case "error": {
      if (!live(s.phase)) return [s, []];
      // The browser retries by itself unless it has given up (a refusal, for example a 401).
      if (!input.closed) return [{ ...s, phase: "connecting", missed: true }, [{ do: "trouble" }]];
      return [{ ...s, phase: "checking", missed: true }, [{ do: "trouble" }, { do: "close" }, { do: "check" }]];
    }
    case "status": {
      if (s.phase !== "checking") return [s, []];
      if (input.status === 401) return [{ ...s, phase: "signed-out" }, [{ do: "login" }]];
      return [{ ...s, phase: "waiting", failures: s.failures + 1 }, [{ do: "wait", ms: backoff(s.failures) }]];
    }
    case "timer":
      return s.phase === "waiting" ? start(s) : [s, []];
    case "replaced":
      // Not at once again, which would only displace another page in turn.
      if (!live(s.phase)) return [s, []];
      return [{ ...s, phase: "displaced", missed: true }, [{ do: "close" }, { do: "return-later", ms: DISPLACED_RETRY_MS }]];
    case "return":
      return s.phase === "displaced" ? start(s) : [s, []];
    case "suspend":
      if (s.phase === "signed-out" || s.phase === "suspended") return [s, []];
      return [{ ...s, phase: "suspended", missed: s.missed || s.phase !== "idle" }, [{ do: "close" }]];
    case "resume":
      return s.phase === "suspended" ? start(s) : [s, []];
    case "online":
      // The network is back: try now, and count failures anew.
      if (s.phase === "idle" || s.phase === "suspended" || s.phase === "displaced" || s.phase === "signed-out") return [s, []];
      return start({ ...s, failures: 0 });
  }
}

/** Where the browser goes when the session is over. */
export const loginUrl = (pathAndQuery: string): string => "/login?next=" + encodeURIComponent(pathAndQuery);
