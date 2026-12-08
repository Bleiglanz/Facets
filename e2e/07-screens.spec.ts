// Screenshots for the visual review (implementation.md section 12): the screens, light and
// dark, at 1440×900 and 390×844, saved under e2e/screenshots/.
import { expect, test, type Browser, type Page } from "@playwright/test";
import { ADA, BOB, MASTER, baseURL, closeAll, ensureUsers, session } from "./helpers";

const DIR = "e2e/screenshots";
const VARIANTS = [
  { name: "desktop", viewport: { width: 1440, height: 900 } },
  { name: "mobile", viewport: { width: 390, height: 844 } },
];
const THEMES = ["light", "dark"] as const;

let docUrl = "";
let tableUrl = "";

async function post(page: Page, path: string, form: Record<string, string>) {
  const r = await page.request.post(path, { form, headers: { Origin: baseURL() } });
  expect(r.ok(), `${path}: ${r.status()}`).toBeTruthy();
  return r;
}
async function send(page: Page, method: string, path: string, data: unknown) {
  const r = await page.request.fetch(path, { method, data, headers: { Origin: baseURL() } });
  expect(r.ok(), `${method} ${path}: ${r.status()} ${await r.text()}`).toBeTruthy();
  return r.json();
}

/** Seeds what the screens show: a formatted document, a table with every kind, the trash. */
async function seed(browser: Browser) {
  const { ctx, page } = await session(browser, ADA);
  await page.goto("/");
  const home = (await page.locator(".tree-link:has-text('Home')").first().getAttribute("href"))!.split("/").pop()!;
  const tables: { id: string; name: string }[] = await (await page.request.get("/api/tables")).json();
  const companies = tables.find((t) => t.name === "Companies")!.id;

  // Table "Projects" with every column kind.
  const t = (await (await post(page, "/ui/nodes", { container: home, facet: "datatable" })).json()).id;
  await post(page, `/ui/nodes/${t}/rename`, { title: "Projects" });
  for (const [name, kind] of [
    ["Budget", "integer"], ["Score", "numeric"], ["Done", "boolean"], ["Due", "date"],
    ["Kick-off", "timestamp"], ["Brief", "richtext"],
  ]) await send(page, "POST", `/api/tables/${t}/columns`, { name, kind });
  await send(page, "POST", `/api/tables/${t}/columns`, { name: "Client", kind: "relation", target: companies });
  const schema = await (await page.request.get(`/api/tables/${t}/schema`)).json();
  const col = (n: string) => String(schema.columns.find((c: { name: string }) => c.name === n).id);
  const cands = await (await page.request.get(`/api/tables/${t}/lookup?column=${col("Client")}`)).json();
  const rows = [
    ["Website relaunch", 48000, "4.5", true, "2027-01-15", "2026-11-02T09:30:00Z", 0],
    ["Customer portal", 125000, "3.8", false, "2027-03-31", "2026-12-01T14:00:00Z", 1],
    ["Data migration", 32000, "4.1", false, "2027-02-10", null, 0],
    ["Brand refresh", 18500, "4.9", true, "2026-12-20", "2026-10-15T10:00:00Z", 1],
    ["Partner onboarding", 9000, null, false, null, null, null],
  ] as const;
  for (const [name, budget, score, done, due, kick, client] of rows) {
    await send(page, "POST", `/api/tables/${t}/rows`, {
      [col("Name")]: name, [col("Budget")]: budget, [col("Score")]: score, [col("Done")]: done,
      [col("Due")]: due, [col("Kick-off")]: kick, [col("Client")]: client === null ? null : cands[client]?.id ?? null,
    });
  }
  tableUrl = `/t/${t}`;

  // Something in the trash.
  const old = (await (await post(page, "/ui/nodes", { container: home, facet: "document" })).json()).id;
  await post(page, `/ui/nodes/${old}/rename`, { title: "Old meeting notes" });
  await post(page, `/ui/nodes/${old}/delete`, {});

  // A document with formatted content, typed through the editor (markdown shortcuts).
  await page.goto("/");
  await page.locator("#page .page-actions button:has-text('New document')").click();
  await page.waitForURL(/\/d\//);
  await page.keyboard.type("Launch plan");
  await page.keyboard.press("Enter");
  await expect(page.locator(".editor-host.is-ready .ProseMirror")).toBeFocused();
  const k = page.keyboard;
  await k.type("We ship the new workspace to every team in January. This page tracks what is left to do and who owns it.");
  await k.press("Enter");
  await k.type("## Milestones");
  await k.press("Enter");
  await k.type("- Pilot with the design team");
  await k.press("Enter");
  await k.type("Migration of the old wiki");
  await k.press("Enter");
  await k.type("Company-wide rollout");
  await k.press("Enter");
  await k.press("Enter");
  await k.type("## Open tasks");
  await k.press("Enter");
  await k.type("[ ] Write the onboarding guide");
  await k.press("Enter");
  await k.type("Train the support team");
  await k.press("Enter");
  await k.press("Enter");
  await k.type("Questions go to the ");
  await k.press("Control+b");
  await k.type("launch channel");
  await k.press("Control+b");
  await k.type(".");
  docUrl = page.url();
  await expect(page.locator("[data-sync]").first()).not.toHaveAttribute("data-state", "saving", { timeout: 15_000 });
  await page.waitForTimeout(2500);
  await ctx.close();
}

async function shot(page: Page, name: string) {
  await page.waitForTimeout(350);
  await page.screenshot({ path: `${DIR}/${name}.png`, animations: "disabled", caret: "initial" });
}

test.describe.configure({ mode: "serial" });

test.beforeAll(async ({ browser }) => {
  test.setTimeout(180_000);
  await ensureUsers();
  await seed(browser);
});

for (const v of VARIANTS) {
  for (const theme of THEMES) {
    test(`screens ${v.name} ${theme}`, async ({ browser }) => {
      test.setTimeout(240_000);
      const suffix = `${v.name}-${theme}`;
      const opts = { viewport: v.viewport, dark: theme === "dark" };

      // Login (signed out).
      const anon = await browser.newContext({ baseURL: baseURL(), viewport: v.viewport, colorScheme: opts.dark ? "dark" : "light", locale: "en-US", timezoneId: "Europe/Berlin" });
      const lp = await anon.newPage();
      await lp.goto("/login");
      await lp.locator("#username").focus();
      await shot(lp, `01-login-${suffix}`);
      await anon.close();

      const a = await session(browser, ADA, opts);
      const b = await session(browser, BOB, opts);

      // Space page.
      await a.page.goto("/");
      await expect(a.page.locator("#children")).toBeVisible();
      await shot(a.page, `02-space-${suffix}`);

      // Document with content and two carets.
      await a.page.goto(docUrl);
      await b.page.goto(docUrl);
      const ea = a.page.locator(".editor-host.is-ready .ProseMirror");
      const eb = b.page.locator(".editor-host.is-ready .ProseMirror");
      await ea.locator("h2").first().click();
      await a.page.keyboard.press("End");
      await eb.locator("p").first().click();
      await expect(a.page.locator(".collab-caret")).toHaveCount(1);
      await expect(b.page.locator(".collab-caret")).toHaveCount(1);
      await shot(a.page, `03-document-${suffix}`);

      // Slash menu.
      await ea.locator("p").last().click();
      await a.page.keyboard.press("End");
      await a.page.keyboard.press("Enter");
      await a.page.keyboard.type("/");
      await expect(a.page.locator(".slash-menu")).toBeVisible();
      await shot(a.page, `04-slash-menu-${suffix}`);
      await a.page.keyboard.press("Escape");
      await a.page.keyboard.press("Backspace");
      await a.page.keyboard.press("Backspace");

      // Share dialog.
      await a.page.locator("#page .topbar button[hx-get^='/ui/share/']").click();
      await expect(a.page.locator("dialog[open]")).toBeVisible();
      await shot(a.page, `07-share-dialog-${suffix}`);
      await a.page.keyboard.press("Escape");

      // Table with every column kind.
      await a.page.goto(tableUrl);
      await expect(a.page.locator(".tabulator-row").first()).toBeVisible();
      await shot(a.page, `05-table-${suffix}`);

      // The date picker in a date cell, and with a time in a date-time cell.
      const firstRow = a.page.locator(".tabulator-row").first();
      await firstRow.locator(".tabulator-cell.grid-col--date").click();
      await expect(a.page.locator(".date-popover")).toBeVisible();
      await shot(a.page, `11-date-picker-${suffix}`);
      await a.page.keyboard.press("Escape");
      await firstRow.locator(".tabulator-cell.grid-col--timestamp").click();
      await expect(a.page.locator(".date-popover .date-popover__time")).toBeVisible();
      await shot(a.page, `12-date-time-picker-${suffix}`);
      await a.page.keyboard.press("Escape");

      // Add a column: a name that is taken is said at the field.
      await a.page.locator(".grid-add-col").scrollIntoViewIfNeeded();
      await a.page.locator(".grid-add-col").click();
      const colDialog = a.page.locator("dialog[open]");
      await colDialog.locator("#col-name").fill("Budget");
      await colDialog.locator("button[type=submit]").click();
      await expect(colDialog.locator(".field-error")).toBeVisible();
      await shot(a.page, `13-column-name-taken-${suffix}`);
      await a.page.keyboard.press("Escape");
      await expect(colDialog).toBeHidden();

      // Row side panel.
      const row = a.page.locator(".tabulator-row").first();
      await row.hover();
      await row.locator(".grid-open").click({ force: true });
      await expect(a.page.locator("#panel-root .panel.is-open")).toBeVisible();
      await a.page.waitForTimeout(300);
      await shot(a.page, `06-row-panel-${suffix}`);

      // Quick-open palette.
      await a.page.goto("/");
      await a.page.keyboard.press("Control+k");
      await a.page.locator(".palette__input").fill("plan");
      await expect(a.page.locator(".palette__item").first()).toBeVisible();
      await shot(a.page, `08-palette-${suffix}`);
      await a.page.keyboard.press("Escape");

      // The share dialog of a restricted page: the caller is listed.
      const home = (await a.page.locator(".tree-link:has-text('Home')").first().getAttribute("href"))!.split("/").pop()!;
      const priv = (await (await post(a.page, "/ui/nodes", { container: home, facet: "document" })).json()).id;
      await post(a.page, `/ui/nodes/${priv}/rename`, { title: "Salary review" });
      await a.page.goto(`/d/${priv}`);
      await a.page.locator("#page .topbar button[hx-get^='/ui/share/']").click();
      await a.page.locator("dialog[open] button:has-text('Restrict access')").click();
      await expect(a.page.locator("dialog[open]")).toContainText("Restricted");
      await a.page.mouse.move(0, 0);
      await shot(a.page, `14-share-restricted-${suffix}`);
      await a.page.keyboard.press("Escape");

      // Trash.
      await a.page.goto("/trash");
      await shot(a.page, `09-trash-${suffix}`);
      await closeAll(a.ctx, b.ctx);

      // Admin users (master).
      const m = await session(browser, MASTER, opts);
      await m.page.goto("/admin/users");
      await shot(m.page, `10-admin-users-${suffix}`);
      await m.ctx.close();
    });
  }
}
