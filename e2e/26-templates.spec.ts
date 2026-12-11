// Templates (implementation4.md, item 4): a project is made from the built-in template and
// its board is used; a table is saved as a template and two tables are made from it;
// "Duplicate" copies a page.
import { expect, test, type Page } from "@playwright/test";
import { ADA, addRow, baseURL, closeAll, ensureUsers, homeId, makeTable, session } from "./helpers";

test.beforeAll(ensureUsers);

const shot = async (page: Page, name: string) => {
  if (!process.env.SHOTS) return;
  // A dialog that is still fading in would be photographed half transparent.
  await page.evaluate(() => Promise.all(document.getAnimations().map((x) => x.finished.catch(() => null))));
  await page.screenshot({ path: `${process.env.SHOTS}/${name}.png` });
};

test("a project is created from the template and its board is used", async ({ browser }) => {
  const a = await session(browser, ADA);
  const headers = { Origin: baseURL() };
  const run = Date.now().toString(36);
  const home = await homeId(a.page);
  const space: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "space" }, headers })).json()).id;
  await a.page.request.post(`/ui/nodes/${space}/rename`, { form: { title: `Work ${run}` }, headers });

  // "From template…" on the space's page opens the gallery.
  await a.page.goto(`/s/${space}`);
  await a.page.locator(".page-actions [data-from-template]").click();
  const gallery = a.page.locator("dialog[open][data-template-gallery]");
  await expect(gallery.locator(".template-card")).not.toHaveCount(0);
  const project = gallery.locator(".template-card", { has: a.page.locator(".template-card__name", { hasText: /^Project$/ }) });
  await expect(project).toContainText("Built in");
  await expect(project.locator(".template-outline")).toContainText("general");
  await expect(project.locator(".template-outline")).toContainText("By priority");
  await expect(gallery.locator(".template-card__name")).toContainText(["CRM", "Decision record", "Inventory", "Meeting notes", "Project"]);
  await shot(a.page, "template-gallery");
  await project.locator("button[type=submit]").click();

  // The new space opens: a home page, a channel, and a Tickets tab with the saved board.
  await a.page.waitForURL((u) => /^\/s\/[0-9a-f-]{36}$/.test(u.pathname) && !u.pathname.includes(space));
  await expect(a.page.locator("h1.page-title, .page-title")).toContainText("Project");
  await expect(a.page.locator("#children")).toContainText("Home");
  await expect(a.page.locator("#children")).toContainText("general");
  await a.page.locator(".tabs .tab:has-text('Tickets')").click();
  await expect(a.page.locator(".viewbar")).toContainText("By priority");

  // The board works: a new ticket appears in its first column.
  await a.page.locator(".viewbar [data-new-ticket]").click();
  const panel = a.page.locator("#panel-root .panel");
  await panel.locator("textarea[data-row-title]").fill(`Kick-off ${run}`);
  await panel.locator("textarea[data-row-title]").press("Tab");
  await expect(a.page.locator("#board .ticket-card", { hasText: `Kick-off ${run}` })).toBeVisible();
  await expect(a.page.locator("#board .board-col").first().locator(".ticket-card")).toHaveCount(1);
  // The saved board of the template groups the tickets by their priority.
  await a.page.locator("#panel-root [aria-label='Close panel']").click();
  await a.page.locator(".viewbar a", { hasText: "By priority" }).click();
  await expect(a.page.locator("#board .board-col", { hasText: "normal" }).locator(".ticket-card")).toContainText(`Kick-off ${run}`);

  // The template itself took nothing of it.
  await a.page.goto("/templates");
  await expect(a.page.locator(".template-card__name")).toContainText(["CRM", "Decision record", "Inventory", "Meeting notes", "Project"]);
  await shot(a.page, "templates-page");
  await closeAll(a.ctx);
});

test("a table is saved as a template and two tables are made from it; a page is duplicated", async ({ browser }) => {
  const a = await session(browser, ADA);
  const headers = { Origin: baseURL() };
  const run = Date.now().toString(36);
  const table = await makeTable(a.page, `Leads ${run}`, [
    { name: "Amount", kind: "integer" },
  ]);
  await addRow(a.page, table, { Name: "First lead", Amount: 5 });

  // "Save as template" in the table's menu asks for a name and a description.
  await a.page.goto(`/t/${table.id}`);
  await a.page.locator(".topbar [aria-label^='More actions'], .page-header [data-menu-trigger][aria-label^='More']").first().click();
  await a.page.locator(".menu:not([hidden]) [data-save-template]").click();
  const dialog = a.page.locator("dialog[open][data-template-save]");
  await expect(dialog.locator("#template-save-name")).toHaveValue(`Leads ${run}`);
  await dialog.locator("#template-save-name").fill(`Lead list ${run}`);
  await dialog.locator("#template-save-description").fill("Leads with an amount");
  await shot(a.page, "template-save-dialog");
  await dialog.locator("button[type=submit]").click();

  // The page of the new template: its structure, and the form of its maker.
  await expect(a.page).toHaveURL(/\/templates\/[0-9a-f-]{36}$/);
  await expect(a.page.locator(".page-title")).toHaveText(`Lead list ${run}`);
  await expect(a.page.locator(".template-page__structure")).toContainText("Amount");
  await expect(a.page.locator("#template-description")).toHaveValue("Leads with an amount");
  await shot(a.page, "template-page");

  // Two tables from it, through the "+" of Home in the sidebar.
  const made: string[] = [];
  for (let i = 0; i < 2; i++) {
    await a.page.goto("/");
    const homeRow = a.page.locator(".tree-item", { has: a.page.locator(".tree-link:has-text('Home')") }).first();
    await homeRow.locator("> .tree-row").hover();
    await homeRow.locator("> .tree-row [aria-label^='Add inside']").click();
    await a.page.locator(".menu:not([hidden]) [data-from-template]").click();
    const card = a.page.locator("dialog[open] .template-card", { hasText: `Lead list ${run}` });
    await expect(card).toContainText("by ada");
    await card.locator("button[type=submit]").click();
    await expect(a.page).toHaveURL(/\/t\/[0-9a-f-]{36}$/);
    made.push(a.page.url().split("/").pop()!);
    // The columns are there, the row of the original is not.
    await expect(a.page.locator(".tabulator-col-title", { hasText: "Amount" })).toBeVisible();
    await expect(a.page.locator(".tabulator-row", { hasText: "First lead" })).toHaveCount(0);
  }
  expect(made[0]).not.toBe(made[1]);
  expect(made).not.toContain(table.id);

  // "Duplicate" on a page: the copy opens, named as one.
  const doc: string = (await (await a.page.request.post("/ui/nodes", { form: { container: table.home, facet: "document" }, headers })).json()).id;
  await a.page.request.post(`/ui/nodes/${doc}/rename`, { form: { title: `Notes ${run}` }, headers });
  await a.page.goto(`/d/${doc}`);
  await a.page.locator(".topbar [aria-label^='More actions'], .page-header [data-menu-trigger][aria-label^='More']").first().click();
  await a.page.locator(".menu:not([hidden]) [data-duplicate]").click();
  await expect(a.page).toHaveURL(new RegExp(`/d/(?!${doc})[0-9a-f-]{36}$`));
  await expect(a.page.locator("[data-title-field], .page-title").first()).toContainText(`Notes ${run} (copy)`);
  await closeAll(a.ctx);
});
