// Optimistic cell updates: an edit shows at once, the server confirms it with the row as
// it now is, or refuses it and the cell goes back. More than one edit may be under way;
// an answer never overwrites a newer edit that is still waiting for its own.

export interface PendingEdit {
  token: number;
  row: string;
  field: string;
  /** What the cell shows since this edit. */
  value: unknown;
  /** What the cell goes back to when this edit is refused. */
  before: unknown;
}

export class Edits {
  private seq = 0;
  private waiting: PendingEdit[] = [];

  /** An edit was made and sent: `before` is what the cell showed until then. */
  start(row: string, field: string, value: unknown, before: unknown): number {
    const token = ++this.seq;
    this.waiting.push({ token, row, field, value, before });
    return token;
  }

  private take(token: number): PendingEdit | null {
    const i = this.waiting.findIndex((e) => e.token === token);
    return i < 0 ? null : this.waiting.splice(i, 1)[0];
  }

  /**
   * The server applied the edit and answered with the row. Returns what the row shows now:
   * the server's values, except in cells whose own edit is still waiting. Null when the
   * edit is not known (its row was dropped): nothing is to be shown.
   */
  confirmed(token: number, fresh: Record<string, unknown>): Record<string, unknown> | null {
    const done = this.take(token);
    if (!done) return null;
    const shown = { ...fresh };
    const rebased = new Set<string>();
    for (const e of this.waiting) {
      if (e.row !== done.row) continue;
      // The oldest waiting edit of a cell goes back to what the server has now.
      if (!rebased.has(e.field) && e.field in fresh) e.before = fresh[e.field];
      rebased.add(e.field);
      shown[e.field] = e.value;
    }
    return shown;
  }

  /**
   * The server refused the edit. Returns the cell to put back, or null when a newer edit
   * of the same cell is still waiting (the cell keeps showing that one) or the edit is not
   * known.
   */
  failed(token: number): { field: string; value: unknown } | null {
    const gone = this.take(token);
    if (!gone) return null;
    const same = this.waiting.filter((e) => e.row === gone.row && e.field === gone.field);
    const later = same.find((e) => e.token > gone.token);
    if (later) {
      // The newer edit started from the refused value: it now goes back past it.
      if (!same.some((e) => e.token < gone.token)) later.before = gone.before;
      return null;
    }
    const earlier = same[same.length - 1];
    return { field: gone.field, value: earlier ? earlier.value : gone.before };
  }

  /** The row is gone (deleted, or no longer visible): its edits are forgotten. */
  drop(row: string): void {
    this.waiting = this.waiting.filter((e) => e.row !== row);
  }

  /** How many edits wait for an answer, of one row or of all. */
  pending(row?: string): number {
    return row === undefined ? this.waiting.length : this.waiting.filter((e) => e.row === row).length;
  }
}
