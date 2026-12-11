// Tags: what the picker decides without the page — the name a typed text stands for,
// whether creating a tag is offered, and the list after a tag was toggled.

export interface Tag {
  id: string;
  name: string;
  color: string;
}

/** A tag as the picker lists it: with the space it lives in. */
export interface TagOption extends Tag {
  space: string;
  space_title: string;
}

/** The most characters a tag name has. */
export const MAX_NAME = 50;

/** The name a typed text stands for: without the leading number sign, trimmed, one line. */
export function cleanName(typed: string): string {
  return typed
    .replace(/[\u0000-\u001f\u007f]/g, " ")
    .trim()
    .replace(/^#+/, "")
    .trim()
    .slice(0, MAX_NAME);
}

/** A name the database takes: not empty, and without a number sign inside. */
export function validName(name: string): boolean {
  return name.length > 0 && !name.includes("#");
}

/**
 * The name to offer "Create …" for, or null: the caller may create tags in the space, the
 * typed text is a name, and the space has no tag of that name yet (in any case).
 */
export function createOffer(typed: string, found: TagOption[], space: string | null, canCreate: boolean): string | null {
  const name = cleanName(typed);
  if (!canCreate || !space || !validName(name)) return null;
  const taken = found.some((t) => t.space === space && t.name.toLowerCase() === name.toLowerCase());
  return taken ? null : name;
}

/** The list after `tag` was chosen: without it if it was there, with it at the end if not. */
export function toggleTag<T extends Tag>(list: T[], tag: T): T[] {
  return list.some((t) => t.id === tag.id) ? list.filter((t) => t.id !== tag.id) : [...list, tag];
}

/** "Tag in Space" when the tag is not of the current space. */
export function optionHint(t: TagOption, space: string | null): string {
  return t.space === space ? "" : t.space_title || "another space";
}
