// What the open page lets its reader change, and whether a fresh copy of the page says
// otherwise (implementation3.md section 2, item 1: rights withdrawn while a page is open).

/** The collaboration socket's close code for "your rights on this text changed". */
export const CLOSE_RIGHTS = 4003;

export interface PageAccess {
  /** The title can be edited; null when the page has no title field. */
  title: boolean | null;
  /** Per collaborative text ("object/column"): it can be edited. */
  editors: Record<string, boolean>;
}

/** Whether `fresh`, the same page fetched again, allows something else than `shown`. */
export function accessChanged(shown: PageAccess, fresh: PageAccess): boolean {
  if (shown.title !== null && fresh.title !== null && shown.title !== fresh.title) return true;
  for (const [key, editable] of Object.entries(shown.editors)) {
    // A text that is no longer on the page is no question of rights.
    if (key in fresh.editors && fresh.editors[key] !== editable) return true;
  }
  return false;
}

/** Whether the socket was closed because the rights changed. */
export function rightsChanged(code: number | undefined | null): boolean {
  return code === CLOSE_RIGHTS;
}

/** Whether the provider may connect again by itself after a close with `code`. */
export function reconnects(code: number): boolean {
  // 4001/4002: start over from the server's state; 4003: ask what is allowed now;
  // 44xx: the session is over.
  return ![4001, 4002, CLOSE_RIGHTS].includes(code) && !(code >= 4400 && code < 4500);
}
