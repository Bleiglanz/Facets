// A list of messages as it is read: a divider where a day begins, consecutive messages of
// one author within five minutes under one name, and the "New" line. No DOM; "today" is an
// argument.

/** Consecutive messages of one author within this time share one avatar and name. */
export const GROUP_MS = 5 * 60 * 1000;

export interface Msg {
  id: string;
  author: string;
  /** When it was sent, in milliseconds; NaN when unknown. */
  ts: number;
  /** It is being edited in place: shown in full. */
  editing?: boolean;
}

export interface Placed {
  id: string;
  /** A day divider stands above: the local date it names. */
  day: Date | null;
  /** The "New" line stands above. */
  isNew: boolean;
  /** Continues the group of the message before: no avatar, no name. */
  cont: boolean;
}

/** The local day of a time, as a key. */
export const dayKey = (d: Date): string => `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`;

export function group(msgs: Msg[], firstNew?: string | null): Placed[] {
  const out: Placed[] = [];
  let prev: { author: string; ts: number; day: string } | null = null;
  for (const m of msgs) {
    const date = new Date(m.ts);
    const day = isNaN(m.ts) ? "" : dayKey(date);
    const isNew = !!firstNew && m.id === firstNew;
    const cont = !!prev && !isNew && prev.day === day && prev.author === m.author && m.ts - prev.ts < GROUP_MS && !m.editing;
    out.push({ id: m.id, day: day && day !== prev?.day ? date : null, isNew, cont });
    prev = { author: m.author, ts: m.ts, day };
  }
  return out;
}

/** The text of a day divider: "Today", "Yesterday", or the date (with the year when it is another). */
export function dayLabel(d: Date, today: Date, locale?: string): string {
  const start = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((start(today) - start(d)) / 86_400_000);
  if (diff === 0) return "Today";
  if (diff === 1) return "Yesterday";
  return d.getFullYear() === today.getFullYear()
    ? new Intl.DateTimeFormat(locale, { weekday: "long", day: "numeric", month: "long" }).format(d)
    : new Intl.DateTimeFormat(locale, { day: "numeric", month: "long", year: "numeric" }).format(d);
}
