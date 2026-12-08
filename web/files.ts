// Files in the browser: uploading to an object, and the "Attachments" section of a page.

import { onLive, type LiveEvent } from "./live";
import { $$, HttpError, errorMessage, toast, toastError, withBusy } from "./ui";

export interface Uploaded {
  id: string;
  name: string;
  size: number;
  media_type: string;
  /** One of the image types that are shown inline. */
  image: boolean;
  url: string;
  page: string;
}

/** Uploads one file into `container`. Throws HttpError with a message for the user. */
export async function uploadFile(container: string, file: File): Promise<Uploaded> {
  const form = new FormData();
  form.append("file", file, file.name || "file");
  let res: Response;
  try {
    res = await fetch(`/ui/files/${container}`, { method: "POST", body: form, credentials: "same-origin", headers: { Accept: "application/json" } });
  } catch {
    // A server that refuses an upload for its size may close the connection mid-way.
    throw new HttpError(0, `“${file.name}” could not be uploaded. It may be too large, or the connection was lost.`);
  }
  if (res.status === 401) {
    window.location.href = "/login?next=" + encodeURIComponent(location.pathname + location.search);
    throw new HttpError(401, errorMessage(401, ""));
  }
  const text = await res.text();
  if (res.status === 413) throw new HttpError(413, `“${file.name}”: ${text.trim() || "the file is too large"}`);
  if (!res.ok) throw new HttpError(res.status, errorMessage(res.status, text));
  return JSON.parse(text) as Uploaded;
}

/** Opens the system's file dialog. Resolves with the chosen files (none when cancelled). */
export function pickFiles(accept = "", multiple = true): Promise<File[]> {
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.multiple = multiple;
    if (accept) input.accept = accept;
    input.addEventListener("change", () => resolve([...(input.files ?? [])]), { once: true });
    input.addEventListener("cancel", () => resolve([]), { once: true });
    input.click();
  });
}

const refreshing = new Map<string, number>();
/** Loads the attachment list of `container` again, if it is on screen. */
export function refreshAttachments(container: string) {
  window.clearTimeout(refreshing.get(container));
  refreshing.set(
    container,
    window.setTimeout(async () => {
      refreshing.delete(container);
      const sections = $$<HTMLElement>(`[data-attachments="${CSS.escape(container)}"]`);
      if (!sections.length) return;
      try {
        const res = await fetch(`/ui/files/${container}`, { credentials: "same-origin" });
        if (!res.ok) return;
        const t = document.createElement("template");
        t.innerHTML = await res.text();
        const fresh = t.content.firstElementChild as HTMLElement | null;
        if (!fresh) return;
        for (const old of sections) {
          if (old.querySelector(".is-busy")) continue;
          if (old.innerHTML !== fresh.innerHTML || old.hidden !== fresh.hidden) old.replaceWith(fresh.cloneNode(true));
        }
      } catch {
        /* the next event brings it */
      }
    }, 200),
  );
}

async function uploadAll(container: string, files: File[], button: HTMLElement | null) {
  await withBusy(button, async () => {
    let done = 0;
    for (const f of files) {
      try {
        await uploadFile(container, f);
        done++;
      } catch (e) {
        toastError(e);
      }
    }
    if (done) toast(done === 1 ? "File attached" : `${done} files attached`, { kind: "success" });
  });
  refreshAttachments(container);
}

/** Wires the upload buttons of attachment sections and keeps the sections current. */
export function initFiles() {
  document.addEventListener("click", (ev) => {
    const btn = (ev.target as HTMLElement).closest<HTMLElement>("[data-upload]");
    if (!btn) return;
    btn.closest("[data-attachments]")?.querySelector<HTMLInputElement>("[data-upload-input]")?.click();
  });
  document.addEventListener("change", (ev) => {
    const input = ev.target as HTMLInputElement;
    if (!input.matches?.("[data-upload-input]")) return;
    const section = input.closest<HTMLElement>("[data-attachments]");
    const files = [...(input.files ?? [])];
    input.value = "";
    if (section && files.length) void uploadAll(section.dataset.attachments!, files, section.querySelector<HTMLElement>("[data-upload]"));
  });
  // A file attached or deleted elsewhere: its container's list is loaded again.
  onLive((e: LiveEvent) => {
    for (const id of [e.object, e.container]) {
      if (id && document.querySelector(`[data-attachments="${CSS.escape(id)}"]`)) refreshAttachments(id);
    }
  });
}
