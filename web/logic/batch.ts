// Fetching after events, without a storm: the events of one list are collected for a
// moment and fetched in a single request, and every page waits a little longer by chance,
// so that the readers of a busy channel do not all ask in the same instant.

/** How long events for one list are collected before they are fetched together. */
export const COLLECT_MS = 150;
/** The most a page adds to that by chance. */
export const JITTER_MS = 200;
/** The most messages one request names; beyond that the newest page is fetched instead. */
export const BATCH_MAX = 50;

/** The wait before a batch is fetched; `random` is a number from 0 up to 1. */
export const batchDelay = (random: number): number => COLLECT_MS + Math.floor(Math.min(Math.max(random, 0), 0.999999) * JITTER_MS);

/** The pending ids with one more, each once, in the order they were first named. */
export const addToBatch = (pending: string[], id: string): string[] => (pending.includes(id) ? pending : [...pending, id]);

export type Fetch =
  /** Ask for these messages by id. */
  | { how: "changed"; url: string; ids: string[] }
  /** Too many changed: fetch the newest page and merge it. */
  | { how: "page" }
  | { how: "nothing" };

/** What to fetch for the ids collected for a container. */
export function batchFetch(container: string, pending: string[]): Fetch {
  if (!pending.length) return { how: "nothing" };
  if (pending.length > BATCH_MAX) return { how: "page" };
  return { how: "changed", url: `/ui/messages/${container}/changed?ids=${pending.join(",")}`, ids: pending };
}

/** The messages that were asked for and are not in the answer: they are gone. */
export const goneFrom = (asked: string[], got: string[]): string[] => asked.filter((id) => !got.includes(id));

/** How often a fetch that the server could not answer is tried again. */
export const RETRIES = 3;

/**
 * The wait before a failed fetch is tried again, or null when it is not: the server was
 * not reached (status 0) or was too busy (429, 5xx), and there are tries left. Each wait
 * is twice the one before; `random` (0 up to 1) spreads the readers out.
 */
export function retryAfter(attempt: number, status: number, random: number): number | null {
  const busy = status === 0 || status === 429 || status >= 500;
  if (!busy || attempt >= RETRIES) return null;
  return 1000 * 2 ** attempt + Math.floor(Math.min(Math.max(random, 0), 0.999999) * 1000);
}
