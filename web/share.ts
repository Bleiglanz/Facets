// Share dialog: the "add a user or group" search; admin pages: dialogs from templates.

import htmx from "htmx.org";
import { $$, closeMenu, openDialogs } from "./ui";

function suggestOf(el: Element) {
  const form = el.closest<HTMLFormElement>("[data-share-add]")!;
  return {
    form,
    input: form.querySelector<HTMLInputElement>("[data-share-search]")!,
    list: form.querySelector<HTMLElement>(".share-suggest")!,
    hidden: form.querySelector<HTMLInputElement>("input[name=principal]")!,
    submit: form.querySelector<HTMLButtonElement>("[data-share-submit]")!,
  };
}

function visible(list: HTMLElement) {
  return $$<HTMLButtonElement>("[data-principal]", list).filter((b) => !b.hidden);
}

function filter(input: HTMLInputElement) {
  const { list } = suggestOf(input);
  const q = input.value.trim().toLowerCase();
  let shown = 0;
  for (const b of $$<HTMLButtonElement>("[data-principal]", list)) {
    b.hidden = !!q && !(b.dataset.name || "").includes(q) && !(b.dataset.label || "").toLowerCase().includes(q);
    if (!b.hidden) shown++;
  }
  list.querySelector<HTMLElement>("[data-share-none]")!.hidden = shown > 0;
  list.hidden = false;
  input.setAttribute("aria-expanded", "true");
}

function hide(input: HTMLInputElement) {
  const { list } = suggestOf(input);
  list.hidden = true;
  input.setAttribute("aria-expanded", "false");
}

function choose(btn: HTMLButtonElement) {
  const s = suggestOf(btn);
  s.hidden.value = btn.dataset.principal!;
  s.input.value = btn.dataset.label || "";
  s.submit.disabled = false;
  hide(s.input);
  s.submit.focus();
}

export function initShare() {
  document.addEventListener("focusin", (ev) => {
    const t = ev.target as HTMLElement;
    if (t.matches?.("[data-share-search]") && !suggestOf(t).hidden.value) filter(t as HTMLInputElement);
  });
  document.addEventListener("input", (ev) => {
    const t = ev.target as HTMLInputElement;
    if (!t.matches?.("[data-share-search]")) return;
    const s = suggestOf(t);
    s.hidden.value = "";
    s.submit.disabled = true;
    filter(t);
  });
  document.addEventListener("keydown", (ev) => {
    const t = ev.target as HTMLElement;
    if (t.matches?.("[data-share-search]")) {
      const input = t as HTMLInputElement;
      const s = suggestOf(input);
      if (ev.key === "ArrowDown") {
        ev.preventDefault();
        if (s.list.hidden) filter(input);
        visible(s.list)[0]?.focus();
      } else if (ev.key === "Enter" && !s.hidden.value) {
        ev.preventDefault();
        const v = visible(s.list);
        if (v.length === 1) choose(v[0]);
      } else if (ev.key === "Escape" && !s.list.hidden) {
        ev.preventDefault();
        hide(input);
      }
    } else if (t.matches?.(".share-suggest [data-principal]")) {
      const s = suggestOf(t);
      const v = visible(s.list);
      const i = v.indexOf(t as HTMLButtonElement);
      if (ev.key === "ArrowDown") {
        ev.preventDefault();
        v[Math.min(v.length - 1, i + 1)]?.focus();
      } else if (ev.key === "ArrowUp") {
        ev.preventDefault();
        if (i <= 0) s.input.focus();
        else v[i - 1].focus();
      } else if (ev.key === "Escape") {
        ev.preventDefault();
        hide(s.input);
        s.input.focus();
      }
    }
  });
  document.addEventListener("click", (ev) => {
    const t = ev.target as HTMLElement;
    const opt = t.closest<HTMLButtonElement>(".share-suggest [data-principal]");
    if (opt) {
      ev.preventDefault();
      choose(opt);
      return;
    }
    for (const form of $$<HTMLElement>("[data-share-add]")) {
      if (!form.contains(t)) hide(form.querySelector<HTMLInputElement>("[data-share-search]")!);
    }

    // Admin: dialogs from <template id="dialog-…">, filled from the trigger's data.
    const trigger = t.closest<HTMLElement>("[data-open-dialog]");
    if (trigger) {
      ev.preventDefault();
      closeMenu();
      const tpl = document.getElementById("dialog-" + trigger.dataset.openDialog) as HTMLTemplateElement | null;
      const root = document.getElementById("dialog-root");
      if (!tpl || !root) return;
      root.replaceChildren(tpl.content.cloneNode(true));
      for (const el of $$<HTMLInputElement>("[data-fill]", root)) el.value = trigger.dataset[el.dataset.fill!] ?? "";
      for (const el of $$<HTMLElement>("[data-fill-text]", root)) el.textContent = trigger.dataset[el.dataset.fillText!] ?? "";
      htmx.process(root);
      openDialogs(root);
    }
  });
  // A successful admin form closes its dialog (the page shows the outcome).
  document.body.addEventListener("htmx:afterRequest", (ev: any) => {
    const elt: HTMLElement = ev.detail.elt;
    if (ev.detail.successful && elt.closest("#dialog-root dialog") && elt.closest("form[hx-target='#admin']")) {
      elt.closest("dialog")!.close();
    }
  });
}
