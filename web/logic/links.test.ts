import { describe, expect, it } from "vitest";
import { MAX_HREF, isId, linkAttributes, linkTarget, typedLink } from "./links";

// The same cases as the server's rule (src/model/content_tests.rs): one rule, two places.
describe("where a link may lead", () => {
  it("allows http, https, mailto and paths inside the application", () => {
    const allowed: [string, string][] = [
      ["https://example.com", "https://example.com"],
      ["http://example.com/a?b=1#c", "http://example.com/a?b=1#c"],
      ["HTTPS://Example.COM/Path", "HTTPS://Example.COM/Path"],
      ["hTtP://example.com", "hTtP://example.com"],
      ["https://user@example.com:8443/x", "https://user@example.com:8443/x"],
      ["https://xn--bcher-kva.example/%20", "https://xn--bcher-kva.example/%20"],
      ["https://bücher.example/straße", "https://bücher.example/straße"],
      ["mailto:ada@example.com", "mailto:ada@example.com"],
      ["MAILTO:ada@example.com?subject=Hi", "MAILTO:ada@example.com?subject=Hi"],
      ["  https://example.com  ", "https://example.com"],
      [" /d/123 ", "/d/123"],
      ["/", "/"],
      ["/d/018f0000-0000-7000-8000-00000000000a", "/d/018f0000-0000-7000-8000-00000000000a"],
      ["/search?q=a%20b#top", "/search?q=a%20b#top"],
    ];
    for (const [input, want] of allowed) expect(linkTarget(input), JSON.stringify(input)).toBe(want);
  });
  it("refuses every other scheme, in any case", () => {
    for (const href of [
      "javascript:alert(1)", "JavaScript:alert(1)", "JAVASCRIPT:alert(1)", "data:text/html,<script>alert(1)</script>",
      "DATA:text/html;base64,PHNjcmlwdD4=", "vbscript:msgbox(1)", "VbScript:x", "file:///etc/passwd", "ftp://example.com",
      "tel:+491234", "blob:https://example.com/x", "about:blank", "ws://example.com", "x-custom:1", "https:example.com", "http:/example.com",
    ]) {
      expect(linkTarget(href), href).toBeNull();
    }
  });
  it("refuses whitespace and control characters before or inside the address", () => {
    for (const href of [
      " javascript:alert(1)", "\tjavascript:alert(1)", "\njavascript:alert(1)", "\u0000javascript:alert(1)", "\u0001https://example.com",
      "java\tscript:alert(1)", "java\nscript:alert(1)", "java\rscript:alert(1)", "https://exa mple.com", "https://example.com/a b",
      "https://example.com/\u0000", "https://example.com/\u007f", "https://example.com/\u0085", "https://example.com/\u00a0x",
      "https://example.com/\u2028x", "\thttps://example.com", "https://example.com\n", "/a\tb", "/a b",
    ]) {
      expect(linkTarget(href), JSON.stringify(href)).toBeNull();
    }
  });
  it("refuses addresses that leave the application through a path", () => {
    for (const href of ["//example.com", "//example.com/x", "/\\example.com", "\\\\example.com", "https://example.com\\@evil.example"]) {
      expect(linkTarget(href), href).toBeNull();
    }
  });
  it("refuses relative paths, fragments and nothing", () => {
    for (const href of ["", "   ", "example.com", "page", "./page", "../page", "#top", "?q=1", "mailto:", "https://", "http://", "https:///x", "https://?x", "https://#x"]) {
      expect(linkTarget(href), JSON.stringify(href)).toBeNull();
    }
  });
  it("refuses what is not text", () => {
    expect(linkTarget(null)).toBeNull();
    expect(linkTarget(undefined)).toBeNull();
  });
  it("refuses addresses longer than the limit, counted in bytes", () => {
    const fits = "https://example.com/" + "a".repeat(MAX_HREF - 20);
    expect(linkTarget(fits)).toBe(fits);
    expect(linkTarget(fits + "a")).toBeNull();
    const wide = "https://example.com/" + "ä".repeat((MAX_HREF - 20) / 2);
    expect(linkTarget(wide)).toBe(wide);
    expect(linkTarget(wide + "ä")).toBeNull();
  });
});

describe("the editor's link input", () => {
  it("takes an allowed address as it is", () => {
    expect(typedLink("https://example.com/x")).toBe("https://example.com/x");
    expect(typedLink(" mailto:ada@example.com ")).toBe("mailto:ada@example.com");
    expect(typedLink("/d/123")).toBe("/d/123");
  });
  it("completes a bare host with https", () => {
    expect(typedLink("example.com")).toBe("https://example.com");
    expect(typedLink("example.com/a?b=1")).toBe("https://example.com/a?b=1");
    expect(typedLink("www.example.com")).toBe("https://www.example.com");
  });
  it("refuses other schemes: they are not completed into something else", () => {
    for (const text of ["javascript:alert(1)", "JaVaScRiPt:alert(1)", "data:text/html,x", "ftp://example.com", "file:///etc/passwd", "java\tscript:alert(1)", "//example.com", "\\\\host"]) {
      expect(typedLink(text), JSON.stringify(text)).toBeNull();
    }
  });
  it("refuses what is no address", () => {
    for (const text of ["", "  ", "two words", "#top", "?q", "./page", "word"]) expect(typedLink(text), JSON.stringify(text)).toBeNull();
  });
});

describe("how a link of a document is shown", () => {
  it("keeps the address and the title, and fixes how it opens", () => {
    expect(linkAttributes({ href: "https://example.com/a", title: "Example" })).toEqual({
      href: "https://example.com/a",
      target: "_blank",
      rel: "noopener noreferrer nofollow",
      title: "Example",
    });
  });

  it("drops what a document says about class, rel and target", () => {
    const stored = { href: "/d/1", target: "_top", rel: "opener", class: "btn btn--primary", onclick: "x" };
    expect(linkAttributes(stored)).toEqual({ href: "/d/1", target: "_blank", rel: "noopener noreferrer nofollow" });
  });

  it("leads nowhere when the address is not allowed or not text", () => {
    for (const href of ["javascript:alert(1)", "data:text/html,x", "//example.com", null, 5, { a: 1 }]) {
      expect(linkAttributes({ href }).href).toBe("");
    }
  });

  it("ignores a title that is not text and cuts a long one", () => {
    expect(linkAttributes({ href: "/a", title: 5 }).title).toBeUndefined();
    expect(linkAttributes({ href: "/a", title: "t".repeat(2000) }).title).toHaveLength(1000);
  });
});

describe("ids from a document", () => {
  it("accepts an id", () => {
    expect(isId("018f3b1c-7a3e-7c11-9a55-0123456789ab")).toBe(true);
  });

  it("refuses everything that could change an address", () => {
    for (const v of [
      "",
      "../../f/018f3b1c-7a3e-7c11-9a55-0123456789ab",
      "018f3b1c-7a3e-7c11-9a55-0123456789ab/../x",
      "018F3B1C-7A3E-7C11-9A55-0123456789AB",
      "018f3b1c7a3e7c119a550123456789ab",
      "018f3b1c-7a3e-7c11-9a55-0123456789ab?x=1",
      null,
      undefined,
      5,
    ]) {
      expect(isId(v)).toBe(false);
    }
  });
});
