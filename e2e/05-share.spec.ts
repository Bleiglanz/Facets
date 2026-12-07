import { expect, test } from "@playwright/test";
import { ADA, BOB, baseURL, closeAll, ensureUsers, session } from "./helpers";

test.beforeAll(ensureUsers);

test("restricting a page hides it; restricting a row marks the table incomplete", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);

  await a.page.goto("/");
  await a.page.locator("#page .page-actions button:has-text('New document')").click();
  await a.page.waitForURL(/\/d\//);
  await a.page.keyboard.type("Private roadmap");
  const url = a.page.url();
  await a.page.waitForTimeout(800);

  await b.page.goto("/");
  await expect(b.page.locator("#children a:has-text('Private roadmap')")).toBeVisible();

  await a.page.locator("#page .topbar button:has-text('Share')").click();
  const dialog = a.page.locator("dialog[open]");
  await expect(dialog).toContainText("Inherits access");
  await dialog.locator("button:has-text('Restrict access')").click();
  await expect(dialog).toContainText("Restricted");
  await dialog.locator("button:has-text('Done')").click();

  // Gone for Bob without a reload (live update), and 404 when opened directly.
  await expect(b.page.locator("#children a:has-text('Private roadmap')")).toHaveCount(0);
  await expect(b.page.locator(".sidebar .tree-title:text-is('Private roadmap')")).toHaveCount(0);
  const r = await b.page.goto(url);
  expect(r!.status()).toBe(404);

  // A table of Ada's with two rows; Bob sees it complete.
  await a.page.goto("/");
  const headers = { Origin: baseURL() };
  const home = (await a.page.locator(".tree-link:has-text('Home')").first().getAttribute("href"))!.split("/").pop()!;
  const t = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "datatable" }, headers })).json()).id;
  await a.page.request.post(`/ui/nodes/${t}/rename`, { form: { title: "Hiring" }, headers });
  const schema = await (await a.page.request.get(`/api/tables/${t}/schema`)).json();
  const name = String(schema.columns[0].id);
  for (const n of ["Salary bands", "Open roles"]) {
    const r = await a.page.request.post(`/api/tables/${t}/rows`, { data: { [name]: n }, headers });
    expect(r.status()).toBe(201);
  }
  await b.page.goto(`/t/${t}`);
  await expect(b.page.locator(".tabulator-row")).toHaveCount(2);
  await expect(b.page.locator(".chip[data-incomplete]")).toHaveCount(0);

  await a.page.goto(`/t/${t}`);
  const row = a.page.locator(".tabulator-row").first();
  await row.hover();
  await row.locator(".grid-open").click();
  const panel = a.page.locator("#panel-root .panel");
  await expect(panel).toBeVisible();
  await panel.locator("button:has-text('Share')").click();
  await a.page.locator("dialog[open] button:has-text('Restrict access')").click();
  await expect(a.page.locator("dialog[open]")).toContainText("Restricted");
  await a.page.locator("dialog[open] button:has-text('Done')").click();

  await b.page.reload();
  await expect(b.page.locator(".chip[data-incomplete]").first()).toBeVisible();
  await expect(b.page.locator(".tabulator-row")).toHaveCount(1);
  await closeAll(a.ctx, b.ctx);
});
