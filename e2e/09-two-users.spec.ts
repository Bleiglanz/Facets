import { expect, test, type Page } from "@playwright/test";
import { ADA, BOB, addRow, baseURL, closeAll, ensureUsers, gridCell, makeTable, session, waitSaved } from "./helpers";

// What a single session could not prove in part 1 (implementation2.md section 3): two
// ordinary users, one changing things and the other watching.
// Two users in one document: 02-collab.spec.ts. Cell, new row and new column seen by the
// other user: 03-table.spec.ts.

test.beforeAll(ensureUsers);

const headers = { Origin: baseURL() };

async function newDocument(page: Page, title: string, text?: string) {
  await page.goto("/");
  await page.locator("#page .page-actions button:has-text('New document')").click();
  await page.waitForURL(/\/d\//);
  await expect(page.locator("textarea.page-title")).toBeFocused();
  await page.keyboard.type(title);
  if (text) {
    await page.keyboard.press("Enter");
    await expect(page.locator(".editor-host.is-ready .ProseMirror")).toBeFocused();
    await page.keyboard.type(text);
    await waitSaved(page);
  } else {
    await page.waitForTimeout(800);
  }
  return new URL(page.url()).pathname;
}

/** Opens Home in the sidebar tree, so that its pages are listed there. */
async function expandHome(page: Page) {
  const home = page.locator(".sidebar .tree-item", { has: page.locator(":scope > .tree-row .tree-title:text-is('Home')") }).first();
  await expect(home).toBeVisible();
  const toggle = home.locator(":scope > .tree-row .tree-toggle");
  if ((await home.getAttribute("aria-expanded")) !== "true") await toggle.click();
  await expect(home).toHaveAttribute("aria-expanded", "true");
}

async function restrict(page: Page) {
  const dialog = page.locator("dialog[open]");
  await dialog.locator("button:has-text('Restrict access')").click();
  await expect(dialog).toContainText("Restricted");
  await dialog.locator("button:has-text('Done')").click();
  await expect(dialog).toBeHidden();
}

async function paletteTitles(page: Page, q: string): Promise<string[]> {
  await page.keyboard.press("Control+k");
  const palette = page.locator("dialog.palette[open]");
  await expect(palette).toBeVisible();
  await palette.locator(".palette__input").fill(q);
  await expect(palette.locator(".palette__results")).not.toHaveAttribute("aria-busy", "true");
  await expect(palette.locator(".palette__section")).toHaveText(/Results|No results/);
  const titles = await palette.locator(".palette__item[href^='/d/'], .palette__item[href^='/t/'], .palette__item[href^='/s/']").locator(".palette__item-title").allTextContents();
  await page.keyboard.press("Escape");
  await expect(palette).toBeHidden();
  return titles;
}

async function searchTitles(page: Page, q: string): Promise<string[]> {
  await page.goto(`/search?q=${encodeURIComponent(q)}`);
  await expect(page.locator(".search-form")).toBeVisible();
  return page.locator(".search-hit .item-row__title").allTextContents();
}

test("a restricted page is invisible to an ordinary user in the tree, the search and the palette", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const url = await newDocument(a.page, "Zeppelin budget", "The quokka figures for next year.");

  // Before: Bob finds it everywhere, by title and by a word of its text.
  await b.page.goto("/");
  await expandHome(b.page);
  await expect(b.page.locator(".sidebar .tree-title:text-is('Zeppelin budget')")).toBeVisible();
  await expect(b.page.locator("#children a:has-text('Zeppelin budget')")).toBeVisible();
  expect(await paletteTitles(b.page, "Zeppelin")).toContain("Zeppelin budget");
  expect(await paletteTitles(b.page, "quokka")).toContain("Zeppelin budget");
  expect(await searchTitles(b.page, "quokka")).toContain("Zeppelin budget");
  await b.page.goto("/");
  await expandHome(b.page);
  await expect(b.page.locator(".sidebar .tree-title:text-is('Zeppelin budget')")).toBeVisible();

  await a.page.locator("#page .topbar button:has-text('Share')").click();
  await restrict(a.page);

  // After: gone from Bob's tree and page without a reload, and not found by anything.
  await expect(b.page.locator(".sidebar .tree-title:text-is('Zeppelin budget')")).toHaveCount(0);
  await expect(b.page.locator("#children a:has-text('Zeppelin budget')")).toHaveCount(0);
  expect(await paletteTitles(b.page, "Zeppelin")).toEqual([]);
  expect(await paletteTitles(b.page, "quokka")).toEqual([]);
  expect(await searchTitles(b.page, "Zeppelin")).toEqual([]);
  expect(await searchTitles(b.page, "quokka")).toEqual([]);
  await expect(b.page.locator(".empty__title")).toHaveText("No results");
  expect((await b.page.goto(url))!.status()).toBe(404);
  await b.page.goto("/");
  await expandHome(b.page);
  await expect(b.page.locator("#children")).toBeVisible();
  await expect(b.page.locator(".sidebar .tree-title:text-is('Zeppelin budget')")).toHaveCount(0);

  // Ada still finds her page.
  expect(await searchTitles(a.page, "quokka")).toContain("Zeppelin budget");
  expect(await paletteTitles(a.page, "Zeppelin")).toContain("Zeppelin budget");

  // Shared with Bob again, read only: back in his tree, and he cannot change it.
  await a.page.goto(url);
  await a.page.locator("#page .topbar button:has-text('Share')").click();
  const dialog = a.page.locator("dialog[open]");
  await dialog.locator("[data-share-search]").fill("bob");
  await dialog.locator(".share-suggest [data-principal]", { hasText: "bob" }).click();
  await dialog.locator("select[name=rights]").first().selectOption({ label: "Can view" });
  await dialog.locator("[data-share-submit]").click();
  await expect(dialog.locator(".share-entry", { hasText: "bob" })).toBeVisible();
  await expect(b.page.locator(".sidebar .tree-title:text-is('Zeppelin budget')")).toBeVisible();
  expect((await b.page.goto(url))!.status()).toBe(200);
  await expect(b.page.locator("textarea.page-title")).toHaveAttribute("readonly", "");
  await expect(b.page.locator(".editor-host.is-ready .ProseMirror")).toHaveAttribute("contenteditable", "false");
  await closeAll(a.ctx, b.ctx);
});

test("a restricted row marks the table as possibly incomplete for the other user", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const t = await makeTable(a.page, "Salaries");
  await addRow(a.page, t, { Name: "Engineering band" });
  const secret = await addRow(a.page, t, { Name: "Director band" });

  await b.page.goto(`/t/${t.id}`);
  await expect(b.page.locator(".tabulator-row")).toHaveCount(2);
  await expect(b.page.locator(".chip[data-incomplete]")).toHaveCount(0);

  await a.page.goto(`/t/${t.id}/r/${secret}`);
  await a.page.locator("#page .topbar button:has-text('Share')").click();
  await restrict(a.page);

  // Without a reload: the row leaves Bob's grid and the chip appears.
  await expect(b.page.locator(".tabulator-row")).toHaveCount(1);
  await expect(b.page.locator(".tabulator-row")).toContainText("Engineering band");
  await expect(b.page.locator(".chip[data-incomplete]").first()).toBeVisible();
  await expect(b.page.locator(".grid-count")).toHaveText("1 row");
  // And after one.
  await b.page.reload();
  await expect(b.page.locator(".tabulator-row")).toHaveCount(1);
  await expect(b.page.locator(".table-header__meta .chip[data-incomplete]")).toBeVisible();
  expect((await b.page.goto(`/t/${t.id}/r/${secret}`))!.status()).toBe(404);
  // Ada sees everything, without the chip.
  await a.page.goto(`/t/${t.id}`);
  await expect(a.page.locator(".tabulator-row")).toHaveCount(2);
  await expect(a.page.locator(".chip[data-incomplete]")).toHaveCount(0);
  await closeAll(a.ctx, b.ctx);
});

test("relation columns: link, follow, unlink, and a target the other user may not see", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const clients = await makeTable(a.page, "Clients");
  const acme = await addRow(a.page, clients, { Name: "Acme" });
  await addRow(a.page, clients, { Name: "Globex" });
  const projects = await makeTable(a.page, "Projects");
  await addRow(a.page, projects, { Name: "Website" });

  await a.page.goto(`/t/${projects.id}`);
  await b.page.goto(`/t/${projects.id}`);
  await expect(b.page.locator(".tabulator-row")).toHaveCount(1);

  // Ada adds the relation column in the dialog; Bob gets the column.
  await a.page.locator(".grid-add-col").click();
  const dialog = a.page.locator("dialog[open]");
  await dialog.locator("#col-name").fill("Client");
  await dialog.locator(".kind-option", { hasText: "Link to table" }).click();
  await dialog.locator("#col-target-q").fill("Clie");
  await dialog.locator(".target-option", { hasText: "Clients" }).click();
  await dialog.locator("button[type=submit]").click();
  await expect(dialog).toBeHidden();
  await expect(b.page.locator(".tabulator-col-title:has-text('Client')")).toBeVisible();
  const schema = await (await a.page.request.get(`/api/tables/${projects.id}/schema`)).json();
  const client: number = schema.columns.find((c: { name: string }) => c.name === "Client").id;

  // Link: search in the picker, choose with the keyboard.
  await gridCell(a.page, "Website", client).click();
  const picker = a.page.locator(".relation-popover");
  await expect(picker.locator(".relation-option")).toHaveCount(2);
  await picker.locator("input").fill("Acm");
  await expect(picker.locator(".relation-option")).toHaveCount(1);
  await a.page.keyboard.press("Enter");
  await expect(gridCell(a.page, "Website", client).locator(".chip")).toHaveText("Acme");
  // Bob sees the link without a reload, and can follow it.
  const bChip = gridCell(b.page, "Website", client).locator(".chip");
  await expect(bChip).toHaveText("Acme");
  await bChip.click();
  await b.page.waitForURL(new RegExp(`/t/${clients.id}/r/${acme}`));
  await expect(b.page.locator("textarea.page-title")).toHaveValue("Acme");

  // The target row restricted: Bob sees that there is a link, not what it is.
  await a.page.goto(`/t/${clients.id}/r/${acme}`);
  await a.page.locator("#page .topbar button:has-text('Share')").click();
  const share = a.page.locator("dialog[open]");
  await share.locator("button:has-text('Restrict access')").click();
  await expect(share).toContainText("Restricted");
  await share.locator("button:has-text('Done')").click();
  await b.page.goto(`/t/${projects.id}`);
  await expect(gridCell(b.page, "Website", client).locator(".chip")).toHaveText("No access");
  await expect(gridCell(b.page, "Website", client).locator("a")).toHaveCount(0);

  // Change the link to Globex, then remove it; Bob follows both.
  await a.page.goto(`/t/${projects.id}`);
  await gridCell(a.page, "Website", client).click();
  await picker.locator(".relation-option", { hasText: "Globex" }).click();
  await expect(gridCell(a.page, "Website", client).locator(".chip")).toHaveText("Globex");
  await expect(gridCell(b.page, "Website", client).locator(".chip")).toHaveText("Globex");
  await gridCell(a.page, "Website", client).click();
  await picker.locator(".relation-option", { hasText: "Remove link" }).click();
  await expect(gridCell(a.page, "Website", client).locator(".chip")).toHaveCount(0);
  await expect(gridCell(b.page, "Website", client).locator(".chip")).toHaveCount(0);
  await closeAll(a.ctx, b.ctx);
});

interface FilterValue {
  text?: string[];
  checked?: boolean;
  /** The title of a row to choose, or null to leave the choice empty. */
  row?: string | null;
}

async function addFilter(page: Page, column: string, op: string, value: FilterValue = {}) {
  await page.locator(".grid-toolbar [data-grid=filter]").click();
  const pop = page.locator(".filter-popover");
  await pop.locator("select[name=col]").selectOption({ label: column });
  await pop.locator("select[name=op]").selectOption(op);
  const inputs = pop.locator(".filter-popover__values input");
  for (const [i, v] of (value.text ?? []).entries()) await inputs.nth(i).fill(v);
  if (value.text?.length) {
    // Enter in the last value applies the filter.
    await inputs.nth(value.text.length - 1).press("Enter");
    await expect(pop).toHaveCount(0);
    return;
  }
  if (value.checked !== undefined) await pop.locator("select[name=value]").selectOption(String(value.checked));
  if (value.row) {
    await pop.locator("[data-pick]").click();
    // Several rows can be named: the picker stays open until "Done".
    await page.locator(".relation-popover .relation-option", { hasText: value.row }).click();
    await page.locator(".relation-popover [data-done]").click();
  }
  await pop.locator("button[type=submit]").click();
  await expect(pop).toHaveCount(0);
}

async function clearFilters(page: Page) {
  while (await page.locator("[data-unfilter]").count()) await page.locator("[data-unfilter]").first().click();
}

/** Applies one filter and compares the titles of the rows that remain. */
async function expectFiltered(page: Page, column: string, op: string, value: FilterValue, titles: string[]) {
  await clearFilters(page);
  await addFilter(page, column, op, value);
  const what = `${column} ${op} ${JSON.stringify(value)}`;
  await expect
    .poll(async () => (await page.locator(".tabulator-row .grid-primary__title").allTextContents()).sort(), { message: what })
    .toEqual([...titles].sort());
  await expect(page.locator(".grid-count"), what).toHaveText(titles.length === 1 ? "1 row" : `${titles.length} rows`);
}

test("every filter type narrows the rows, for the owner and for a reader", async ({ browser }) => {
  test.setTimeout(240_000);
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const suppliers = await makeTable(a.page, "Suppliers");
  const acme = await addRow(a.page, suppliers, { Name: "Acme" });
  const globex = await addRow(a.page, suppliers, { Name: "Globex" });
  const t = await makeTable(a.page, "Inventory", [
    { name: "Qty", kind: "integer" },
    { name: "Price", kind: "numeric" },
    { name: "In stock", kind: "boolean" },
    { name: "Arrived", kind: "date" },
    { name: "Checked", kind: "timestamp" },
    { name: "Notes", kind: "richtext" },
    { name: "Supplier", kind: "relation", target: suppliers.id },
  ]);
  await addRow(a.page, t, { Name: "Bolt", Qty: 10, Price: 0.5, "In stock": true, Arrived: "2026-01-10", Checked: "2026-01-10T08:00:00Z", Supplier: acme });
  await addRow(a.page, t, { Name: "Nut", Qty: 25, Price: 0.25, "In stock": false, Arrived: "2026-02-15", Checked: "2026-02-15T12:00:00Z", Supplier: globex });
  await addRow(a.page, t, { Name: "Washer", Qty: 40, Price: 1.75, "In stock": true, Arrived: "2026-03-20", Checked: "2026-03-20T18:00:00Z" });
  await addRow(a.page, t, { Qty: 5, Price: 3, "In stock": false });
  const all = ["Bolt", "Nut", "Washer", "Untitled"];

  await a.page.goto(`/t/${t.id}`);
  await expect(a.page.locator(".tabulator-row")).toHaveCount(4);
  const p = a.page;

  // Text.
  await expectFiltered(p, "Name", "contains", { text: ["ut"] }, ["Nut"]);
  await expectFiltered(p, "Name", "equals", { text: ["Bolt"] }, ["Bolt"]);
  await expectFiltered(p, "Name", "empty", {}, ["Untitled"]);
  // Whole number.
  await expectFiltered(p, "Qty", "=", { text: ["25"] }, ["Nut"]);
  await expectFiltered(p, "Qty", "<", { text: ["8"] }, ["Untitled"]);
  await expectFiltered(p, "Qty", ">", { text: ["30"] }, ["Washer"]);
  await expectFiltered(p, "Qty", "between", { text: ["8", "30"] }, ["Bolt", "Nut"]);
  // Number.
  await expectFiltered(p, "Price", "=", { text: ["0.5"] }, ["Bolt"]);
  await expectFiltered(p, "Price", "<", { text: ["0.4"] }, ["Nut"]);
  await expectFiltered(p, "Price", ">", { text: ["1"] }, ["Washer", "Untitled"]);
  await expectFiltered(p, "Price", "between", { text: ["0.2", "0.6"] }, ["Bolt", "Nut"]);
  // Checkbox.
  await expectFiltered(p, "In stock", "is", { checked: true }, ["Bolt", "Washer"]);
  await expectFiltered(p, "In stock", "is", { checked: false }, ["Nut", "Untitled"]);
  // Date.
  await expectFiltered(p, "Arrived", "=", { text: ["2026-02-15"] }, ["Nut"]);
  await expectFiltered(p, "Arrived", "<", { text: ["2026-02-01"] }, ["Bolt"]);
  await expectFiltered(p, "Arrived", ">", { text: ["2026-03-01"] }, ["Washer"]);
  await expectFiltered(p, "Arrived", "between", { text: ["2026-01-05", "2026-02-20"] }, ["Bolt", "Nut"]);
  // Date and time.
  await expectFiltered(p, "Checked", "<", { text: ["2026-02-01 00:00"] }, ["Bolt"]);
  await expectFiltered(p, "Checked", ">", { text: ["2026-03-01 00:00"] }, ["Washer"]);
  await expectFiltered(p, "Checked", "between", { text: ["2026-02-01 00:00", "2026-03-01 00:00"] }, ["Nut"]);
  // Rich text (nothing has been written in it).
  await expectFiltered(p, "Notes", "empty", {}, all);
  await expectFiltered(p, "Notes", "contains", { text: ["anything"] }, []);
  await expect(p.locator(".grid-empty .empty__title")).toHaveText("No matching rows");
  // Relation: a chosen row, and no row.
  await expectFiltered(p, "Supplier", "contains_any", { row: "Acme" }, ["Bolt"]);
  await expectFiltered(p, "Supplier", "contains_all", { row: "Globex" }, ["Nut"]);
  await expectFiltered(p, "Supplier", "is_empty", {}, ["Washer", "Untitled"]);

  // Two filters narrow together; removing them brings every row back.
  await clearFilters(p);
  await addFilter(p, "In stock", "is", { checked: true });
  await addFilter(p, "Qty", ">", { text: ["20"] });
  await expect(p.locator(".chip--filter")).toHaveCount(2);
  await expect.poll(async () => p.locator(".tabulator-row .grid-primary__title").allTextContents()).toEqual(["Washer"]);
  await clearFilters(p);
  await expect(p.locator(".tabulator-row")).toHaveCount(4);
  // A date that is not one is refused in the popover.
  await p.locator(".grid-toolbar [data-grid=filter]").click();
  const pop = p.locator(".filter-popover");
  await pop.locator("select[name=col]").selectOption({ label: "Arrived" });
  await pop.locator(".filter-popover__values input").fill("next week");
  await pop.locator("button[type=submit]").click();
  await expect(pop.locator(".filter-popover__values input")).toHaveAttribute("aria-invalid", "true");
  await pop.locator("[data-cancel]").click();

  // Bob only reads the table; filters are his own view of it.
  await b.page.goto(`/t/${t.id}`);
  await expect(b.page.locator(".tabulator-row")).toHaveCount(4);
  await expectFiltered(b.page, "Qty", "between", { text: ["8", "30"] }, ["Bolt", "Nut"]);
  await expectFiltered(b.page, "Supplier", "contains_any", { row: "Globex" }, ["Nut"]);
  await expectFiltered(b.page, "Arrived", ">", { text: ["2026-03-01"] }, ["Washer"]);
  await expect(a.page.locator(".tabulator-row")).toHaveCount(4);
  await closeAll(a.ctx, b.ctx);
});

test("a column renamed or dropped by one user changes for the other", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const t = await makeTable(a.page, "Roadmap", [
    { name: "Owner", kind: "text" },
    { name: "Effort", kind: "integer" },
  ]);
  await addRow(a.page, t, { Name: "Search", Owner: "ada", Effort: 3 });
  await a.page.goto(`/t/${t.id}`);
  await b.page.goto(`/t/${t.id}`);
  const bTitles = b.page.locator(".tabulator-col-title .grid-th__name");
  await expect(bTitles).toHaveText(["Name", "Owner", "Effort"]);
  const dialog = a.page.locator("dialog[open]");

  // Rename.
  await a.page.locator(".tabulator-col", { hasText: "Owner" }).locator(".grid-th__menu").click();
  await a.page.locator(".menu.is-open .menu-item:has-text('Rename')").click();
  await dialog.locator("#col-rename").fill("Lead");
  await dialog.locator("button[type=submit]").click();
  await expect(dialog).toBeHidden();
  await expect(a.page.locator(".tabulator-col-title .grid-th__name")).toHaveText(["Name", "Lead", "Effort"]);
  await expect(bTitles).toHaveText(["Name", "Lead", "Effort"]);
  // The values stay with the column.
  await expect(gridCell(b.page, "Search", t.cols.Owner)).toHaveText("ada");
  await expect(b.page.locator(".table-header__meta")).toContainText("3 columns");

  // Drop.
  await a.page.locator(".tabulator-col", { hasText: "Effort" }).locator(".grid-th__menu").click();
  await a.page.locator(".menu.is-open .menu-item:has-text('Delete column')").click();
  await dialog.locator("button[type=submit]").click();
  await expect(dialog).toBeHidden();
  await expect(a.page.locator(".tabulator-col-title .grid-th__name")).toHaveText(["Name", "Lead"]);
  await expect(bTitles).toHaveText(["Name", "Lead"]);
  await expect(b.page.locator(".table-header__meta")).toContainText("2 columns");
  await expect(gridCell(b.page, "Search", t.cols.Owner)).toHaveText("ada");
  // After a reload both still agree.
  await b.page.reload();
  await expect(bTitles).toHaveText(["Name", "Lead"]);
  // Bob, who only writes rows, has no rename or delete in the column menu, and the API refuses.
  await b.page.locator(".tabulator-col", { hasText: "Lead" }).locator(".grid-th__menu").click();
  await expect(b.page.locator(".menu.is-open .menu-item:has-text('Sort ascending')")).toBeVisible();
  await expect(b.page.locator(".menu.is-open .menu-item:has-text('Rename')")).toHaveCount(0);
  await expect(b.page.locator(".menu.is-open .menu-item:has-text('Delete column')")).toHaveCount(0);
  const refused = await b.page.request.delete(`/api/columns/${t.cols.Owner}`, { headers });
  expect(refused.status()).toBe(403);
  await closeAll(a.ctx, b.ctx);
});

test("a page moved, deleted and restored by one user follows for the other", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const shelfUrl = await newDocument(a.page, "Archive shelf");
  const pageUrl = await newDocument(a.page, "Travelling page");

  await b.page.goto("/");
  const bHome = b.page.locator("#children");
  await expect(bHome.locator("a:has-text('Travelling page')")).toBeVisible();
  await expect(bHome.locator("a:has-text('Archive shelf')")).toBeVisible();

  // Move it into the other document.
  await a.page.locator("#page .topbar button[aria-label='More actions']").click();
  await a.page.locator(".menu.is-open .menu-item:has-text('Move to')").click();
  const dialog = a.page.locator("dialog[open]");
  await dialog.locator("[data-picker-filter]").fill("Archive");
  await dialog.locator(".picker-row", { hasText: "Archive shelf" }).click();
  await expect(dialog).toBeHidden();
  await expect(a.page.locator(".breadcrumb")).toContainText("Archive shelf");
  // Bob: no longer listed in Home; in the tree it is inside the shelf.
  await expect(bHome.locator("a:has-text('Travelling page')")).toHaveCount(0);
  await expect(bHome.locator("a:has-text('Archive shelf')")).toBeVisible();
  await expandHome(b.page);
  const shelf = b.page.locator(".sidebar .tree-item", { has: b.page.locator(":scope > .tree-row .tree-title:text-is('Archive shelf')") }).first();
  const inShelf = shelf.locator(".tree-children .tree-title:text-is('Travelling page')");
  // Opens the shelf in the tree; retried, because a live refresh may re-render the tree
  // between looking at it and clicking.
  const openShelf = () =>
    expect(async () => {
      if (!(await inShelf.isVisible()) && (await shelf.getAttribute("aria-expanded")) !== "true") {
        await shelf.locator(":scope > .tree-row .tree-toggle").click({ timeout: 1_000 });
      }
      await expect(inShelf).toBeVisible({ timeout: 1_500 });
    }).toPass({ timeout: 15_000 });
  await openShelf();
  expect(shelfUrl).not.toBe(pageUrl);

  // Delete: gone for Bob without a reload, and 404 by its address.
  await a.page.locator("#page .topbar button[aria-label='More actions']").click();
  await a.page.locator(".menu.is-open .menu-item:has-text('Delete')").click();
  await expect(a.page.locator(".toast", { hasText: "Moved to Trash" })).toBeVisible();
  await expect(b.page.locator(".sidebar .tree-title:text-is('Travelling page')")).toHaveCount(0);
  expect((await b.page.request.get(pageUrl)).status()).toBe(404);

  // Restore from the trash: back for Bob, in the place it was deleted from. Bob's tree just
  // changed, so his event stream is reopened for the new set of containers; an event sent
  // in that moment is not delivered (known since part 1; see the final report of part 4).
  await b.page.waitForTimeout(600);
  await a.page.goto("/trash");
  const item = a.page.locator("#trash-list li", { hasText: "Travelling page" });
  await item.locator("[data-action=restore]").click();
  await expect(item).toHaveCount(0);
  // The shelf, empty in between, can be opened again and holds the page.
  await expect(shelf).toHaveAttribute("aria-expanded", /true|false/);
  await openShelf();
  expect((await b.page.request.get(pageUrl)).status()).toBe(200);
  await b.page.goto(pageUrl);
  await expect(b.page.locator("textarea.page-title")).toHaveValue("Travelling page");
  await expect(b.page.locator(".breadcrumb")).toContainText("Archive shelf");

  // A table row: deleted by Ada it leaves Bob's grid; restored it is back.
  const t = await makeTable(a.page, "Errands");
  const row = await addRow(a.page, t, { Name: "Post office" });
  await addRow(a.page, t, { Name: "Bakery" });
  await b.page.goto(`/t/${t.id}`);
  await expect(b.page.locator(".tabulator-row")).toHaveCount(2);
  // The page's event stream opens just after the page; give it that moment.
  await b.page.waitForTimeout(1_000);
  expect((await a.page.request.delete(`/api/tables/${t.id}/rows/${row}`, { headers })).status()).toBe(204);
  await expect(b.page.locator(".tabulator-row")).toHaveCount(1);
  await expect(b.page.locator(".grid-count")).toHaveText("1 row");
  expect((await a.page.request.post(`/ui/nodes/${row}/restore`, { headers })).status()).toBe(200);
  await expect(b.page.locator(".tabulator-row")).toHaveCount(2);
  await expect(b.page.locator(".tabulator-row", { hasText: "Post office" })).toBeVisible();
  await closeAll(a.ctx, b.ctx);
});
