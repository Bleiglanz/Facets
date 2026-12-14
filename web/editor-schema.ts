// The editor's document schema, shared by the browser editor and the collaboration spike.
// The server (src/collab) builds and reads documents of exactly this shape.

import type { Extensions } from "@tiptap/core";
import StarterKit from "@tiptap/starter-kit";
import { TaskItem, TaskList } from "@tiptap/extension-list";
import Image from "@tiptap/extension-image";
import Link from "@tiptap/extension-link";
import { mergeAttributes } from "@tiptap/core";
import { linkAttributes, linkTarget } from "./logic/links";

/** The only image sources a document may show: files of this workspace. */
export const FILE_SRC = /^\/f\/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

/** A block image whose source is an uploaded file (`/f/{id}`); anything else shows nothing. */
const FileImage = Image.extend({
  renderHTML({ HTMLAttributes }) {
    const { src, alt } = HTMLAttributes as { src?: string; alt?: string };
    const ok = typeof src === "string" && FILE_SRC.test(src);
    return ["img", mergeAttributes(this.options.HTMLAttributes, { src: ok ? src : null, alt: alt ?? "", loading: "lazy", draggable: "false" })];
  },
  // No "![alt](address)" typing rule: images come from uploads only.
  addInputRules() {
    return [];
  },
});

/**
 * A link whose address is all the document decides. A collaborator's client can store any
 * `target`, `rel` and `class` with a link; they are never put on the element.
 */
const SafeLink = Link.extend({
  renderHTML({ HTMLAttributes }) {
    return ["a", linkAttributes(HTMLAttributes as { href?: unknown; title?: unknown }), 0];
  },
});

/** The fragment name the Yjs binding uses inside the Y.Doc. */
export const FRAGMENT = "default";

export function schemaExtensions(): Extensions {
  return [
    StarterKit.configure({
      // Collaboration brings its own undo manager.
      undoRedo: false,
      underline: false,
      heading: { levels: [1, 2, 3] },
      // The link mark is the one below.
      link: false,
    }),
    // One rule for where a link may lead, also for pasted and typed addresses.
    SafeLink.configure({ openOnClick: false, autolink: true, defaultProtocol: "https", isAllowedUri: (url) => linkTarget(url) !== null }),
    TaskList,
    TaskItem.configure({ nested: true }),
    FileImage.configure({ inline: false, allowBase64: false }),
  ];
}
