import { expect, test, type Locator, type Page } from "@playwright/test";
import { ADA, BOB, addRow, baseURL, closeAll, ensureUsers, makeTable, rowCells, session } from "./helpers";

test.beforeAll(ensureUsers);

const shot = async (page: Page, name: string) => {
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/${name}.png` });
};

/** Drags an element onto another with the mouse, as a person does. */
async function drag(page: Page, item: Locator, target: Locator) {
  await item.waitFor();
  const from = (await item.boundingBox())!;
  const to = (await target.boundingBox())!;
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(from.x + from.width / 2 + 10, from.y + from.height / 2 + 6, { steps: 4 });
  await page.mouse.move(to.x + to.width / 2, to.y + Math.min(to.height / 2, 40), { steps: 12 });
  await page.waitForTimeout(150);
  await page.mouse.up();
}

const now = new Date();
const day = (d: number) => `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(d).padStart(2, "0")}`;

async function orders(page: Page, title: string) {
  const t = await makeTable(page, title, [
    { name: "Amount", kind: "integer" },
    { name: "Kind", kind: "text" },
    { name: "Day", kind: "date" },
  ]);
  const ids: Record<string, string> = {};
  for (const [name, amount, kind, d] of [["Alpha", 10, "parts", 10], ["Bravo", 20, "parts", 11], ["Charlie", 30, "work", 11], ["Delta", 40, "work", 20]] as const) {
    ids[name] = await addRow(page, t, { Name: name, Amount: amount, Kind: kind, Day: day(d) });
  }
  return { t, ids };
}

/** Adds a saved view through the "+" of the view bar. */
async function addView(page: Page, name: string, renderer: string) {
  await page.locator(".viewbar [data-add-view]").click();
  const d = page.locator("dialog[open]");
  await d.locator("input[name=name]").fill(name);
  await d.locator(`.view-kind:has(input[value=${renderer}])`).click();
  await d.locator("button[type=submit]").click();
  await expect(page).toHaveURL(/view=[0-9a-f-]{36}/);
  await expect(page.locator(".viewbar .subtab[aria-current=page]")).toContainText(name);
}

const chartValues = (page: Page) => page.locator("[data-chart-table] tbody tr").evaluateAll((rows) => rows.map((r) => Array.from(r.children, (c) => c.textContent!.trim()).join(" ")));

test("a chart view on a table is saved, and a restricted row changes the other user's numbers, with the chip", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const { t, ids } = await orders(a.page, "Orders");

  await a.page.goto(`/t/${t.id}`);
  await expect(a.page.locator(".tabulator-row")).toHaveCount(4);
  await expect(a.page.locator(".viewbar .subtab[aria-current=page]")).toContainText("All rows");
  await addView(a.page, "Sum by kind", "chart");

  // A new chart counts rows by the first grouping column; change it to the sum of Amount.
  const view = a.page.locator(".view-host");
  await expect(view.locator("canvas")).toBeVisible();
  await expect.poll(() => chartValues(a.page)).toEqual(["parts 2", "work 2"]);
  await expect(a.page.locator("[data-view-save]")).toBeHidden();
  await view.locator("select[data-set=agg]").selectOption("sum");
  await expect.poll(() => chartValues(a.page)).toEqual(["parts 30", "work 70"]);
  await expect(view.locator(".chart-table thead")).toContainText("Sum of Amount");

  // The working state differs from the stored one: Save stores it.
  const save = a.page.locator("[data-view-save]");
  await expect(save).toBeVisible();
  await save.click();
  await expect(a.page.locator(".toast")).toContainText("View saved");
  await expect(save).toBeHidden();
  await a.page.reload();
  await expect.poll(() => chartValues(a.page)).toEqual(["parts 30", "work 70"]);
  await expect(a.page.locator("[data-view-save]")).toBeHidden();
  await shot(a.page, "chart");

  // Bob opens the same view: the same numbers, nothing hidden yet.
  await b.page.goto(a.page.url());
  await expect.poll(() => chartValues(b.page)).toEqual(["parts 30", "work 70"]);
  await expect(b.page.locator(".view-host [data-incomplete]")).toHaveCount(0);

  // Ada restricts Delta (40, work). Bob's sum changes without a reload and says so.
  const r = await a.page.request.post(`/ui/share/${ids.Delta}/restrict`, { headers: { Origin: baseURL() } });
  expect(r.status()).toBe(200);
  await expect.poll(() => chartValues(b.page)).toEqual(["parts 30", "work 30"]);
  await expect(b.page.locator(".view-host [data-incomplete]")).toBeVisible();
  await expect.poll(() => chartValues(a.page)).toEqual(["parts 30", "work 70"]);
  await expect(a.page.locator(".view-host [data-incomplete]")).toHaveCount(0);

  // The single number: 100 for Ada, 60 for Bob, who is told it may be incomplete.
  await a.page.locator(".view-host select[data-set=type]").selectOption("number");
  await expect(a.page.locator(".number-tile [data-value]")).toHaveText("100");
  await b.page.locator(".view-host select[data-set=type]").selectOption("number");
  await expect(b.page.locator(".number-tile [data-value]")).toHaveText("60");
  await expect(b.page.locator(".view-host [data-incomplete]")).toBeVisible();
  // Bob may edit the table, so he may save; a filter narrows his number further.
  await b.page.locator(".view-host [data-act=filter]").click();
  const pop = b.page.locator(".filter-popover");
  await pop.locator("select[name=col]").selectOption({ label: "Kind" });
  await pop.locator("select[name=op]").selectOption("equals");
  await pop.locator("input[name=value]").fill("parts");
  await pop.locator("button[type=submit]").click();
  await expect(b.page.locator(".number-tile [data-value]")).toHaveText("30");
  await expect(b.page.locator(".view-host .chip--filter")).toContainText("Kind");
  await shot(b.page, "chart-number");
  await closeAll(a.ctx, b.ctx);
});

test("a board by a column, a calendar and a filtered grid: dragging changes the value, views are saved, renamed and deleted", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const { t, ids } = await orders(a.page, "Deliveries");
  let dialogs = 0;
  a.page.on("dialog", (d) => {
    dialogs++;
    void d.dismiss();
  });

  // Board: grouped by the first column that can group, one column per value.
  await a.page.goto(`/t/${t.id}`);
  await addView(a.page, "By kind", "board");
  const col = (page: Page, key: string) => page.locator(`.board-col[data-group="${key}"]`);
  await expect(col(a.page, "parts").locator(".ticket-card")).toHaveCount(2);
  await expect(col(a.page, "work").locator(".ticket-card")).toHaveCount(2);
  await expect(a.page.locator(".board-col[data-nogroup] .ticket-card")).toHaveCount(0);
  await expect(a.page.locator(".view-footer .grid-count")).toHaveText("4 rows");
  await b.page.goto(a.page.url());
  await expect(col(b.page, "parts").locator(".ticket-card")).toHaveCount(2);

  // Dragging a card to another column changes the grouped value, for both.
  await drag(a.page, col(a.page, "parts").locator(".ticket-card", { hasText: "Alpha" }), col(a.page, "work").locator("[data-cards]"));
  await expect(col(a.page, "work").locator(".ticket-card")).toHaveCount(3);
  await expect(col(a.page, "parts").locator("[data-count]")).toHaveText("1");
  await expect.poll(async () => (await rowCells(a.page, t, ids.Alpha)).Kind).toBe("work");
  await expect(col(b.page, "work").locator(".ticket-card", { hasText: "Alpha" })).toHaveCount(1);
  // To the column without a value: the cell is emptied.
  await drag(a.page, col(a.page, "work").locator(".ticket-card", { hasText: "Alpha" }), a.page.locator(".board-col[data-nogroup] [data-cards]"));
  await expect(a.page.locator(".board-col[data-nogroup] .ticket-card")).toHaveCount(1);
  await expect.poll(async () => (await rowCells(a.page, t, ids.Alpha)).Kind).toBeNull();
  await shot(a.page, "table-board");
  // A card opens its row in the side panel.
  await col(a.page, "parts").locator(".ticket-card", { hasText: "Bravo" }).click();
  await expect(a.page.locator("#panel-root .panel textarea[data-row-title]")).toHaveValue("Bravo");
  await a.page.locator("#panel-root [data-close-panel]").first().click();

  // Calendar: this month by the date column; dragging an item changes its day.
  await addView(a.page, "Schedule", "calendar");
  const cell = (d: number) => a.page.locator(`.calendar-day[data-day="${day(d)}"]`);
  await expect(cell(10).locator(".calendar-item")).toHaveText(/Alpha/);
  await expect(cell(11).locator(".calendar-item")).toHaveCount(2);
  await expect(cell(20).locator(".calendar-item")).toHaveCount(1);
  await expect(a.page.locator(".calendar-day--today")).toHaveCount(1);
  await shot(a.page, "calendar");
  await drag(a.page, cell(10).locator(".calendar-item"), cell(15));
  await expect(cell(15).locator(".calendar-item")).toHaveText(/Alpha/);
  await expect.poll(async () => (await rowCells(a.page, t, ids.Alpha)).Day).toBe(day(15));
  await a.page.locator("[data-act=next]").click();
  await expect(a.page.locator(".calendar-item")).toHaveCount(0);
  await expect(a.page.locator(".view-footer")).toContainText("Nothing this month");
  await a.page.locator("[data-act=today]").click();
  await expect(a.page.locator(".calendar-item")).toHaveCount(4);
  expect(dialogs).toBe(0);

  // Grid: a filter is working state until it is saved.
  await addView(a.page, "Big ones", "grid");
  await expect(a.page.locator(".tabulator-row")).toHaveCount(4);
  await a.page.locator(".grid-toolbar [data-grid=filter]").click();
  const pop = a.page.locator(".filter-popover");
  await pop.locator("select[name=col]").selectOption({ label: "Amount" });
  await pop.locator("select[name=op]").selectOption(">");
  await pop.locator("input[name=value]").fill("15");
  await pop.locator("button[type=submit]").click();
  await expect(a.page.locator(".tabulator-row")).toHaveCount(3);
  await a.page.locator("[data-view-save]").click();
  await expect(a.page.locator(".toast").last()).toContainText("View saved");
  await a.page.reload();
  await expect(a.page.locator(".tabulator-row")).toHaveCount(3);
  await expect(a.page.locator(".grid-filters .chip--filter")).toContainText("Amount");
  // The built-in grid is untouched.
  await a.page.locator(".viewbar .subtab", { hasText: "All rows" }).click();
  await expect(a.page.locator(".tabulator-row")).toHaveCount(4);
  await expect(a.page.locator(".viewbar .subtab")).toHaveText(["All rows", "By kind", "Schedule", "Big ones"]);

  // Rename and delete.
  await a.page.locator(".viewbar .subtab", { hasText: "Big ones" }).click();
  await a.page.locator(".viewbar__actions [data-menu-trigger]").click();
  await a.page.locator("[data-view-rename]").click();
  const d = a.page.locator("dialog[open]");
  await d.locator("input[name=name]").fill("Over fifteen");
  await d.locator("button[type=submit]").click();
  await expect(a.page.locator(".viewbar .subtab[aria-current=page]")).toHaveText("Over fifteen");
  await a.page.locator(".viewbar__actions [data-menu-trigger]").click();
  await a.page.locator("[data-view-delete]").click();
  await a.page.locator("dialog[open] button[type=submit]").click();
  await expect(a.page.locator(".viewbar .subtab")).toHaveText(["All rows", "By kind", "Schedule"]);
  await expect(a.page.locator(".viewbar .subtab[aria-current=page]")).toHaveText("All rows");
  await closeAll(a.ctx, b.ctx);
});
