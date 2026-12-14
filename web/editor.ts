// The collaborative rich-text editor island: Tiptap bound to a Y.Doc (fragment "default")
// that y-websocket keeps in sync with the server room /ws/rt/{object}/{column}.
// Carets and presence come from the awareness state; a slash menu inserts blocks and a
// bubble menu formats the selection. Read-only users get the live document without menus.

import { Editor, type Range } from "@tiptap/core";
import Collaboration from "@tiptap/extension-collaboration";
import CollaborationCaret from "@tiptap/extension-collaboration-caret";
import BubbleMenu from "@tiptap/extension-bubble-menu";
import { Placeholder } from "@tiptap/extensions";
import { Extension } from "@tiptap/core";
import Suggestion, { type SuggestionKeyDownProps, type SuggestionProps } from "@tiptap/suggestion";
import { NodeSelection, PluginKey } from "@tiptap/pm/state";
import * as Y from "yjs";
import { WebsocketProvider } from "y-websocket";
import { navigate, refreshPage, type Island } from "./app";
import { reconnects, rightsChanged } from "./logic/access";
import { FRAGMENT, schemaExtensions } from "./editor-schema";
import { DocMention, EmbeddedView, openEmbedPicker } from "./docrefs";
import { colorIndex, escapeHtml, iconMarkup, initials, positionPopover, toast, toastError } from "./ui";
import { pickFiles, refreshAttachments, uploadFile } from "./files";
import { clamp, filterBlocks, menuKey } from "./logic/menus";
import { nodeControls, showBubble, type SelectionFacts } from "./logic/bubble";
import { typedLink } from "./logic/links";

const LINK_HINT = "A link starts with http://, https:// or mailto:, or is a path in this workspace";

import iText from "./icons/pilcrow.svg";
import iH1 from "./icons/heading-1.svg";
import iH2 from "./icons/heading-2.svg";
import iH3 from "./icons/heading-3.svg";
import iList from "./icons/list.svg";
import iOrdered from "./icons/list-ordered.svg";
import iTodo from "./icons/list-todo.svg";
import iQuote from "./icons/quote.svg";
import iCode from "./icons/square-code.svg";
import iRule from "./icons/minus.svg";
import iImage from "./icons/image.svg";
import iEmbed from "./icons/layout-grid.svg";
import iBold from "./icons/bold.svg";
import iItalic from "./icons/italic.svg";
import iStrike from "./icons/strikethrough.svg";
import iInlineCode from "./icons/code.svg";
import iLink from "./icons/link.svg";
import iChevron from "./icons/chevron-down.svg";
import iCheck from "./icons/check.svg";
import iX from "./icons/x.svg";
import iOpenSource from "./icons/arrow-up-right.svg";
import iTrash from "./icons/trash-2.svg";

/** Close codes from the server that require a fresh document. */
const RELOAD_CODES = [4001, 4002];
/** The server refused a change that would make the text larger than it may be. */
const CLOSE_TOO_LARGE = 4413;

// ---------------------------------------------------------------------------
// Block types: the slash menu and "turn into"
// ---------------------------------------------------------------------------

interface Block {
  id: string;
  name: string;
  hint: string;
  icon: string;
  keywords: string;
  run: (e: Editor, range?: Range) => void;
  active?: (e: Editor) => boolean;
}

const chain = (e: Editor, range?: Range) => (range ? e.chain().focus().deleteRange(range) : e.chain().focus());

const BLOCKS: Block[] = [
  { id: "text", name: "Text", hint: "", icon: iText, keywords: "paragraph plain", run: (e, r) => chain(e, r).setParagraph().run(), active: (e) => e.isActive("paragraph") && !e.isActive("bulletList") && !e.isActive("orderedList") && !e.isActive("taskList") && !e.isActive("blockquote") },
  { id: "h1", name: "Heading 1", hint: "#", icon: iH1, keywords: "title big", run: (e, r) => chain(e, r).setHeading({ level: 1 }).run(), active: (e) => e.isActive("heading", { level: 1 }) },
  { id: "h2", name: "Heading 2", hint: "##", icon: iH2, keywords: "subtitle", run: (e, r) => chain(e, r).setHeading({ level: 2 }).run(), active: (e) => e.isActive("heading", { level: 2 }) },
  { id: "h3", name: "Heading 3", hint: "###", icon: iH3, keywords: "small", run: (e, r) => chain(e, r).setHeading({ level: 3 }).run(), active: (e) => e.isActive("heading", { level: 3 }) },
  { id: "bullet", name: "Bulleted list", hint: "-", icon: iList, keywords: "unordered ul", run: (e, r) => chain(e, r).toggleBulletList().run(), active: (e) => e.isActive("bulletList") },
  { id: "ordered", name: "Numbered list", hint: "1.", icon: iOrdered, keywords: "ordered ol", run: (e, r) => chain(e, r).toggleOrderedList().run(), active: (e) => e.isActive("orderedList") },
  { id: "task", name: "To-do list", hint: "[]", icon: iTodo, keywords: "task checkbox check", run: (e, r) => chain(e, r).toggleTaskList().run(), active: (e) => e.isActive("taskList") },
  { id: "quote", name: "Quote", hint: ">", icon: iQuote, keywords: "blockquote citation", run: (e, r) => chain(e, r).toggleBlockquote().run(), active: (e) => e.isActive("blockquote") },
  { id: "code", name: "Code block", hint: "```", icon: iCode, keywords: "pre snippet", run: (e, r) => chain(e, r).toggleCodeBlock().run(), active: (e) => e.isActive("codeBlock") },
  { id: "rule", name: "Divider", hint: "---", icon: iRule, keywords: "horizontal rule line separator", run: (e, r) => chain(e, r).setHorizontalRule().run() },
  {
    id: "image",
    name: "Image",
    hint: "",
    icon: iImage,
    keywords: "picture photo upload file",
    run: (e, r) => {
      chain(e, r).run();
      void pickFiles(IMAGE_TYPES).then((files) => {
        if (files.length && !e.isDestroyed) void insertFiles(e, files);
      });
    },
  },
  {
    id: "embed",
    name: "Embedded view",
    hint: "",
    icon: iEmbed,
    keywords: "view table board chart calendar dashboard grid tickets",
    run: (e, r) => openEmbedPicker(e, r),
  },
];

/** Uploads files into the object this editor edits. Images are placed in the text (at
 *  `pos`, or at the selection); other files are attached to the object. */
export async function insertFiles(e: Editor, files: File[], pos?: number) {
  const container = (e.options.element as HTMLElement | null)?.closest<HTMLElement>("[data-editor]")?.dataset.object;
  if (!container || !e.isEditable) return;
  let at = pos;
  let attached = 0;
  for (const f of files) {
    try {
      const up = await uploadFile(container, f);
      if (e.isDestroyed) return;
      if (!up.image) {
        attached++;
        continue;
      }
      const node = { type: "image", attrs: { src: up.url, alt: up.name } };
      if (at === undefined) e.chain().focus().insertContent(node).run();
      else {
        const before = e.state.doc.content.size;
        e.chain().insertContentAt(Math.min(at, before), node).run();
        at = Math.min(at, before) + (e.state.doc.content.size - before);
      }
    } catch (err) {
      toastError(err);
    }
  }
  if (attached) toast(attached === 1 ? "File attached" : `${attached} files attached`, { kind: "success" });
  refreshAttachments(container);
}

const IMAGE_TYPES = "image/png,image/jpeg,image/gif,image/webp";

// ---------------------------------------------------------------------------
// Slash menu
// ---------------------------------------------------------------------------

function slashMenu() {
  let el: HTMLElement | null = null;
  let props: SuggestionProps<Block> | null = null;
  let active = 0;

  const render = () => {
    if (!el || !props) return;
    const items = props.items;
    if (!items.length) {
      el.innerHTML = `<div class="slash-menu__empty">No matching blocks</div>`;
    } else {
      el.innerHTML =
        `<div class="menu-label">Blocks</div>` +
        items
          .map(
            (b, i) => `<button type="button" class="slash-item${i === active ? " is-active" : ""}" role="option"
              aria-selected="${i === active}" data-index="${i}">
              <span class="slash-item__icon">${iconMarkup(b.icon)}</span>
              <span class="slash-item__name">${escapeHtml(b.name)}</span>
              ${b.hint ? `<kbd class="slash-item__hint">${escapeHtml(b.hint)}</kbd>` : ""}
            </button>`,
          )
          .join("");
    }
    el.querySelector(".is-active")?.scrollIntoView({ block: "nearest" });
    place();
  };
  const place = () => {
    const rect = props?.clientRect?.();
    if (!el || !rect) return;
    const anchor = { getBoundingClientRect: () => rect } as unknown as HTMLElement;
    positionPopover(anchor, el);
  };
  const choose = (i: number) => {
    const item = props?.items[i];
    if (item && props) props.command(item);
  };

  return {
    onStart(p: SuggestionProps<Block>) {
      props = p;
      active = 0;
      el = document.createElement("div");
      el.className = "popover slash-menu";
      el.setAttribute("role", "listbox");
      el.setAttribute("aria-label", "Insert a block");
      el.addEventListener("mousedown", (ev) => ev.preventDefault());
      el.addEventListener("click", (ev) => {
        const b = (ev.target as HTMLElement).closest<HTMLElement>(".slash-item");
        if (b) choose(Number(b.dataset.index));
      });
      // A pointer that actually moves selects the item under it (not one resting there).
      let last = "";
      el.addEventListener("mousemove", (ev) => {
        const pos = `${ev.clientX},${ev.clientY}`;
        const moved = last !== "" && last !== pos;
        last = pos;
        const b = (ev.target as HTMLElement).closest<HTMLElement>(".slash-item");
        if (!moved || !b || !el) return;
        active = Number(b.dataset.index);
        for (const it of el.querySelectorAll<HTMLElement>(".slash-item")) {
          const on = it === b;
          it.classList.toggle("is-active", on);
          it.setAttribute("aria-selected", String(on));
        }
      });
      document.body.appendChild(el);
      render();
    },
    onUpdate(p: SuggestionProps<Block>) {
      props = p;
      active = clamp(active, p.items.length);
      render();
    },
    onKeyDown({ event }: SuggestionKeyDownProps): boolean {
      const action = menuKey(event.key, active, props?.items.length ?? 0);
      if (action.do === "move") {
        active = action.active;
        render();
      } else if (action.do === "choose") choose(action.index);
      else if (action.do === "close") {
        el?.remove();
        el = null;
      }
      return action.do !== "pass";
    },
    onExit() {
      el?.remove();
      el = null;
      props = null;
    },
  };
}

const SlashCommands = Extension.create({
  name: "slashCommands",
  addProseMirrorPlugins() {
    return [
      Suggestion<Block, Block>({
        editor: this.editor,
        pluginKey: new PluginKey("slashCommands"),
        char: "/",
        allowedPrefixes: [" "],
        items: ({ query }) => filterBlocks(BLOCKS, query),
        command: ({ editor, range, props }) => props.run(editor, range),
        allow: ({ state, range }) => {
          // Not inside code blocks.
          const $from = state.doc.resolve(range.from);
          return $from.parent.type.name !== "codeBlock";
        },
        render: slashMenu,
      }),
    ];
  },
});

// ---------------------------------------------------------------------------
// Bubble menu
// ---------------------------------------------------------------------------

function bubbleElement(): HTMLElement {
  const el = document.createElement("div");
  el.className = "bubble-menu";
  el.setAttribute("role", "toolbar");
  el.setAttribute("aria-label", "Format");
  el.innerHTML = `
    <div class="bubble-menu__main">
      <button type="button" class="bubble-btn bubble-btn--turn" data-turn aria-haspopup="listbox" aria-label="Turn into">
        <span data-turn-label>Text</span>${iconMarkup(iChevron, "icon icon--sm")}
      </button>
      <span class="bubble-sep"></span>
      <button type="button" class="bubble-btn" data-mark="bold" aria-label="Bold" title="Bold">${iconMarkup(iBold)}</button>
      <button type="button" class="bubble-btn" data-mark="italic" aria-label="Italic" title="Italic">${iconMarkup(iItalic)}</button>
      <button type="button" class="bubble-btn" data-mark="strike" aria-label="Strikethrough" title="Strikethrough">${iconMarkup(iStrike)}</button>
      <button type="button" class="bubble-btn" data-mark="code" aria-label="Inline code" title="Inline code">${iconMarkup(iInlineCode)}</button>
      <button type="button" class="bubble-btn" data-mark="link" aria-label="Link" title="Link">${iconMarkup(iLink)}</button>
    </div>
    <form class="bubble-menu__link" hidden>
      <input class="bubble-input" type="text" inputmode="url" autocomplete="off" spellcheck="false" placeholder="Paste or type a link" aria-label="Link address">
      <button type="submit" class="bubble-btn" aria-label="Apply link">${iconMarkup(iCheck)}</button>
      <button type="button" class="bubble-btn" data-unlink aria-label="Remove link">${iconMarkup(iX)}</button>
    </form>
    <div class="bubble-menu__turn" role="listbox" aria-label="Turn into" hidden></div>`;
  return el;
}

function wireBubble(el: HTMLElement, editor: Editor) {
  const main = el.querySelector<HTMLElement>(".bubble-menu__main")!;
  const linkForm = el.querySelector<HTMLFormElement>(".bubble-menu__link")!;
  const linkInput = linkForm.querySelector<HTMLInputElement>("input")!;
  const turn = el.querySelector<HTMLElement>(".bubble-menu__turn")!;
  const turnBlocks = BLOCKS.filter((b) => b.id !== "rule" && b.id !== "embed");

  const sync = () => {
    for (const b of el.querySelectorAll<HTMLElement>("[data-mark]")) {
      b.classList.toggle("is-active", editor.isActive(b.dataset.mark!));
      b.setAttribute("aria-pressed", String(editor.isActive(b.dataset.mark!)));
    }
    const current = [...turnBlocks].reverse().find((b) => b.active?.(editor)) ?? turnBlocks[0];
    el.querySelector("[data-turn-label]")!.textContent = current.name;
  };
  const clearLinkError = () => {
    linkInput.removeAttribute("aria-invalid");
    linkInput.removeAttribute("title");
  };
  const reset = () => {
    clearLinkError();
    main.hidden = false;
    linkForm.hidden = true;
    turn.hidden = true;
  };
  editor.on("selectionUpdate", () => {
    reset();
    sync();
  });
  editor.on("transaction", sync);

  el.addEventListener("mousedown", (ev) => {
    if (!(ev.target as HTMLElement).closest("input")) ev.preventDefault();
  });
  el.addEventListener("click", (ev) => {
    const t = ev.target as HTMLElement;
    const mark = t.closest<HTMLElement>("[data-mark]")?.dataset.mark;
    if (mark === "link") {
      main.hidden = true;
      linkForm.hidden = false;
      linkInput.value = editor.getAttributes("link").href ?? "";
      clearLinkError();
      linkInput.focus();
      return;
    }
    if (mark) {
      const c = editor.chain().focus();
      if (mark === "bold") c.toggleBold().run();
      if (mark === "italic") c.toggleItalic().run();
      if (mark === "strike") c.toggleStrike().run();
      if (mark === "code") c.toggleCode().run();
      return;
    }
    if (t.closest("[data-turn]")) {
      turn.hidden = !turn.hidden;
      turn.innerHTML = turnBlocks
        .map(
          (b) => `<button type="button" class="slash-item${b.active?.(editor) ? " is-selected" : ""}" role="option" data-block="${b.id}">
            <span class="slash-item__icon">${iconMarkup(b.icon)}</span><span class="slash-item__name">${escapeHtml(b.name)}</span></button>`,
        )
        .join("");
      return;
    }
    const block = t.closest<HTMLElement>("[data-block]");
    if (block) {
      BLOCKS.find((b) => b.id === block.dataset.block)?.run(editor);
      reset();
      return;
    }
    if (t.closest("[data-unlink]")) {
      editor.chain().focus().extendMarkRange("link").unsetLink().run();
      reset();
    }
  });
  linkForm.addEventListener("submit", (ev) => {
    ev.preventDefault();
    const text = linkInput.value.trim();
    if (!text) editor.chain().focus().extendMarkRange("link").unsetLink().run();
    else {
      // Only http, https, mailto and paths inside the workspace are links.
      const href = typedLink(text);
      if (!href) {
        linkInput.setAttribute("aria-invalid", "true");
        linkInput.title = LINK_HINT;
        return;
      }
      editor.chain().focus().extendMarkRange("link").setLink({ href }).run();
    }
    reset();
  });
  linkInput.addEventListener("input", clearLinkError);
  linkForm.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape") {
      ev.preventDefault();
      reset();
      editor.commands.focus();
    }
  });
  sync();
}

// ---------------------------------------------------------------------------
// The selection, and the controls of a selected block
// ---------------------------------------------------------------------------

/** What the toolbars need to know about the selection. */
function selectionFacts(e: Editor): SelectionFacts {
  const sel = e.state.selection;
  return {
    editable: e.isEditable,
    from: sel.from,
    to: sel.to,
    text: e.state.doc.textBetween(sel.from, sel.to, ""),
    node: sel instanceof NodeSelection ? sel.node.type.name : null,
    inCode: e.isActive("codeBlock"),
  };
}

/** How far the controls reach down into the block from its top edge, in pixels. */
const NODE_MENU_INSET = 40;
/** The height of an embedded view's head, in pixels. */
const EMBED_HEAD = 38;

/** A second bubble menu: the controls of a selected image or embedded view. */
const NodeMenu = BubbleMenu.extend({ name: "nodeMenu" });

function nodeMenuElement(): HTMLElement {
  const el = document.createElement("div");
  el.className = "node-menu";
  el.setAttribute("role", "toolbar");
  el.setAttribute("aria-label", "Selected block");
  el.innerHTML = `
    <a class="bubble-btn bubble-btn--text" data-node-open href="#">${iconMarkup(iOpenSource, "icon icon--sm")}<span data-node-open-label>Open</span></a>
    <span class="bubble-sep"></span>
    <button type="button" class="bubble-btn bubble-btn--text" data-node-remove>${iconMarkup(iTrash, "icon icon--sm")}<span>Remove</span></button>`;
  return el;
}

function wireNodeMenu(el: HTMLElement, editor: Editor) {
  const open = el.querySelector<HTMLAnchorElement>("[data-node-open]")!;
  const label = el.querySelector<HTMLElement>("[data-node-open-label]")!;
  const remove = el.querySelector<HTMLElement>("[data-node-remove]")!;
  const sync = () => {
    const sel = editor.state.selection;
    if (!(sel instanceof NodeSelection)) return;
    const controls = nodeControls(selectionFacts(editor));
    remove.hidden = !controls.includes("remove");
    if (sel.node.type.name === "image") {
      // The file itself, in a tab of its own.
      label.textContent = "Open";
      open.href = String(sel.node.attrs.src ?? "#");
      open.target = "_blank";
      open.rel = "noopener";
    } else {
      // Where the embedded view lives; known once the view has loaded.
      label.textContent = "Open source";
      const dom = editor.view.nodeDOM(sel.from) as HTMLElement | null;
      open.href = dom?.dataset?.url || "#";
      open.removeAttribute("target");
      open.removeAttribute("rel");
    }
  };
  editor.on("selectionUpdate", sync);
  editor.on("transaction", sync);
  // The selection stays where it is while the controls are used with the pointer.
  el.addEventListener("mousedown", (ev) => ev.preventDefault());
  el.addEventListener("click", (ev) => {
    const t = ev.target as HTMLElement;
    if (t.closest("[data-node-remove]")) {
      ev.preventDefault();
      if (editor.state.selection instanceof NodeSelection) editor.chain().focus().deleteSelection().run();
      return;
    }
    const link = t.closest<HTMLAnchorElement>("[data-node-open]");
    if (!link) return;
    const href = link.getAttribute("href") || "#";
    if (href === "#") ev.preventDefault();
    else if (!link.target && !(ev.ctrlKey || ev.metaKey || ev.shiftKey)) {
      ev.preventDefault();
      navigate(href);
    }
  });
  sync();
}

// ---------------------------------------------------------------------------
// Presence and identity
// ---------------------------------------------------------------------------

function me() {
  const id = document.body.dataset.user || "anonymous";
  const name = document.body.dataset.userName || "Someone";
  const idx = colorIndex(id);
  const color = getComputedStyle(document.documentElement).getPropertyValue(`--person-${idx}`).trim() || "#2563eb";
  return { id, name, color, idx };
}

function renderPresence(provider: WebsocketProvider) {
  const host = document.getElementById("presence");
  if (!host) return;
  const self = provider.awareness.clientID;
  const seen = new Map<string, { name: string; idx: number }>();
  provider.awareness.getStates().forEach((state, client) => {
    const u = state.person as { id?: string; name?: string } | undefined;
    if (!u?.id || client === self || u.id === document.body.dataset.user) return;
    seen.set(u.id, { name: u.name || "Someone", idx: colorIndex(u.id) });
  });
  const people = [...seen.values()];
  const shown = people.slice(0, 4);
  host.innerHTML =
    shown
      .map(
        (p) => `<span class="avatar avatar--sm" data-color="${p.idx}" title="${escapeHtml(p.name)}" aria-label="${escapeHtml(p.name)} is here">${escapeHtml(initials(p.name))}</span>`,
      )
      .join("") + (people.length > 4 ? `<span class="avatar avatar--sm avatar--more">+${people.length - 4}</span>` : "");
  host.setAttribute("aria-label", people.length ? `${people.length} other ${people.length === 1 ? "person" : "people"} here` : "Nobody else here");
}

// ---------------------------------------------------------------------------
// Mounting
// ---------------------------------------------------------------------------

export function mountEditor(host: HTMLElement): Island {
  const object = host.dataset.object!;
  const column = host.dataset.column!;
  let editable = host.dataset.editable === "true";
  const isMain = !!host.closest("#page") && !host.closest(".panel") && !host.closest(".rich-field");
  const isPrimaryOnPage = !!host.closest("#page") && !host.closest(".panel");

  let editor: Editor | null = null;
  let provider: WebsocketProvider | null = null;
  let ydoc: Y.Doc | null = null;
  let destroyed = false;
  let everSynced = false;
  let failures = 0;
  let savedTimer: number | undefined;
  const fallback = host.querySelector<HTMLElement>(".editor-fallback");
  const indicator = host.querySelector<HTMLElement>("[data-sync]");

  const setStatus = (kind: "saving" | "saved" | "offline" | "error" | "readonly" | "idle", text = "") => {
    if (!indicator) return;
    indicator.hidden = kind === "idle";
    indicator.dataset.state = kind;
    indicator.textContent = text;
  };

  const mount = () => {
    ydoc = new Y.Doc();
    const wsBase = `${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/ws/rt`;
    provider = new WebsocketProvider(wsBase, `${object}/${column}`, ydoc, {
      disableBc: true,
      maxBackoffTime: 5000,
      shouldReconnect: (ev) => reconnects(ev.code),
    });
    const user = me();
    // The caret extension owns the "user" field; presence uses its own.
    provider.awareness.setLocalStateField("person", { id: user.id, name: user.name });

    const mountPoint = document.createElement("div");
    mountPoint.className = "editor";
    host.insertBefore(mountPoint, indicator);

    const bubble = editable ? bubbleElement() : null;
    const nodeMenu = editable ? nodeMenuElement() : null;
    editor = new Editor({
      element: mountPoint,
      editable,
      extensions: [
        ...schemaExtensions(),
        DocMention,
        EmbeddedView,
        Collaboration.configure({ document: ydoc, field: FRAGMENT }),
        CollaborationCaret.configure({
          provider,
          user: { name: user.name, color: user.color },
          render: (u: { name: string; color: string }) => {
            const caret = document.createElement("span");
            caret.className = "collab-caret";
            caret.style.setProperty("--caret", u.color);
            const label = document.createElement("span");
            label.className = "collab-caret__label";
            label.textContent = u.name;
            caret.appendChild(label);
            return caret;
          },
        }),
        Placeholder.configure({
          placeholder: host.dataset.placeholder || "",
          showOnlyWhenEditable: true,
        }),
        ...(editable && bubble
          ? [
              SlashCommands,
              BubbleMenu.configure({
                element: bubble,
                shouldShow: ({ editor: e }) => showBubble(selectionFacts(e)),
              }),
              // A selected image or embedded view has controls of its own instead.
              NodeMenu.configure({
                pluginKey: "nodeMenu",
                element: nodeMenu!,
                shouldShow: ({ editor: e }) => nodeControls(selectionFacts(e)).length > 0,
                // In the block's own top right corner, so that no text around it is covered.
                options: {
                  placement: "top-end",
                  // An embedded view keeps its head (with its own "Open") free: below it.
                  offset: () => ({
                    mainAxis: -(NODE_MENU_INSET + (selectionFacts(editor!).node === "embeddedView" ? EMBED_HEAD : 0)),
                    crossAxis: -4,
                  }),
                  flip: false,
                },
                // Measured on the whole block (not on a part of what it shows).
                getReferencedVirtualElement: () => {
                  const sel = editor?.state.selection;
                  const dom = sel instanceof NodeSelection ? editor!.view.nodeDOM(sel.from) : null;
                  return dom instanceof HTMLElement ? { getBoundingClientRect: () => dom.getBoundingClientRect() } : null;
                },
              }),
            ]
          : []),
      ],
      editorProps: {
        attributes: {
          class: "prose",
          "aria-label": host.closest(".rich-field")?.querySelector(".rich-field__label")?.textContent?.trim() || "Document",
          role: "textbox",
          "aria-multiline": "true",
        },
        // Files pasted or dropped into the text are uploaded to the object being edited.
        handlePaste: (view, ev) => {
          const files = [...(ev.clipboardData?.files ?? [])];
          if (!files.length || !view.editable || !editor) return false;
          ev.preventDefault();
          void insertFiles(editor, files);
          return true;
        },
        handleDrop: (view, ev, _slice, moved) => {
          const files = [...((ev as DragEvent).dataTransfer?.files ?? [])];
          if (moved || !files.length || !view.editable || !editor) return false;
          ev.preventDefault();
          const at = view.posAtCoords({ left: (ev as DragEvent).clientX, top: (ev as DragEvent).clientY })?.pos;
          void insertFiles(editor, files, at);
          return true;
        },
      },
    });
    if (bubble) wireBubble(bubble, editor);
    if (nodeMenu) wireNodeMenu(nodeMenu, editor);

    provider.on("sync", (synced: boolean) => {
      if (!synced) return;
      everSynced = true;
      failures = 0;
      if (fallback) fallback.hidden = true;
      host.classList.add("is-ready");
      setStatus(editable ? "idle" : "readonly", editable ? "" : "View only");
    });
    provider.on("status", ({ status }: { status: string }) => {
      if (status === "connected") {
        if (everSynced) setStatus(editable ? "idle" : "readonly", editable ? "" : "View only");
      } else if (status === "disconnected") {
        failures++;
        if (!everSynced && failures >= 3) setStatus("error", "Could not open this text. Retrying…");
        else setStatus("offline", "Offline, reconnecting…");
      }
    });
    provider.on("connection-close", (ev: CloseEvent | null) => {
      if (ev && rightsChanged(ev.code) && !destroyed) {
        // What this reader may do here changed: the page says what holds now. A text
        // outside the page (in the side panel) is shown read-only until it is opened again.
        if (host.closest("#page")) refreshPage();
        else if (editable) {
          editable = false;
          host.dataset.editable = "false";
          teardown();
          mount();
        } else {
          teardown();
          mount();
        }
        return;
      }
      if (ev && ev.code === CLOSE_TOO_LARGE && !destroyed) {
        // The last change is not kept: start over from what the server has.
        toastError("This text has reached its largest size. Your last change was not saved.");
        setStatus("error", "Too large. Reloading…");
        setTimeout(() => {
          if (destroyed) return;
          teardown();
          mount();
        }, 300);
        return;
      }
      if (ev && RELOAD_CODES.includes(ev.code) && !destroyed) {
        // The server dropped changes it could not save: start over from its state.
        setStatus("error", "Your access changed. Reloading…");
        setTimeout(() => {
          if (destroyed) return;
          teardown();
          mount();
        }, 300);
      }
    });
    if (isMain || isPrimaryOnPage) {
      provider.awareness.on("change", () => provider && renderPresence(provider));
    }
    ydoc.on("update", (_u: Uint8Array, origin: unknown) => {
      // Local edits (origin is the y-prosemirror binding, not the provider).
      if (origin === provider || !editable) return;
      setStatus("saving", "Saving…");
      clearTimeout(savedTimer);
      savedTimer = window.setTimeout(() => {
        if (provider?.wsconnected) setStatus("saved", "Saved");
        setTimeout(() => {
          if (indicator?.dataset.state === "saved") setStatus("idle");
        }, 2000);
      }, 2600);
    });
  };

  const teardown = () => {
    clearTimeout(savedTimer);
    editor?.destroy();
    editor = null;
    provider?.awareness.setLocalState(null);
    provider?.destroy();
    provider = null;
    ydoc?.destroy();
    ydoc = null;
    host.querySelector(".editor")?.remove();
    document.querySelectorAll(".slash-menu").forEach((m) => m.remove());
  };

  mount();
  return {
    el: host,
    destroy() {
      destroyed = true;
      teardown();
      const presence = document.getElementById("presence");
      if (presence && (isMain || isPrimaryOnPage)) presence.innerHTML = "";
    },
  };
}
