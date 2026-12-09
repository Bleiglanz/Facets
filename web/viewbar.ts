// The view bar: "Save" when the working state of a view differs from the stored one,
// "Save as view" on the built-in views, adding, renaming and deleting saved views.

import { navigate } from "./app";
import { HttpError, clearFieldError, confirmDialog, escapeHtml, fieldError, iconMarkup, openDialogs, request, toast, toastError, withBusy } from "./ui";
import { changedSinceSaved, saved, track, type Tracked } from "./logic/viewconfig";
import iX from "./icons/x.svg";
import iTable from "./icons/table-2.svg";
import iBoard from "./icons/square-kanban.svg";
import iCalendar from "./icons/calendar-days.svg";
import iChart from "./icons/chart-column.svg";

type State = Tracked;

const states = new WeakMap<HTMLElement, State>();

const RENDERERS: [string, string, string, string][] = [
  ["grid", "Grid", iTable, "Rows and columns, with filters and sorting"],
  ["board", "Board", iBoard, "Cards in columns, grouped by state or a column"],
  ["calendar", "Calendar", iCalendar, "A month, by a date column"],
  ["chart", "Chart", iChart, "Bars, a line, a pie or one number"],
];

function barOf(host: HTMLElement): HTMLElement | null {
  return host.parentElement?.querySelector<HTMLElement>(":scope > [data-viewbar]") ?? null;
}

function saveButton(bar: HTMLElement): HTMLElement | null {
  return bar.querySelector<HTMLElement>("[data-view-save], [data-view-save-as]");
}

/** A dialog asking for the name of a view, and for a new one its renderer. */
function viewDialog(title: string, submit: string, name: string, renderer: string | null): HTMLDialogElement {
  const root = document.getElementById("dialog-root")!;
  root.innerHTML = `
    <dialog class="dialog" data-dialog aria-labelledby="view-dialog-title">
      <form method="dialog" class="dialog__form">
        <div class="dialog__header">
          <h2 class="dialog__title" id="view-dialog-title">${escapeHtml(title)}</h2>
          <button type="button" class="icon-btn" data-close aria-label="Close">${iconMarkup(iX)}</button>
        </div>
        <div class="dialog__body">
          <label class="field"><span class="field__label">Name</span>
            <input class="input" name="name" value="${escapeHtml(name)}" maxlength="80" required autocomplete="off"></label>
          ${
            renderer === null
              ? ""
              : `<fieldset class="field view-kinds"><legend class="field__label">Show as</legend>
              ${RENDERERS.map(
                ([v, l, ic, text]) => `<label class="view-kind"><input type="radio" name="renderer" value="${v}" ${v === renderer ? "checked" : ""}>
                  <span class="view-kind__icon">${iconMarkup(ic)}</span>
                  <span class="view-kind__text"><span class="view-kind__name">${l}</span><span class="view-kind__hint">${text}</span></span></label>`,
              ).join("")}</fieldset>`
          }
          <div class="form-error" role="alert" hidden></div>
        </div>
        <div class="dialog__footer">
          <button type="button" class="btn btn--secondary" data-close>Cancel</button>
          <button type="submit" class="btn btn--primary">${escapeHtml(submit)}</button>
        </div>
      </form>
    </dialog>`;
  openDialogs(root);
  const d = root.querySelector("dialog")!;
  const input = d.querySelector<HTMLInputElement>("input[name=name]")!;
  input.focus();
  input.select();
  return d;
}

function onSubmit(d: HTMLDialogElement, send: (name: string, renderer: string) => Promise<void>) {
  const form = d.querySelector("form")!;
  form.addEventListener("submit", (ev) => {
    ev.preventDefault();
    const input = d.querySelector<HTMLInputElement>("input[name=name]")!;
    const error = d.querySelector<HTMLElement>(".form-error")!;
    const renderer = d.querySelector<HTMLInputElement>("input[name=renderer]:checked")?.value ?? "";
    clearFieldError(input);
    error.hidden = true;
    if (!input.value.trim()) {
      fieldError(input, "The view needs a name");
      input.focus();
      return;
    }
    void withBusy(d.querySelector<HTMLButtonElement>("button[type=submit]"), async () => {
      try {
        await send(input.value.trim(), renderer);
        d.close();
      } catch (e) {
        error.textContent = e instanceof HttpError ? e.message : "Something went wrong. Please try again.";
        error.hidden = false;
      }
    });
  });
}

function addView(bar: HTMLElement, source: string, keep: State | null) {
  const d = viewDialog(keep ? "Save as a view" : "Add a view", keep ? "Save" : "Add view", "", keep ? null : "grid");
  onSubmit(d, async (name, renderer) => {
    const body: Record<string, unknown> = { source, name, renderer: keep ? keep.renderer : renderer };
    if (keep) body.config = keep.working;
    const made: { url: string } = await request("POST", "/ui/views", body, true);
    navigate(made.url);
  });
  void bar;
}

export function initViewBar() {
  // A view island says what its working state is; the first word is the stored state.
  document.addEventListener("viewstate", (ev) => {
    const host = ev.target as HTMLElement;
    const bar = barOf(host);
    if (!bar) return;
    const d = (ev as CustomEvent<{ config: unknown; initial: boolean; renderer: string }>).detail;
    const now = track(states.get(bar), d.config, d.initial, d.renderer);
    states.set(bar, now);
    const save = saveButton(bar);
    if (save) save.hidden = !changedSinceSaved(now);
  });

  document.addEventListener("click", (ev) => {
    const t = ev.target as HTMLElement;
    const bar = t.closest<HTMLElement>("[data-viewbar]");
    if (!bar) return;
    const source = bar.dataset.viewbar!;
    const st = states.get(bar) ?? null;

    const add = t.closest<HTMLElement>("[data-add-view]");
    if (add) return addView(bar, source, null);

    const saveAs = t.closest<HTMLElement>("[data-view-save-as]");
    if (saveAs && st) return addView(bar, source, st);

    const save = t.closest<HTMLElement>("[data-view-save]");
    if (save && st) {
      void withBusy(save, async () => {
        try {
          await request("POST", `/ui/views/${save.dataset.viewSave}`, { config: st.working }, true);
          // What was sent is saved; the view may have changed again meanwhile.
          const now = states.get(bar) ?? st;
          const kept = { ...saved({ ...now, working: st.working }), working: now.working };
          states.set(bar, kept);
          save.hidden = !changedSinceSaved(kept);
          toast("View saved", { kind: "success" });
        } catch (e) {
          toastError(e);
        }
      });
      return;
    }

    const rename = t.closest<HTMLElement>("[data-view-rename]");
    if (rename) {
      const id = rename.dataset.viewRename!;
      const d = viewDialog("Rename view", "Rename", rename.dataset.name ?? "", null);
      onSubmit(d, async (name) => {
        const v: { name: string } = await request("POST", `/ui/views/${id}`, { name }, true);
        rename.dataset.name = v.name;
        const label = bar.querySelector<HTMLElement>(`[data-view-tab="${CSS.escape(id)}"] .truncate`);
        if (label) label.textContent = v.name;
        for (const b of bar.querySelectorAll<HTMLElement>("[data-view-delete]")) b.dataset.name = v.name;
      });
      return;
    }

    const del = t.closest<HTMLElement>("[data-view-delete]");
    if (del) {
      void (async () => {
        const ok = await confirmDialog(`Delete “${del.dataset.name}”?`, "The view goes to the trash. Its rows stay where they are.", "Delete view");
        if (!ok) return;
        try {
          await request("POST", `/ui/nodes/${del.dataset.viewDelete}/delete`);
          toast("View deleted", { kind: "success" });
          navigate(del.dataset.back || location.pathname);
        } catch (e) {
          toastError(e);
        }
      })();
    }
  });
}
