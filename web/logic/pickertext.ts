// What a picker says when it has nothing to list.

export type PickerKind = "relation" | "file";

/** The text of an empty list: one for "nothing there yet", one for "nothing matches". */
export function emptyText(kind: PickerKind, query: string): string {
  if (kind === "file") return query ? "No matching files" : "No files attached to this row yet";
  return query ? "No matching rows" : "No rows to link to";
}
