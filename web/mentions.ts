// The "@" menu of every rich-text editor and of the composer: people and groups first,
// then pages, tables, tickets, channels and files, searched by title on the server.

import { mergeAttributes } from "@tiptap/core";
import Mention from "@tiptap/extension-mention";
import type { SuggestionKeyDownProps, SuggestionProps } from "@tiptap/suggestion";
import { colorIndex, escapeHtml, iconMarkup, initials, positionPopover } from "./ui";
import { clamp, isPerson, mentionEmptyText, mentionRows, menuKey, orderMentions } from "./logic/menus";

import iUsers from "./icons/users.svg";
import iDoc from "./icons/file-text.svg";
import iTable from "./icons/table-2.svg";
import iTicket from "./icons/ticket.svg";
import iChannel from "./icons/hash.svg";
import iFile from "./icons/file.svg";
import iSpace from "./icons/folder.svg";
import iRow from "./icons/rows-3.svg";
import iLock from "./icons/lock.svg";

export interface MentionItem {
  id: string;
  /** user, group, document, datatable, ticket, channel, file, space, row */
  facet: string;
  title: string;
  hint: string;
}

const ICONS: Record<string, string> = {
  group: iUsers,
  document: iDoc,
  datatable: iTable,
  ticket: iTicket,
  channel: iChannel,
  file: iFile,
  space: iSpace,
  row: iRow,
};

export { isPerson };

export function refIcon(facet: string): string {
  return ICONS[facet] ?? iDoc;
}

let lastQuery = 0;
export async function searchMentions(query: string): Promise<MentionItem[]> {
  const mine = ++lastQuery;
  try {
    const res = await fetch("/ui/mention?q=" + encodeURIComponent(query), { credentials: "same-origin", headers: { Accept: "application/json" } });
    if (!res.ok || mine !== lastQuery) return [];
    return orderMentions((await res.json()) as MentionItem[]);
  } catch {
    return [];
  }
}

export function mentionMenu() {
  let el: HTMLElement | null = null;
  let props: SuggestionProps<MentionItem> | null = null;
  let active = 0;

  const render = () => {
    if (!el || !props) return;
    const items = props.items;
    if (!items.length) {
      el.innerHTML = `<div class="slash-menu__empty">${mentionEmptyText(props.query)}</div>`;
    } else {
      let html = "";
      for (const row of mentionRows(items)) {
        if ("heading" in row) {
          html += `<div class="menu-label">${row.heading}</div>`;
          continue;
        }
        const { item: it, index: i } = row;
        const lead =
          it.facet === "user"
            ? `<span class="avatar avatar--sm" data-color="${colorIndex(it.id)}" aria-hidden="true">${escapeHtml(initials(it.title))}</span>`
            : `<span class="slash-item__icon">${iconMarkup(refIcon(it.facet))}</span>`;
        html += `<button type="button" class="slash-item mention-item${i === active ? " is-active" : ""}" role="option"
            aria-selected="${i === active}" data-index="${i}">
            ${lead}<span class="slash-item__name">${escapeHtml(it.title || "Untitled")}</span>
            <span class="slash-item__hint">${escapeHtml(it.hint)}</span></button>`;
      }
      el.innerHTML = html;
    }
    el.querySelector(".is-active")?.scrollIntoView({ block: "nearest" });
    const rect = props.clientRect?.();
    if (rect) positionPopover({ getBoundingClientRect: () => rect } as unknown as HTMLElement, el);
  };
  const choose = (i: number) => {
    const item = props?.items[i];
    if (item && props) props.command(item);
  };
  const close = () => {
    el?.remove();
    el = null;
  };

  return {
    onStart(p: SuggestionProps<MentionItem>) {
      props = p;
      active = 0;
      el = document.createElement("div");
      el.className = "popover slash-menu mention-menu";
      el.setAttribute("role", "listbox");
      el.setAttribute("aria-label", "Mention a person or link a page");
      el.addEventListener("mousedown", (ev) => ev.preventDefault());
      el.addEventListener("click", (ev) => {
        const b = (ev.target as HTMLElement).closest<HTMLElement>(".slash-item");
        if (b) choose(Number(b.dataset.index));
      });
      document.body.appendChild(el);
      render();
    },
    onUpdate(p: SuggestionProps<MentionItem>) {
      props = p;
      active = clamp(active, p.items.length);
      if (!el) return;
      render();
    },
    onKeyDown({ event }: SuggestionKeyDownProps): boolean {
      if (!el) return false;
      const action = menuKey(event.key, active, props?.items.length ?? 0);
      if (action.do === "move") {
        active = action.active;
        render();
      } else if (action.do === "choose") choose(action.index);
      else if (action.do === "close") close();
      return action.do !== "pass";
    },
    onExit() {
      close();
      props = null;
    },
  };
}

/** The mention node with its "@" menu. People show as "@name", other objects as a chip. */
export const Mentions = Mention.extend({
  addAttributes() {
    return {
      ...this.parent?.(),
      facet: {
        default: null,
        parseHTML: (el: HTMLElement) => el.getAttribute("data-facet"),
        renderHTML: (attrs: Record<string, unknown>) => (attrs.facet ? { "data-facet": attrs.facet } : {}),
      },
    };
  },
}).configure({
  deleteTriggerWithBackspace: true,
  renderText: ({ node }) => (isPerson(node.attrs.facet) || !node.attrs.facet ? "@" : "") + (node.attrs.label ?? ""),
  renderHTML: ({ options, node }) => {
    const facet: string | null = node.attrs.facet;
    const label: string = node.attrs.label ?? "";
    if (!facet || isPerson(facet)) {
      return ["span", mergeAttributes({ class: "mention" }, options.HTMLAttributes), "@" + label];
    }
    const icon = document.createElement("span");
    icon.innerHTML = iconMarkup(label ? refIcon(facet) : iLock, "icon icon--sm");
    const text = document.createElement("span");
    text.textContent = label || "No access";
    const chip = document.createElement("span");
    chip.className = "ref-chip" + (label ? "" : " ref-chip--none");
    for (const [k, v] of Object.entries(options.HTMLAttributes)) chip.setAttribute(k, String(v));
    chip.append(icon.firstElementChild!, text);
    return chip;
  },
  suggestion: {
    char: "@",
    allowSpaces: false,
    items: ({ query }) => searchMentions(query),
    command: ({ editor, range, props }) => {
      const item = props as unknown as MentionItem;
      editor
        .chain()
        .focus()
        .insertContentAt(range, [
          { type: "mention", attrs: { id: item.id, label: item.title, facet: item.facet } },
          { type: "text", text: " " },
        ])
        .run();
    },
    render: mentionMenu,
  },
});
