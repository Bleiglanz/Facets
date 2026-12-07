// Collaboration spike: writes a Yjs document the way the browser binding does and reads a
// document built by the server, both with the editor's real schema.
//
//   node web/spike/run.mjs write <out.bin>   a Tiptap document as a v1 update
//   node web/spike/run.mjs read <in.bin>     prints the ProseMirror JSON of a v1 update,
//                                            after checking it against the schema

import { getSchema } from "@tiptap/core";
import { Node } from "@tiptap/pm/model";
import { prosemirrorJSONToYDoc, yXmlFragmentToProsemirrorJSON } from "@tiptap/y-tiptap";
import * as Y from "yjs";
import { readFileSync, writeFileSync } from "node:fs";
import { FRAGMENT, schemaExtensions } from "../editor-schema";

const schema = getSchema(schemaExtensions());

const sample = {
  type: "doc",
  content: [
    { type: "heading", attrs: { level: 1 }, content: [{ type: "text", text: "Roadmap" }] },
    {
      type: "paragraph",
      content: [
        { type: "text", text: "Plain, " },
        { type: "text", marks: [{ type: "bold" }], text: "bold" },
        { type: "text", text: " and " },
        { type: "text", marks: [{ type: "link", attrs: { href: "https://example.com" } }], text: "a link" },
      ],
    },
    {
      type: "bulletList",
      content: [
        { type: "listItem", content: [{ type: "paragraph", content: [{ type: "text", text: "First item" }] }] },
        { type: "listItem", content: [{ type: "paragraph", content: [{ type: "text", text: "Second item" }] }] },
      ],
    },
    {
      type: "orderedList",
      attrs: { start: 1 },
      content: [{ type: "listItem", content: [{ type: "paragraph", content: [{ type: "text", text: "Numbered" }] }] }],
    },
    {
      type: "taskList",
      content: [
        { type: "taskItem", attrs: { checked: true }, content: [{ type: "paragraph", content: [{ type: "text", text: "Done task" }] }] },
      ],
    },
    { type: "blockquote", content: [{ type: "paragraph", content: [{ type: "text", text: "Quoted" }] }] },
    { type: "codeBlock", content: [{ type: "text", text: "let x = 1;" }] },
    { type: "horizontalRule" },
    { type: "paragraph", content: [{ type: "text", text: "Line one" }, { type: "hardBreak" }, { type: "text", text: "line two" }] },
  ],
};

const [cmd, file] = process.argv.slice(2);
if (cmd === "write") {
  // Validate against the schema first, exactly as the editor would.
  Node.fromJSON(schema, sample).check();
  const ydoc = prosemirrorJSONToYDoc(schema, sample, FRAGMENT);
  writeFileSync(file, Y.encodeStateAsUpdate(ydoc));
} else if (cmd === "read") {
  const ydoc = new Y.Doc();
  Y.applyUpdate(ydoc, readFileSync(file));
  const json = yXmlFragmentToProsemirrorJSON(ydoc.getXmlFragment(FRAGMENT));
  // Throws if the server-built content does not fit the editor's schema.
  Node.fromJSON(schema, json).check();
  process.stdout.write(JSON.stringify(json));
} else {
  console.error("usage: run.mjs write|read <file>");
  process.exit(2);
}
