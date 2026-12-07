// The editor's document schema, shared by the browser editor and the collaboration spike.
// The server (src/collab) builds and reads documents of exactly this shape.

import type { Extensions } from "@tiptap/core";
import StarterKit from "@tiptap/starter-kit";
import { TaskItem, TaskList } from "@tiptap/extension-list";

/** The fragment name the Yjs binding uses inside the Y.Doc. */
export const FRAGMENT = "default";

export function schemaExtensions(): Extensions {
  return [
    StarterKit.configure({
      // Collaboration brings its own undo manager.
      undoRedo: false,
      underline: false,
      heading: { levels: [1, 2, 3] },
      link: { openOnClick: false, autolink: true, defaultProtocol: "https" },
    }),
    TaskList,
    TaskItem.configure({ nested: true }),
  ];
}
