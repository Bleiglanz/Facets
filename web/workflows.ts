// The workflow editor (master): a name, ordered states with category and the initial
// flag, and a matrix of transitions (from the state of the row to the state of the
// column) with the right each one needs. Saving sends the whole definition.

import { $$, HttpError, escapeHtml, iconMarkup, openDialogs, plural, request, withBusy } from "./ui";
import iUp from "./icons/arrow-up.svg";
import iDown from "./icons/arrow-down.svg";
import iTrash from "./icons/trash-2.svg";
import iPlus from "./icons/plus.svg";
import iAlert from "./icons/circle-alert.svg";

interface StateDef {
  /** Stable while editing; states that are saved also have an id. */
  key: number;
  id?: number;
  name: string;
  category: string;
  initial: boolean;
  in_use: number;
}

const CATEGORIES: [string, string][] = [
  ["open", "Open"],
  ["active", "Active"],
  ["done", "Done"],
];
const RIGHTS: [number, string][] = [
  [1, "Read"],
  [2, "Comment"],
  [4, "Write"],
  [8, "Admin"],
];

export function mountWorkflowEditor(host: HTMLElement) {
  let seq = 0;
  let id: number | undefined;
  let name = "";
  let states: StateDef[] = [];
  /** "fromKey>toKey" → the right the move needs. */
  const moves = new Map<string, number>();

  try {
    const def = host.dataset.definition ? JSON.parse(host.dataset.definition) : null;
    if (def) {
      id = def.id;
      name = def.name ?? "";
      states = (def.states ?? []).map((s: any) => ({ key: ++seq, id: s.id, name: s.name, category: s.category, initial: !!s.initial, in_use: s.in_use ?? 0 }));
      const keyOf = (stateId: number) => states.find((s) => s.id === stateId)?.key;
      for (const t of def.transitions ?? []) {
        const from = keyOf(t.from);
        const to = keyOf(t.to);
        if (from && to) moves.set(`${from}>${to}`, t.right ?? 4);
      }
    }
  } catch {
    /* an unreadable definition starts empty */
  }
  if (!states.length) {
    // A new workflow starts with something sensible to change.
    states = [
      { key: ++seq, name: "Open", category: "open", initial: true, in_use: 0 },
      { key: ++seq, name: "Done", category: "done", initial: false, in_use: 0 },
    ];
    moves.set(`${states[0].key}>${states[1].key}`, 4);
    moves.set(`${states[1].key}>${states[0].key}`, 4);
  }

  host.innerHTML = `
    <form class="wf" novalidate>
      <div class="form-error" role="alert" data-error hidden>${iconMarkup(iAlert)}<span></span></div>
      <div class="field wf__name">
        <label class="label" for="wf-name">Name</label>
        <input class="input" id="wf-name" name="name" maxlength="80" autocomplete="off" required>
      </div>
      <h3 class="wf__title">States</h3>
      <p class="hint">New objects start in the initial state. The category decides how a state is shown: open, in progress, or done.</p>
      <ol class="wf-states" data-states></ol>
      <button type="button" class="btn btn--secondary btn--sm" data-act="add">${iconMarkup(iPlus)}Add state</button>
      <h3 class="wf__title">Transitions</h3>
      <p class="hint">Tick a box to allow the move from the state of the row to the state of the column, and choose the right it needs.</p>
      <div class="wf-matrix-wrap" data-matrix></div>
      <div class="wf__footer">
        <a class="btn btn--secondary" href="/admin/workflows">Cancel</a>
        <button type="submit" class="btn btn--primary">Save workflow</button>
      </div>
    </form>`;
  const form = host.querySelector("form")!;
  const nameInput = form.querySelector<HTMLInputElement>("#wf-name")!;
  const list = form.querySelector<HTMLElement>("[data-states]")!;
  const matrix = form.querySelector<HTMLElement>("[data-matrix]")!;
  const errorBox = form.querySelector<HTMLElement>("[data-error]")!;
  nameInput.value = name;

  const label = (s: StateDef) => s.name.trim() || "Unnamed";

  function showError(message: string | null) {
    errorBox.hidden = !message;
    errorBox.querySelector("span")!.textContent = message ?? "";
    if (message) errorBox.scrollIntoView({ block: "nearest" });
  }

  function renderStates() {
    list.innerHTML = states
      .map((s, i) => {
        const cats = CATEGORIES.map(([v, l]) => `<option value="${v}"${v === s.category ? " selected" : ""}>${l}</option>`).join("");
        const used = s.in_use > 0 ? `<span class="wf-state__use" data-in-use="${s.in_use}">${plural(s.in_use, "object")}</span>` : `<span class="wf-state__use"></span>`;
        return `
        <li class="wf-state" data-key="${s.key}">
          <span class="wf-state__move">
            <button type="button" class="icon-btn icon-btn--xs" data-act="up" aria-label="Move ${escapeHtml(label(s))} up"${i === 0 ? " disabled" : ""}>${iconMarkup(iUp)}</button>
            <button type="button" class="icon-btn icon-btn--xs" data-act="down" aria-label="Move ${escapeHtml(label(s))} down"${i === states.length - 1 ? " disabled" : ""}>${iconMarkup(iDown)}</button>
          </span>
          <input class="input input--sm wf-state__name" data-f="name" value="${escapeHtml(s.name)}" maxlength="60" placeholder="State name" aria-label="State name" autocomplete="off">
          <select class="select select--sm" data-f="category" aria-label="Category of ${escapeHtml(label(s))}">${cats}</select>
          <label class="wf-state__initial"><input type="radio" class="checkbox checkbox--round" name="initial" data-f="initial"${s.initial ? " checked" : ""}> Initial</label>
          ${used}
          <button type="button" class="icon-btn icon-btn--sm" data-act="remove" aria-label="Remove ${escapeHtml(label(s))}"${states.length === 1 ? " disabled" : ""}>${iconMarkup(iTrash)}</button>
        </li>`;
      })
      .join("");
  }

  function renderMatrix() {
    const head = states.map((s) => `<th scope="col"><span class="truncate">${escapeHtml(label(s))}</span></th>`).join("");
    const rows = states
      .map((from) => {
        const cells = states
          .map((to) => {
            if (from.key === to.key) return `<td class="wf-matrix__same" aria-hidden="true">–</td>`;
            const k = `${from.key}>${to.key}`;
            const right = moves.get(k);
            const what = `${escapeHtml(label(from))} to ${escapeHtml(label(to))}`;
            const opts = RIGHTS.map(([v, l]) => `<option value="${v}"${v === (right ?? 4) ? " selected" : ""}>${l}</option>`).join("");
            return `<td><span class="wf-move">
              <input type="checkbox" class="checkbox" data-move="${k}" aria-label="Allow ${what}"${right !== undefined ? " checked" : ""}>
              <select class="select select--sm" data-right="${k}" aria-label="Right needed for ${what}"${right === undefined ? " hidden" : ""}>${opts}</select>
            </span></td>`;
          })
          .join("");
        return `<tr><th scope="row"><span class="truncate">${escapeHtml(label(from))}</span></th>${cells}</tr>`;
      })
      .join("");
    matrix.innerHTML = `<table class="wf-matrix"><thead><tr><th class="wf-matrix__corner"><span>From</span><span>To</span></th>${head}</tr></thead><tbody>${rows}</tbody></table>`;
  }

  function render() {
    renderStates();
    renderMatrix();
  }
  render();

  const stateOf = (el: Element) => states.find((s) => String(s.key) === el.closest<HTMLElement>(".wf-state")?.dataset.key);

  function inUseDialog(s: StateDef) {
    const root = document.getElementById("dialog-root");
    if (!root) return;
    const d = document.createElement("dialog");
    d.className = "dialog";
    d.dataset.dialog = "";
    d.setAttribute("aria-labelledby", "wf-in-use");
    d.innerHTML = `
      <form method="dialog" class="dialog__form">
        <div class="dialog__header"><h2 class="dialog__title" id="wf-in-use"></h2></div>
        <div class="dialog__body"><p class="dialog__text"></p></div>
        <div class="dialog__footer"><button type="submit" class="btn btn--primary" autofocus>OK</button></div>
      </form>`;
    d.querySelector(".dialog__title")!.textContent = `“${label(s)}” cannot be removed`;
    d.querySelector(".dialog__text")!.textContent = `${plural(s.in_use, "object is", "objects are")} in this state. Move ${s.in_use === 1 ? "it" : "them"} to another state first; the state can be removed after that.`;
    root.replaceChildren(d);
    openDialogs(root);
  }

  form.addEventListener("click", (ev) => {
    const btn = (ev.target as HTMLElement).closest<HTMLButtonElement>("[data-act]");
    if (!btn) return;
    const act = btn.dataset.act;
    if (act === "add") {
      const s: StateDef = { key: ++seq, name: "", category: "open", initial: false, in_use: 0 };
      states.push(s);
      render();
      list.querySelector<HTMLInputElement>(`.wf-state[data-key="${s.key}"] [data-f=name]`)?.focus();
      return;
    }
    const s = stateOf(btn);
    if (!s) return;
    const i = states.indexOf(s);
    if (act === "remove") {
      if (s.in_use > 0) return inUseDialog(s);
      states.splice(i, 1);
      for (const k of [...moves.keys()]) {
        if (k.split(">").includes(String(s.key))) moves.delete(k);
      }
      if (s.initial && states.length) states[0].initial = true;
      render();
      return;
    }
    const j = act === "up" ? i - 1 : i + 1;
    if (j < 0 || j >= states.length) return;
    [states[i], states[j]] = [states[j], states[i]];
    render();
    // The same button of the same state keeps the focus, or its opposite at an end.
    const row = list.querySelector<HTMLElement>(`.wf-state[data-key="${s.key}"]`);
    const same = row?.querySelector<HTMLButtonElement>(`[data-act="${act}"]`);
    (same && !same.disabled ? same : row?.querySelector<HTMLButtonElement>(`[data-act="${act === "up" ? "down" : "up"}"]`))?.focus();
  });

  form.addEventListener("input", (ev) => {
    const t = ev.target as HTMLInputElement;
    if (t === nameInput) {
      name = t.value;
      t.removeAttribute("aria-invalid");
      showError(null);
      return;
    }
    if (t.dataset.f === "name") {
      const s = stateOf(t);
      if (!s) return;
      s.name = t.value;
      t.removeAttribute("aria-invalid");
      showError(null);
      renderMatrix();
    }
  });

  form.addEventListener("change", (ev) => {
    const t = ev.target as HTMLInputElement | HTMLSelectElement;
    if (t.dataset.f === "category") {
      const s = stateOf(t);
      if (s) s.category = t.value;
    } else if (t.dataset.f === "initial") {
      const s = stateOf(t);
      for (const o of states) o.initial = o === s;
    } else if (t.dataset.move) {
      const k = t.dataset.move;
      const select = matrix.querySelector<HTMLSelectElement>(`[data-right="${k}"]`)!;
      if ((t as HTMLInputElement).checked) moves.set(k, Number(select.value));
      else moves.delete(k);
      select.hidden = !(t as HTMLInputElement).checked;
    } else if (t.dataset.right) {
      if (moves.has(t.dataset.right)) moves.set(t.dataset.right, Number(t.value));
    }
  });

  form.addEventListener("submit", (ev) => {
    ev.preventDefault();
    showError(null);
    for (const el of $$<HTMLElement>("[aria-invalid]", form)) el.removeAttribute("aria-invalid");
    const invalid = (el: HTMLElement | null | undefined, message: string) => {
      el?.setAttribute("aria-invalid", "true");
      el?.focus();
      showError(message);
    };
    if (!name.trim()) return invalid(nameInput, "Give the workflow a name.");
    const inputOf = (s: StateDef) => list.querySelector<HTMLInputElement>(`.wf-state[data-key="${s.key}"] [data-f=name]`);
    const seen = new Set<string>();
    for (const s of states) {
      const n = s.name.trim();
      if (!n) return invalid(inputOf(s), "Every state needs a name.");
      if (seen.has(n)) return invalid(inputOf(s), `Two states are called “${n}”. State names must be different.`);
      seen.add(n);
    }
    const byKey = new Map(states.map((s) => [String(s.key), s]));
    const def = {
      id,
      name: name.trim(),
      states: states.map((s) => ({ id: s.id, name: s.name.trim(), category: s.category, initial: s.initial })),
      transitions: [...moves.entries()].map(([k, right]) => {
        const [from, to] = k.split(">");
        return { from: byKey.get(from)!.name.trim(), to: byKey.get(to)!.name.trim(), right };
      }),
    };
    void withBusy(form.querySelector<HTMLButtonElement>("button[type=submit]"), async () => {
      try {
        const saved = await request("POST", "/ui/admin/workflows", def, true);
        window.location.assign(`/admin/workflows/${saved.id}?saved=1`);
      } catch (e) {
        showError(e instanceof HttpError ? e.message : "The workflow could not be saved.");
      }
    });
  });

  return {
    el: host,
    destroy() {
      host.replaceChildren();
    },
  };
}
