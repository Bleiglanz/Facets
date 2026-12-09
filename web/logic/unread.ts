// Unread counters of the sidebar: what the server counted, which live events concern them,
// and what each channel and place shows. The server counts (it never counts the caller's
// own messages); this module decides when to ask again and what to show meanwhile.

export interface Unread {
  /** Unread messages per channel. */
  counts: Record<string, number>;
  /** For each unread channel, the places it is inside, outermost first. */
  parents: Record<string, string[]>;
  /** Channels to listen to, also when their space is collapsed in the sidebar. */
  watch: string[];
  /** Unread notifications. */
  inbox: number;
}

export const empty = (): Unread => ({ counts: {}, parents: {}, watch: [], inbox: 0 });

const count = (n: unknown): number => (typeof n === "number" && Number.isFinite(n) && n > 0 ? Math.floor(n) : 0);

/** The answer of the server as a state; whatever is missing or malformed counts as nothing. */
export function fromServer(raw: unknown): Unread {
  const r = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  const counts: Record<string, number> = {};
  if (r.channels && typeof r.channels === "object") {
    for (const [id, n] of Object.entries(r.channels as Record<string, unknown>)) if (count(n)) counts[id] = count(n);
  }
  const parents: Record<string, string[]> = {};
  if (r.parents && typeof r.parents === "object") {
    for (const [id, list] of Object.entries(r.parents as Record<string, unknown>)) if (Array.isArray(list)) parents[id] = list.map(String);
  }
  return { counts, parents, watch: Array.isArray(r.watch) ? r.watch.map(String) : [], inbox: count(r.inbox) };
}

/** The channels to listen to changed: the stream must be reopened. */
export const watchChanged = (a: Unread, b: Unread): boolean => a.watch.join(",") !== b.watch.join(",");

export interface LiveChange {
  object: string;
  container: string;
}

/**
 * A live event concerns the counters when it is about the caller (a notification, a read
 * marker set in another tab, a conversation someone opened) or about a channel listened
 * to. A message the caller sent from this page is never counted: its event is passed over.
 */
export function concerns(e: LiveChange, me: string, channels: string[], own: ReadonlySet<string>): boolean {
  if (!me) return false;
  if (e.object === me) return true;
  if (own.has(e.object)) return false;
  return !!e.container && channels.includes(e.container);
}

/** The channel was read: it counts nothing until the server says otherwise. */
export function markRead(s: Unread, channel: string): Unread {
  if (!s.counts[channel]) return s;
  const counts = { ...s.counts };
  delete counts[channel];
  return { ...s, counts };
}

/** What a channel shows; the one being read shows nothing while its messages arrive. */
export const shown = (s: Unread, channel: string, reading?: string): number => (channel === reading ? 0 : s.counts[channel] || 0);

/** The text of a badge. */
export const badgeText = (n: number): string => (n > 99 ? "99+" : String(n));

/**
 * The places that say "unread inside": for each unread channel that is not on screen, the
 * innermost of its places that is. Each place once.
 */
export function insideMarks(s: Unread, onScreen: (id: string) => boolean, reading?: string): string[] {
  const marks: string[] = [];
  for (const [id, n] of Object.entries(s.counts)) {
    if (n <= 0 || id === reading || onScreen(id)) continue;
    const place = [...(s.parents[id] ?? [])].reverse().find((p) => onScreen(p));
    if (place && !marks.includes(place)) marks.push(place);
  }
  return marks;
}

/** Everything unread, for one glance: channels and notifications. */
export const total = (s: Unread, reading?: string): number => Object.keys(s.counts).reduce((n, id) => n + shown(s, id, reading), 0) + s.inbox;
