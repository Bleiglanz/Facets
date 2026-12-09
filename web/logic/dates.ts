// The date picker's rules: what typed text means, which days a month grid shows, and where
// the keyboard moves. No DOM; "today" is an argument.

const p2 = (n: number) => String(n).padStart(2, "0");

/** A local date as "YYYY-MM-DD". */
export const ymd = (d: Date) => `${String(d.getFullYear()).padStart(4, "0")}-${p2(d.getMonth() + 1)}-${p2(d.getDate())}`;

/** A local time as "HH:MM". */
export const hm = (d: Date) => `${p2(d.getHours())}:${p2(d.getMinutes())}`;

/** A date of the calendar, years 1 to 9999. */
export function validDate(y: number, m: number, d: number): boolean {
  if (y < 1 || y > 9999 || m < 1 || m > 12 || d < 1) return false;
  const t = new Date(2000, 0, 1);
  t.setFullYear(y, m - 1, d);
  return t.getMonth() === m - 1 && t.getDate() === d;
}

/** The local date of a "YYYY-MM-DD…" value, at midnight. */
export function dateOf(s: string): Date {
  const t = new Date(2000, 0, 1);
  t.setFullYear(Number(s.slice(0, 4)), Number(s.slice(5, 7)) - 1, Number(s.slice(8, 10)));
  return t;
}

/**
 * The canonical value of typed text: "YYYY-MM-DD" or "YYYY-MM-DDTHH:MM"; null when the text
 * is empty; undefined when it is not a date.
 */
export function parseTyped(text: string, time: boolean): string | null | undefined {
  const s = text.trim();
  if (!s) return null;
  const m = /^(?:(\d{4})-(\d{1,2})-(\d{1,2})|(\d{1,2})\.(\d{1,2})\.(\d{4}))(?:[T ,]+(\d{1,2}):(\d{2}))?$/.exec(s);
  if (!m) return undefined;
  const y = Number(m[1] ?? m[6]);
  const mo = Number(m[2] ?? m[5]);
  const d = Number(m[3] ?? m[4]);
  if (!validDate(y, mo, d)) return undefined;
  const date = `${String(y).padStart(4, "0")}-${p2(mo)}-${p2(d)}`;
  if (!time) return m[7] === undefined ? date : undefined;
  const h = Number(m[7] ?? 0);
  const mi = Number(m[8] ?? 0);
  if (h > 23 || mi > 59) return undefined;
  return `${date}T${p2(h)}:${p2(mi)}`;
}

/** A typed time as "HH:MM"; null when it is none. */
export function parseTime(text: string): string | null {
  const m = /^(\d{1,2}):(\d{2})$/.exec(text.trim());
  return m && Number(m[1]) < 24 && Number(m[2]) < 60 ? `${p2(Number(m[1]))}:${m[2]}` : null;
}

/** A canonical value as the text shown in the input. */
export function toDisplay(value: string | null | undefined): string {
  return value ? value.slice(0, 16).replace("T", " ") : "";
}

const inRange = (d: Date) => d.getFullYear() >= 1 && d.getFullYear() <= 9999;

/** The same day `n` months on, or the last day of that month; unchanged outside years 1 to 9999. */
export function addMonths(cursor: Date, n: number): Date {
  const day = cursor.getDate();
  const next = new Date(cursor);
  next.setDate(1);
  next.setMonth(next.getMonth() + n);
  const last = new Date(next);
  last.setMonth(last.getMonth() + 1, 0);
  next.setDate(Math.min(day, last.getDate()));
  return inRange(next) ? next : cursor;
}

/** `n` days on; unchanged outside years 1 to 9999. */
export function addDays(cursor: Date, n: number): Date {
  const next = new Date(cursor);
  next.setDate(next.getDate() + n);
  return inRange(next) ? next : cursor;
}

/** The place of a day in its week, Monday first: 0 to 6. */
export const weekday = (d: Date) => (d.getDay() + 6) % 7;

/** Where a key moves the focused day; null for a key that moves nothing. */
export function moveByKey(cursor: Date, key: string, shift = false): Date | null {
  switch (key) {
    case "ArrowLeft":
      return addDays(cursor, -1);
    case "ArrowRight":
      return addDays(cursor, 1);
    case "ArrowUp":
      return addDays(cursor, -7);
    case "ArrowDown":
      return addDays(cursor, 7);
    case "Home":
      return addDays(cursor, -weekday(cursor));
    case "End":
      return addDays(cursor, 6 - weekday(cursor));
    case "PageUp":
      return addMonths(cursor, shift ? -12 : -1);
    case "PageDown":
      return addMonths(cursor, shift ? 12 : 1);
    default:
      return null;
  }
}

export interface Day {
  /** "YYYY-MM-DD" */
  key: string;
  date: Date;
  /** A day of the month before or after the one shown. */
  outside: boolean;
  today: boolean;
  selected: boolean;
  /** The day the keyboard is on. */
  focus: boolean;
}

/** The six weeks a month is shown in, Monday first. */
export function monthGrid(cursor: Date, selected: string | null, today: string): Day[] {
  const first = new Date(cursor);
  first.setDate(1);
  const start = new Date(first);
  start.setDate(1 - weekday(first));
  const at = ymd(cursor);
  const days: Day[] = [];
  for (let i = 0; i < 42; i++) {
    const date = new Date(start);
    date.setDate(start.getDate() + i);
    const key = ymd(date);
    days.push({ key, date, outside: date.getMonth() !== cursor.getMonth(), today: key === today, selected: key === selected, focus: key === at });
  }
  return days;
}
