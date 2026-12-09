// Where a link may lead (implementation3.md section 3): an http, https or mailto address,
// or a path inside the application. The same rule as the server's `content::link_target`,
// applied where a link is typed or pasted; the server applies it again.

/** The longest address, in bytes. */
export const MAX_HREF = 2000;

// The characters Rust calls control (Cc) and whitespace (White_Space).
const CONTROL = /[\u0000-\u001f\u007f-\u009f]/;
const WHITESPACE = /[\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]/;

const bytes = (s: string) => new TextEncoder().encode(s).length;

/**
 * The address to use, or null when the link is not allowed. Spaces around the address are
 * dropped. A control character, whitespace or a backslash anywhere refuses it. A path
 * starts with one slash; every other scheme and every relative path is refused.
 */
export function linkTarget(href: string | null | undefined): string | null {
  if (typeof href !== "string") return null;
  const h = href.replace(/^ +| +$/g, "");
  if (!h || bytes(h) > MAX_HREF || CONTROL.test(h) || h.includes("\\") || WHITESPACE.test(h)) return null;
  if (h.startsWith("/")) return h.startsWith("//") ? null : h;
  const lower = h.toLowerCase();
  for (const scheme of ["https://", "http://"]) {
    if (lower.startsWith(scheme)) {
      // A host is needed: "https://" and "https:///x" lead nowhere.
      const host = lower.slice(scheme.length).split(/[/?#]/)[0];
      return host ? h : null;
    }
  }
  if (lower.startsWith("mailto:")) return lower.length > "mailto:".length ? h : null;
  return null;
}

const BARE_HOST = /^[\p{L}\p{N}.-]+\.[\p{L}\p{N}-]+(:\d+)?([/?#]\S*)?$/u;

/**
 * What the editor's link field means: an allowed address as it is, a bare host
 * ("example.com/page") completed with https, and null for everything else.
 */
export function typedLink(text: string): string | null {
  const direct = linkTarget(text);
  if (direct) return direct;
  const t = text.trim();
  return BARE_HOST.test(t) ? linkTarget("https://" + t) : null;
}
