// What a picker says when it has nothing to list (implementation3.md section 1.5).

export type PickerKind = "people" | "relation" | "file";

/** The kind of picker a relation column opens. */
export function pickerKind(c: { file?: boolean; people?: boolean }): PickerKind {
  return c.file ? "file" : c.people ? "people" : "relation";
}

/** The text in three parts; `name` is the table's name, which the picker sets in italics. */
export interface EmptyParts {
  before: string;
  name: string;
  after: string;
}

/**
 * The text of an empty list: one for "nothing there yet", one for "nothing matches the
 * search". A picker of rows names the table (`table`) its rows come from.
 */
export function emptyParts(kind: PickerKind, query: string, table?: string | null): EmptyParts {
  const plain = (before: string): EmptyParts => ({ before, name: "", after: "" });
  const searched = query.trim() !== "";
  if (kind === "people") return plain(searched ? "No matching people" : "No users yet");
  if (kind === "file") return plain(searched ? "No matching files" : "No files yet");
  if (searched) return plain("No matching rows");
  return { before: "No rows in ", name: table?.trim() || "Untitled", after: " yet" };
}

/** The same as one string. */
export function emptyText(kind: PickerKind, query: string, table?: string | null): string {
  const p = emptyParts(kind, query, table);
  return p.before + p.name + p.after;
}
