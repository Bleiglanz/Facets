import { chromium, expect, test, type Page } from "@playwright/test";
import { MASTER, baseURL, login } from "./helpers";

// The quiet-period stall (implementation2.md section 1) in a real browser: the sequences of
// the review with real idle gaps. Fails if any request takes longer than a second.
// The Rust twin is tests/quiet_stall.rs.
//
// The stall came from the browser running out of connections: Chrome allows six per host,
// and every page it keeps alive holds an event stream, including pages in the back/forward
// cache after a full-page navigation. Playwright switches that cache off, so this test
// starts its own browser with Chrome's default, and navigates by URL as the review did.

const LIMIT_MS = 1_000;
const ROUNDS = Number(process.env.QUIET_STALL_ROUNDS ?? 5);
const STAY_ON_TABLE_MS = 20_000;
const QUIET_MS = 70_000;
const LOOK_MS = 1_500;

interface Timing {
  what: string;
  ms: number;
}

/** Times every request of the page except the long-lived event stream. */
function watchRequests(page: Page, timings: Timing[]) {
  const started = new Map<object, number>();
  page.on("request", (r) => started.set(r, Date.now()));
  const done = (r: import("@playwright/test").Request) => {
    const t0 = started.get(r);
    started.delete(r);
    const path = new URL(r.url()).pathname;
    if (t0 === undefined || path === "/events") return;
    timings.push({ what: `${r.method()} ${path}`, ms: Date.now() - t0 });
  };
  page.on("requestfinished", done);
  page.on("requestfailed", done);
  // Requests still pending at the end count with their age.
  return () => {
    for (const [r, t0] of started) {
      const req = r as import("@playwright/test").Request;
      const path = new URL(req.url()).pathname;
      if (path !== "/events") timings.push({ what: `${req.method()} ${path} (pending)`, ms: Date.now() - t0 });
    }
  };
}

/** A probe from the page itself, as the review did. */
async function probe(page: Page, timings: Timing[]) {
  const ms = await page.evaluate(async () => {
    const t0 = performance.now();
    await fetch("/healthz", { cache: "no-store" });
    return performance.now() - t0;
  });
  timings.push({ what: "probe /healthz", ms });
}

async function newTable(page: Page) {
  await page.goto("/");
  await page.locator("#page .page-actions button:has-text('New table')").click();
  await page.waitForURL(/\/t\//);
  await expect(page.locator(".grid-host")).toBeVisible();
}

test("no request stalls around quiet periods", async () => {
  test.setTimeout(ROUNDS * 200_000 + 60_000);
  const browser = await chromium.launch({ channel: "chromium", ignoreDefaultArgs: ["--disable-back-forward-cache"], args: ["--enable-features=BackForwardCache"] });
  const ctx = await browser.newContext({ baseURL: baseURL(), viewport: { width: 1440, height: 900 }, locale: "en-US" });
  const page = await ctx.newPage();
  const timings: Timing[] = [];
  const flush = watchRequests(page, timings);
  await login(page, MASTER);
  // Two more tabs stay open, as in the review: Home and the trash.
  for (const path of ["/", "/trash"]) {
    const tab = await ctx.newPage();
    await tab.goto(path);
    await expect(tab.locator("#main")).toBeVisible();
  }
  await page.bringToFront();

  for (let round = 1; round <= ROUNDS; round++) {
    // A document: open, type, leave.
    await page.goto("/");
    await page.locator("#page .page-actions button:has-text('New document')").click();
    await page.waitForURL(/\/d\//);
    const docUrl = new URL(page.url()).pathname;
    await page.keyboard.type(`Stall round ${round}`);
    const editor = page.locator(".editor-host.is-ready .ProseMirror");
    await editor.click();
    await page.keyboard.type("Some text typed before leaving the page.");
    await probe(page, timings);

    // A table page: stay.
    await newTable(page);
    await page.waitForTimeout(STAY_ON_TABLE_MS);
    await probe(page, timings);

    // A new table and its first column at once.
    await newTable(page);
    await page.locator(".grid-add-col").click();
    const dialog = page.locator("dialog[open]");
    await dialog.locator("#col-name").fill("Amount");
    await dialog.locator("button[type=submit]").click();
    await expect(dialog).toBeHidden();
    await expect(page.locator(".tabulator-col-title:has-text('Amount')")).toBeVisible();

    // The palette, then the admin pages, the trash, the account page and a search, each by URL.
    await page.keyboard.press("Control+K");
    await page.keyboard.type("Stall");
    await page.waitForTimeout(500);
    await page.keyboard.press("Escape");
    for (const path of ["/admin/users", "/admin/groups", "/trash", "/account", "/search?q=Stall"]) {
      await page.goto(path);
      await expect(page.locator("#main")).toBeVisible();
      // Long enough to look at the page; its event stream is open by then.
      await page.waitForTimeout(LOOK_MS);
      await probe(page, timings);
    }

    // Nothing at all.
    await page.waitForTimeout(QUIET_MS);

    await page.goto(docUrl);
    await expect(page.locator(".editor-host.is-ready .ProseMirror")).toContainText("Some text typed");
    await probe(page, timings);
  }

  flush();
  await browser.close();
  const slow = timings.filter((t) => t.ms > LIMIT_MS).map((t) => `${t.what}: ${Math.round(t.ms)} ms`);
  const worst = Math.max(...timings.map((t) => t.ms));
  console.log(`quiet stall: ${timings.length} requests in ${ROUNDS} rounds, slowest ${Math.round(worst)} ms`);
  expect(slow, "requests over one second").toEqual([]);
});
