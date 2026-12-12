// Schema v2 (implementation4.md, step 0): select columns with coloured options, relation
// cells with several ordered targets, and manual order in the tree and on boards.
import { expect, test, type Locator, type Page } from "@playwright/test";
import { ADA, BOB, addRow, baseURL, closeAll, ensureUsers, gridCell, makeTable, rowCells, session } from "./helpers";

test.beforeAll(ensureUsers);

const shot = async (page: Page, name: string) => {
  if (!process.env.SHOTS) return;
  // A dialog that is still fading in would be photographed half transparent.
  await page.evaluate(() => Promise.all(document.getAnimations().map((x) => x.finished.catch(() => null))));
  await page.screenshot({ path: `${process.env.SHOTS}/${name}.png` });
};

/** Drags an element onto another with the mouse, as a person does; `low` drops below its middle. */
async function drag(page: Page, item: Locator, target: Locator, low = false) {
  await item.waitFor();
  const from = (await item.boundingBox())!;
  const to = (await target.boundingBox())!;
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(from.x + from.width / 2 + 10, from.y + from.height / 2 + 6, { steps: 4 });
  await page.mouse.move(to.x + to.width / 2, to.y + (low ? to.height - 4 : Math.min(to.height / 2, 40)), { steps: 12 });
  await page.waitForTimeout(150);
  await page.mouse.up();
}

/** Clicks a grid cell at its right end, where no chip stands. */
async function beside(cell: Locator) {
  const box = (await cell.boundingBox())!;
  await cell.click({ position: { x: box.width - 6, y: box.height / 2 } });
}

const schemaOf = async (page: Page, table: string) => (await page.request.get(`/api/tables/${table}/schema`)).json();

test("a select column: options with colours in the dialog, chips in the grid, the options edited later", async ({ browser }) => {
  const a = await session(browser, ADA);
  const run = Date.now().toString(36);
  const t = await makeTable(a.page, `Deals ${run}`);
  await addRow(a.page, t, { Name: "Deal 1" });
  await addRow(a.page, t, { Name: "Deal 2" });
  await a.page.goto(`/t/${t.id}`);

  // "Select" is one of the column types; its options are entered with the column.
  await a.page.locator("button[aria-label='Add a column']").click();
  const dialog = a.page.locator("dialog[open]");
  await dialog.locator("#col-name").fill("Stage");
  await dialog.locator(".kind-option:has-text('Select')").click();
  const labels = dialog.locator(".option-row__label");
  await expect(labels).toHaveCount(2);
  await labels.nth(0).fill("Lead");
  await labels.nth(1).fill("Won");
  // Enter in the last option adds the next one.
  await labels.nth(1).press("Enter");
  await expect(labels).toHaveCount(3);
  await labels.nth(2).fill("Lost");
  // Its colour: red.
  await dialog.locator(".option-row").nth(2).locator(".swatch[data-color=red]").click();
  await expect(dialog.locator(".option-row").nth(2).locator(".swatch[data-color=red]")).toHaveAttribute("aria-checked", "true");
  await shot(a.page, "column-select-dialog");
  await dialog.locator("button[type=submit]").click();
  await expect(dialog).toHaveCount(0);
  const stage = (await schemaOf(a.page, t.id)).columns.find((c: { name: string }) => c.name === "Stage");
  expect(stage.kind).toBe("choice");
  expect(stage.choices.map((c: { label: string; color: string }) => [c.label, c.color])).toEqual([
    ["Lead", "gray"],
    ["Won", "blue"],
    ["Lost", "red"],
  ]);
  t.cols["Stage"] = stage.id;

  // The cell opens a dropdown of the options as chips, with "Empty"; the keyboard picks.
  const cell = gridCell(a.page, "Deal 1", stage.id);
  await cell.click();
  const options = a.page.locator(".choice-popover .choice-option");
  await expect(options).toHaveText(["Empty", "Lead", "Won", "Lost"]);
  await shot(a.page, "grid-select-open");
  await a.page.keyboard.press("ArrowDown");
  await a.page.keyboard.press("ArrowDown");
  await a.page.keyboard.press("Enter");
  await expect(cell.locator(".chip--tag")).toHaveText("Won");
  await expect(cell.locator(".chip--tag")).toHaveAttribute("data-color", "blue");
  await gridCell(a.page, "Deal 2", stage.id).click();
  await options.filter({ hasText: "Lost" }).click();
  await expect(gridCell(a.page, "Deal 2", stage.id).locator(".chip--tag")).toHaveAttribute("data-color", "red");
  await expect.poll(async () => Object.values(await rowCells(a.page, t, (await a.page.request.get(`/api/tables/${t.id}/rows`).then((r) => r.json())).data[0].id)).includes(stage.choices[1].id)).toBe(true);

  // Escape leaves the cell as it was.
  await cell.click();
  await expect(options.first()).toBeVisible();
  await a.page.keyboard.press("Escape");
  await expect(a.page.locator(".choice-popover")).toHaveCount(0);
  await expect(cell.locator(".chip--tag")).toHaveText("Won");

  // A filter by the option.
  await a.page.locator(".tabulator-col", { hasText: "Stage" }).locator(".grid-th__menu").click();
  await a.page.locator(".menu-item:has-text('Filter')").click();
  const pop = a.page.locator(".filter-popover");
  await expect(pop.locator("select[name=op] option")).toHaveText(["is", "is not", "is empty"]);
  await pop.locator("select[name=value]").selectOption({ label: "Lost" });
  await pop.locator("button[type=submit]").click();
  await expect(a.page.locator(".grid-filters .chip--filter")).toContainText("Lost");
  await expect(a.page.locator(".tabulator-row")).toHaveCount(1);
  await expect(a.page.locator(".tabulator-row")).toContainText("Deal 2");
  await a.page.locator(".grid-filters [data-unfilter]").click();
  await expect(a.page.locator(".tabulator-row")).toHaveCount(2);

  // "Edit options" in the column's menu: rename, add, reorder with the keyboard; an option
  // that rows hold cannot be removed, and the message says how many hold it.
  await a.page.locator(".tabulator-col", { hasText: "Stage" }).locator(".grid-th__menu").click();
  await a.page.locator(".menu-item:has-text('Edit options')").click();
  const editor = a.page.locator("dialog[open] .options-editor");
  await expect(editor.locator(".option-row__label")).toHaveCount(3);
  await editor.locator(".option-row__label").nth(1).fill("Closed won");
  await editor.locator(".option-row__label").nth(1).press("Tab");
  await editor.locator("[data-add]").click();
  await expect(editor.locator(".option-row__label")).toHaveCount(4);
  await expect(editor.locator(".option-row__label").nth(3)).toHaveValue("Option 4");
  await editor.locator(".option-row__grip").nth(3).focus();
  await a.page.keyboard.press("Alt+ArrowUp");
  await expect(editor.locator(".option-row__label").nth(2)).toHaveValue("Option 4");
  await editor.locator(".option-row").nth(3).locator(".option-row__remove").click();
  await expect(a.page.locator(".toast")).toContainText("in use by 1 row");
  await expect(editor.locator(".option-row__label")).toHaveCount(4);
  await shot(a.page, "options-dialog");
  await editor.locator(".option-row").nth(2).locator(".option-row__remove").click();
  await expect(editor.locator(".option-row__label")).toHaveCount(3);
  await a.page.locator("dialog[open] .dialog__footer [data-close]").click();
  await expect(a.page.locator("dialog[open]")).toHaveCount(0);
  // The grid shows the new name on the same rows.
  await expect(gridCell(a.page, "Deal 1", stage.id).locator(".chip--tag")).toHaveText("Closed won");
  const after = (await schemaOf(a.page, t.id)).columns.find((c: { name: string }) => c.name === "Stage");
  expect(after.choices.map((c: { label: string }) => c.label)).toEqual(["Lead", "Closed won", "Lost"]);

  // The row page has the same dropdown.
  await a.page.locator(".tabulator-row", { hasText: "Deal 1" }).locator(".grid-open").click();
  const panel = a.page.locator("#panel-root .panel");
  const prop = panel.locator(`.props .prop-name:has-text("Stage") + .prop-value`);
  await expect(prop.locator(".chip--tag")).toHaveText("Closed won");
  await prop.locator(".choice-picker__value").click();
  await a.page.locator(".choice-popover .choice-option", { hasText: "Empty" }).click();
  await expect(prop).toContainText("Empty");
  await expect(gridCell(a.page, "Deal 1", stage.id).locator(".chip--tag")).toHaveCount(0);
  await closeAll(a.ctx);
});

test("a relation with several targets: chips are added, reordered, removed, and a single one stays single", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const run = Date.now().toString(36);
  const people = await makeTable(a.page, `Crew ${run}`);
  for (const n of ["Ann", "Ben", "Cho"]) await addRow(a.page, people, { Name: n });
  const t = await makeTable(a.page, `Jobs ${run}`, [{ name: "Lead", kind: "relation", target: people.id }]);
  const row = await addRow(a.page, t, { Name: "Job 1" });
  await a.page.goto(`/t/${t.id}`);
  await b.page.goto(`/t/${t.id}`);

  // "More than one" in the dialog of a relation column.
  await a.page.locator("button[aria-label='Add a column']").click();
  const dialog = a.page.locator("dialog[open]");
  await dialog.locator("#col-name").fill("Helpers");
  await dialog.locator(".kind-option:has-text('Link to table')").click();
  await expect(dialog.locator("[data-multi-field]")).toBeVisible();
  await dialog.locator("#col-target-q").fill(`Crew ${run}`);
  await dialog.locator(".target-option", { hasText: `Crew ${run}` }).click();
  await dialog.locator("input[name=multi]").check();
  await shot(a.page, "column-relation-multi-dialog");
  await dialog.locator("button[type=submit]").click();
  await expect(dialog).toHaveCount(0);
  const helpers = (await schemaOf(a.page, t.id)).columns.find((c: { name: string }) => c.name === "Helpers");
  expect(helpers.multi).toBe(true);
  t.cols["Helpers"] = helpers.id;

  // The picker stays open while rows are chosen; they stand as chips in the order chosen.
  const cell = gridCell(a.page, "Job 1", helpers.id);
  await cell.click();
  const pop = a.page.locator(".relation-popover");
  await pop.locator(".relation-option", { hasText: "Cho" }).click();
  await pop.locator(".relation-option", { hasText: "Ann" }).click();
  await pop.locator(".relation-option", { hasText: "Ben" }).click();
  const picked = pop.locator(".chip--picked .chip__label");
  await expect(picked).toHaveText(["Cho", "Ann", "Ben"]);
  await expect(pop.locator(".relation-option.is-selected")).toHaveCount(3);
  // Reordered with the keyboard: Alt and the arrow keys move the focused chip.
  await pop.locator(".chip--picked", { hasText: "Ben" }).focus();
  await a.page.keyboard.press("Alt+ArrowLeft");
  await a.page.keyboard.press("Alt+ArrowLeft");
  await expect(picked).toHaveText(["Ben", "Cho", "Ann"]);
  // Removed with the keyboard and by the row in the list.
  await pop.locator(".chip--picked", { hasText: "Cho" }).focus();
  await a.page.keyboard.press("Delete");
  await expect(picked).toHaveText(["Ben", "Ann"]);
  await shot(a.page, "relation-multi-picker");
  await pop.locator("[data-done]").click();
  await expect(pop).toHaveCount(0);
  await expect(cell.locator(".chip")).toHaveText(["Ben", "Ann"]);
  // The other user sees the cell without reloading, in the same order.
  await expect(gridCell(b.page, "Job 1", helpers.id).locator(".chip")).toHaveText(["Ben", "Ann"]);
  expect(((await rowCells(a.page, t, row))["Helpers"] as { title: string }[]).map((x) => x.title)).toEqual(["Ben", "Ann"]);

  // Escape discards what was changed in the picker. (The chips are links to their rows:
  // the cell is opened beside them.)
  await beside(cell);
  await pop.locator(".relation-option", { hasText: "Cho" }).click();
  await expect(picked).toHaveCount(3);
  await a.page.keyboard.press("Escape");
  await expect(pop).toHaveCount(0);
  await expect(cell.locator(".chip")).toHaveText(["Ben", "Ann"]);

  // A relation for one target: choosing closes the picker and replaces the target.
  const lead = gridCell(a.page, "Job 1", t.cols["Lead"]);
  await lead.click();
  await expect(pop.locator(".chip--picked")).toHaveCount(0);
  await pop.locator(".relation-option", { hasText: "Ann" }).click();
  await expect(pop).toHaveCount(0);
  await expect(lead.locator(".chip")).toHaveText(["Ann"]);
  await beside(lead);
  await pop.locator(".relation-option", { hasText: "Cho" }).click();
  await expect(lead.locator(".chip")).toHaveText(["Cho"]);

  // The row page: chips that link to their rows, and the same picker.
  await a.page.goto(`/t/${t.id}/r/${row}`);
  const prop = a.page.locator(`.props .prop-name:has-text("Helpers") + .prop-value`);
  await expect(prop.locator(".relation-picker__chips .chip")).toHaveText(["Ben", "Ann"]);
  await prop.locator(".relation-picker__value").click();
  await pop.locator(".chip--picked", { hasText: "Ben" }).locator(".chip__remove").click();
  await pop.locator(".relation-option", { hasText: "Cho" }).click();
  await pop.locator("[data-done]").click();
  await expect(prop.locator(".relation-picker__chips .chip")).toHaveText(["Ann", "Cho"]);
  await shot(a.page, "row-relation-multi");
  await prop.locator(".relation-picker__chips .chip", { hasText: "Cho" }).click();
  await expect(a.page).toHaveURL(new RegExp(`/t/${people.id}/r/`));

  // A filter: rows whose cell contains any of the rows named.
  await a.page.goto(`/t/${t.id}`);
  await addRow(a.page, t, { Name: "Job 2" });
  await a.page.locator(".tabulator-col", { hasText: "Helpers" }).locator(".grid-th__menu").click();
  await a.page.locator(".menu-item:has-text('Filter')").click();
  const filter = a.page.locator(".filter-popover");
  await expect(filter.locator("select[name=op] option")).toHaveText(["contains any of", "contains all of", "is empty"]);
  await filter.locator("[data-pick]").click();
  await pop.locator(".relation-option", { hasText: "Cho" }).click();
  await pop.locator("[data-done]").click();
  await expect(filter.locator("[data-pick]")).toHaveText("Cho");
  await filter.locator("button[type=submit]").click();
  await expect(a.page.locator(".grid-filters .chip--filter")).toContainText("contains any of");
  await expect(a.page.locator(".tabulator-row")).toHaveCount(1);
  await expect(a.page.locator(".tabulator-row")).toContainText("Job 1");
  await closeAll(a.ctx, b.ctx);
});

test("a board grouped by a select column: dragging sets the option, and cards keep the order they are dragged into", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const run = Date.now().toString(36);
  const t = await makeTable(a.page, `Pipeline ${run}`, [
    { name: "Stage", kind: "choice", choices: [{ label: "Todo" }, { label: "Doing", color: "amber" }, { label: "Done", color: "green" }] },
  ]);
  const stage = (await schemaOf(a.page, t.id)).columns.find((c: { name: string }) => c.name === "Stage");
  const [todo, doing, done] = stage.choices.map((c: { id: number }) => c.id);
  for (const n of ["One", "Two", "Three"]) await addRow(a.page, t, { Name: n, Stage: todo });
  await addRow(a.page, t, { Name: "Four", Stage: doing });

  // A new board of this table groups by the select column, without being told.
  await a.page.goto(`/t/${t.id}`);
  await a.page.locator(".viewbar [data-add-view]").click();
  const d = a.page.locator("dialog[open]");
  await d.locator("input[name=name]").fill("Board");
  await d.locator(".view-kind:has(input[value=board])").click();
  await d.locator("button[type=submit]").click();
  await expect(a.page).toHaveURL(/view=[0-9a-f-]{36}/);
  const col = (page: Page, key: number | "") => page.locator(`.board-col[data-group="${key}"]`);
  const titles = (page: Page, key: number) => col(page, key).locator(".ticket-card__title");
  // The columns: none, then the options in their order, each headed by its chip.
  await expect(a.page.locator(".board-col .board-col__head")).toContainText(["No stage", "Todo", "Doing", "Done"]);
  await expect(col(a.page, doing).locator(".board-col__head .chip--tag")).toHaveAttribute("data-color", "amber");
  await expect(titles(a.page, todo)).toHaveText(["One", "Two", "Three"]);
  await b.page.goto(a.page.url());
  await expect(titles(b.page, todo)).toHaveText(["One", "Two", "Three"]);

  // Within a column: "Three" is dragged above "One". The order holds after a reload and
  // for the other user.
  await drag(a.page, col(a.page, todo).locator(".ticket-card", { hasText: "Three" }), col(a.page, todo).locator(".ticket-card", { hasText: "One" }));
  await expect(titles(a.page, todo)).toHaveText(["Three", "One", "Two"]);
  await expect(titles(b.page, todo)).toHaveText(["Three", "One", "Two"]);
  await a.page.reload();
  await expect(titles(a.page, todo)).toHaveText(["Three", "One", "Two"]);
  await shot(a.page, "board-select");

  // To another column: the option is set, and the empty column takes a card too.
  await drag(a.page, col(a.page, todo).locator(".ticket-card", { hasText: "One" }), col(a.page, done));
  await expect(titles(a.page, done)).toHaveText(["One"]);
  await expect(titles(b.page, done)).toHaveText(["One"]);
  await expect(titles(a.page, todo)).toHaveText(["Three", "Two"]);
  const rows = (await (await a.page.request.get(`/api/tables/${t.id}/rows`)).json()).data as { cells: Record<string, unknown> }[];
  expect(rows.find((r) => r.cells[t.cols["Name"]] === "One")!.cells[stage.id]).toBe(done);
  // To "No stage": the cell is emptied.
  await drag(a.page, col(a.page, doing).locator(".ticket-card", { hasText: "Four" }), a.page.locator(".board-col[data-nogroup]"));
  await expect(a.page.locator(".board-col[data-nogroup] .ticket-card__title")).toHaveText(["Four"]);
  await expect(col(a.page, doing).locator(".ticket-card")).toHaveCount(0);

  // The chart of the table by the same column has the options' colours.
  await a.page.locator(".viewbar [data-add-view]").click();
  await d.locator("input[name=name]").fill("Chart");
  await d.locator(".view-kind:has(input[value=chart])").click();
  await d.locator("button[type=submit]").click();
  await expect(a.page.locator(".viewbar .subtab[aria-current=page]")).toContainText("Chart");
  await expect(a.page.locator("[data-chart-table] tbody tr th")).toHaveText(["Todo", "Done", "(empty)"]);
  await shot(a.page, "chart-select");
  await closeAll(a.ctx, b.ctx);
});

test("the tree: siblings are put in order with the keyboard and by dragging, for everyone", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const run = Date.now().toString(36);
  const headers = { Origin: baseURL() };
  await a.page.goto("/");
  const home = (await a.page.locator(".tree-link:has-text('Home')").first().getAttribute("href"))!.split("/").pop()!;
  const make = async (container: string, facet: string, title: string) => {
    const r = await a.page.request.post("/ui/nodes", { form: { container, facet }, headers });
    const id: string = (await r.json()).id;
    await a.page.request.post(`/ui/nodes/${id}/rename`, { form: { title }, headers });
    return id;
  };
  const space = await make(home, "space", `Order ${run}`);
  for (const n of ["Alpha", "Bravo", "Charlie"]) await make(space, "document", `${n} ${run}`);
  const open = async (page: Page) => {
    await page.goto(`/s/${space}`);
    const item = page.locator(`#sidebar-nav .tree-item[data-id="${space}"]`);
    if ((await item.getAttribute("aria-expanded")) !== "true") await item.locator("> .tree-row .tree-toggle").click();
    await expect(item.locator("> .tree-children > .tree-item")).toHaveCount(3);
    return item.locator("> .tree-children > .tree-item > .tree-row .tree-title");
  };
  const inA = await open(a.page);
  const inB = await open(b.page);
  // New pages stand in the order they were made.
  await expect(inA).toHaveText([`Alpha ${run}`, `Bravo ${run}`, `Charlie ${run}`]);

  // Alt and the arrow keys move the focused entry among its siblings.
  const link = (page: Page, name: string) => page.locator(`#sidebar-nav .tree-item[data-id="${space}"] .tree-link`, { hasText: `${name} ${run}` });
  await link(a.page, "Charlie").focus();
  await a.page.keyboard.press("Alt+ArrowUp");
  await expect(inA).toHaveText([`Alpha ${run}`, `Charlie ${run}`, `Bravo ${run}`]);
  await expect(link(a.page, "Charlie")).toBeFocused();
  await a.page.keyboard.press("Alt+ArrowUp");
  await expect(inA).toHaveText([`Charlie ${run}`, `Alpha ${run}`, `Bravo ${run}`]);
  // At the top it stays.
  await a.page.keyboard.press("Alt+ArrowUp");
  await expect(inA).toHaveText([`Charlie ${run}`, `Alpha ${run}`, `Bravo ${run}`]);
  // The other user's tree follows, and the order is still there after a reload.
  await expect(inB).toHaveText([`Charlie ${run}`, `Alpha ${run}`, `Bravo ${run}`]);

  // Dragging: "Bravo" above "Charlie".
  await drag(a.page, link(a.page, "Bravo"), link(a.page, "Charlie"));
  await expect(inA).toHaveText([`Bravo ${run}`, `Charlie ${run}`, `Alpha ${run}`]);
  await expect(inB).toHaveText([`Bravo ${run}`, `Charlie ${run}`, `Alpha ${run}`]);
  await a.page.reload();
  await expect(await open(a.page)).toHaveText([`Bravo ${run}`, `Charlie ${run}`, `Alpha ${run}`]);
  await shot(a.page, "tree-reordered");
  // The space page lists its pages in the same order.
  await expect(a.page.locator("#children a", { hasText: run })).toHaveText([new RegExp(`Bravo ${run}`), new RegExp(`Charlie ${run}`), new RegExp(`Alpha ${run}`)]);
  await closeAll(a.ctx, b.ctx);
});
