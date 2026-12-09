// The session behind a page (implementation3.md section 1.2). A full page states the
// principal it was made for; every later answer states its own. When they differ, the
// session has changed and what the page shows belongs to someone else: reload. When an
// answer says 401, nobody is signed in any more: go to the login page.

/** The response header that names the principal an answer was made for. */
export const PRINCIPAL_HEADER = "x-facets-principal";
/** The <meta> element of a full page that names the principal it was made for. */
export const PRINCIPAL_META = "facets-principal";

/** A principal id as stated, or null when none is stated. */
export function stated(value: string | null | undefined): string | null {
  const v = (value ?? "").trim().toLowerCase();
  return v || null;
}

/**
 * Both are known and differ. An answer that states no principal (a static file, an error
 * from a proxy) says nothing either way.
 */
export function principalMismatch(page: string | null | undefined, answer: string | null | undefined): boolean {
  const p = stated(page);
  const a = stated(answer);
  return p !== null && a !== null && p !== a;
}

export type Verdict = "ok" | "reload" | "login";

/** What an answer to a fragment, API or event-stream request means for the page. */
export function judge(page: string | null | undefined, status: number, answer: string | null | undefined): Verdict {
  if (status === 401) return "login";
  return principalMismatch(page, answer) ? "reload" : "ok";
}

/** Where the browser goes when nobody is signed in: the login page, and back afterwards. */
export function loginUrl(pathAndQuery: string): string {
  // Never back to the login page itself.
  const next = pathAndQuery.startsWith("/login") ? "/" : pathAndQuery;
  return "/login?next=" + encodeURIComponent(next);
}
