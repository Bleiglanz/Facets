// The session behind the page (implementation3.md section 1.2). A full page states in its
// head the principal it was made for; every answer to a fragment or API request states its
// own in a header. When they differ, someone else has signed in from this browser: the
// page is reloaded. When an answer says 401, nobody is signed in: the login page.
//
// Every request of the application passes here: `fetch` is wrapped once, and htmx's
// requests are inspected before they are swapped in.

import { PRINCIPAL_HEADER, PRINCIPAL_META, judge, loginUrl } from "./logic/session";

/** The page is already on its way to a reload or to the login page. */
let leaving = false;

/** The principal this page was made for; null on a page made for nobody (the login page). */
export function pagePrincipal(): string | null {
  return document.querySelector<HTMLMetaElement>(`meta[name="${PRINCIPAL_META}"]`)?.content ?? null;
}

/**
 * Looks at an answer. Returns true when the page leaves because of it (the answer must not
 * be shown).
 */
export function inspect(status: number, principal: string | null): boolean {
  if (leaving) return true;
  const page = pagePrincipal();
  // A page made for nobody has nothing to compare, and its own 401 is a wrong password.
  if (!page) return false;
  const verdict = judge(page, status, principal);
  if (verdict === "ok") return false;
  leaving = true;
  if (verdict === "login") window.location.href = loginUrl(location.pathname + location.search);
  else window.location.reload();
  return true;
}

function sameOrigin(url: string): boolean {
  try {
    return new URL(url, location.href).origin === location.origin;
  } catch {
    return false;
  }
}

export function initSession() {
  const plain = window.fetch.bind(window);
  window.fetch = async (input: RequestInfo | URL, init?: RequestInit) => {
    const res = await plain(input, init);
    if (sameOrigin(res.url)) inspect(res.status, res.headers.get(PRINCIPAL_HEADER));
    return res;
  };
  const xhrOf = (ev: Event) => (ev as CustomEvent<{ xhr?: XMLHttpRequest }>).detail?.xhr;
  // Before htmx shows an answer: what was made for someone else is not swapped in.
  document.addEventListener("htmx:beforeSwap", (ev) => {
    const xhr = xhrOf(ev);
    if (xhr && inspect(xhr.status, xhr.getResponseHeader(PRINCIPAL_HEADER))) {
      (ev as CustomEvent<{ shouldSwap: boolean }>).detail.shouldSwap = false;
    }
  });
  // And the answers htmx does not swap (hx-swap="none", errors).
  document.addEventListener("htmx:afterRequest", (ev) => {
    const xhr = xhrOf(ev);
    if (xhr && xhr.status) inspect(xhr.status, xhr.getResponseHeader(PRINCIPAL_HEADER));
  });
}
