// The composer: a small rich-text editor without collaboration, for messages, comments and
// thread replies. Its document uses exactly the node types the server accepts in a message.
// Enter sends, Shift+Enter breaks the line, Escape cancels an edit, and the up arrow in an
// empty composer asks to edit the caller's last message.

import { Editor, Extension, type JSONContent } from "@tiptap/core";
import StarterKit from "@tiptap/starter-kit";
import { Placeholder } from "@tiptap/extensions";
import { Mentions } from "./mentions";
import { linkTarget } from "./logic/links";

export interface ComposerOptions {
  placeholder: string;
  /** Sends the document. Resolves true when it was accepted (the composer is then cleared). */
  submit: (doc: JSONContent) => Promise<boolean>;
  /** Up arrow in an empty composer. */
  editLast?: () => void;
  /** Escape. */
  cancel?: () => void;
  /** Called whenever the content changes; `empty` is true for whitespace only. */
  changed?: (empty: boolean) => void;
  /** Files pasted or dropped into the editor. */
  files?: (files: File[]) => void;
  content?: JSONContent;
}

export interface Composer {
  editor: Editor;
  isEmpty(): boolean;
  send(): Promise<void>;
  focus(): void;
  clear(): void;
  destroy(): void;
}

function blank(editor: Editor): boolean {
  let has = false;
  editor.state.doc.descendants((n) => {
    if (n.type.name === "mention" || (n.isText && (n.text ?? "").trim() !== "")) has = true;
    return !has;
  });
  return !has;
}

export function mountComposer(host: HTMLElement, opts: ComposerOptions): Composer {
  let sending = false;

  const send = async () => {
    if (sending || (blank(editor) && !host.closest("[data-composer]")?.querySelector("[data-attachment]"))) return;
    sending = true;
    host.classList.add("is-sending");
    try {
      if (await opts.submit(editor.getJSON())) editor.commands.clearContent(true);
    } finally {
      sending = false;
      host.classList.remove("is-sending");
    }
  };

  // After the "@" menu (priority 101), so that Enter picks a suggestion first, and before
  // the editor's own keys (same priority, listed earlier), so that Enter sends.
  const Keys = Extension.create({
    name: "composerKeys",
    priority: 100,
    addKeyboardShortcuts() {
      return {
        Enter: () => {
          void send();
          return true;
        },
        "Shift-Enter": ({ editor }) =>
          editor.commands.first(({ commands }) => [
            () => commands.newlineInCode(),
            () => commands.splitListItem("listItem"),
            () => commands.setHardBreak(),
          ]),
        Escape: () => {
          if (!opts.cancel) return false;
          opts.cancel();
          return true;
        },
        ArrowUp: ({ editor }) => {
          if (!opts.editLast || !editor.isEmpty) return false;
          opts.editLast();
          return true;
        },
      };
    },
  });

  const editor = new Editor({
    element: host,
    extensions: [
      Keys,
      StarterKit.configure({
        heading: false,
        horizontalRule: false,
        underline: false,
        dropcursor: false,
        gapcursor: false,
        // One rule for where a link may lead, also for pasted and typed addresses.
      link: { openOnClick: false, autolink: true, defaultProtocol: "https", isAllowedUri: (url) => linkTarget(url) !== null },
      }),
      Placeholder.configure({ placeholder: opts.placeholder }),
      Mentions,
    ],
    content: opts.content,
    editorProps: {
      attributes: { class: "prose prose--message", role: "textbox", "aria-multiline": "true", "aria-label": opts.placeholder },
      handlePaste: (_view, ev) => {
        const files = [...(ev.clipboardData?.files ?? [])];
        if (!files.length || !opts.files) return false;
        opts.files(files);
        return true;
      },
      handleDrop: (_view, ev) => {
        const files = [...((ev as DragEvent).dataTransfer?.files ?? [])];
        if (!files.length || !opts.files) return false;
        ev.preventDefault();
        opts.files(files);
        return true;
      },
    },
    onUpdate: () => opts.changed?.(blank(editor)),
  });
  opts.changed?.(blank(editor));

  return {
    editor,
    isEmpty: () => blank(editor),
    send,
    focus: () => editor.commands.focus("end"),
    clear: () => editor.commands.clearContent(true),
    destroy: () => editor.destroy(),
  };
}
