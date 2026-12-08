import { expect, test, type Page } from "@playwright/test";
import { ADA, BOB, addRow, baseURL, closeAll, ensureUsers, homeId, makeTable, session } from "./helpers";

test.beforeAll(ensureUsers);

const headers = () => ({ Origin: baseURL() });
/** A token that makes names unique, so that a repeated run does not meet its own leftovers. */
const token = () => Math.random().toString(36).slice(2, 8);
const shot = async (page: Page, name: string) => {
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/${name}.png` });
};

async function makeDoc(page: Page, title: string): Promise<string> {
  if (!(await page.locator(".tree-link:has-text('Home')").count())) await page.goto("/");
  const home = await homeId(page);
  const id: string = (await (await page.request.post("/ui/nodes", { form: { container: home, facet: "document" }, headers: headers() })).json()).id;
  await page.request.post(`/ui/nodes/${id}/rename`, { form: { title }, headers: headers() });
  return id;
}

const editor = (page: Page) => page.locator("#page .editor-host.is-ready .ProseMirror");
const saved = (page: Page) => expect(page.locator("#page [data-sync]")).toBeHidden({ timeout: 15_000 });
const chartValues = (page: Page) =>
  page.locator(".embed [data-chart-table] tbody tr").evaluateAll((rows) => rows.map((r) => Array.from(r.children, (c) => c.textContent!.trim()).join(" ")));

test("mentions and link chips in a document resolve for each reader, and the target says where it is linked from", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const run = token();
  const target = await makeDoc(a.page, `Launch plan ${run}`);
  const hidden = await makeDoc(a.page, `Salary review ${run}`);
  const doc = await makeDoc(a.page, "Weekly notes");

  await a.page.goto(`/d/${doc}`);
  await editor(a.page).click();
  // "@" offers people first, then pages by title.
  await a.page.keyboard.type("Ask @bo");
  const menu = a.page.locator(".mention-menu");
  await expect(menu.locator(".mention-item", { hasText: "bob" })).toBeVisible();
  await a.page.keyboard.press("Enter");
  await expect(editor(a.page).locator(".mention")).toHaveText("@bob");
  await a.page.keyboard.type(`about @${run}`);
  await expect(menu.locator(".mention-item", { hasText: `Launch plan ${run}` }).first()).toBeVisible();
  await menu.locator(".mention-item", { hasText: `Launch plan ${run}` }).first().click();
  await a.page.keyboard.type(`and @${run}`);
  await menu.locator(".mention-item", { hasText: `Salary review ${run}` }).first().click();
  await expect(editor(a.page).locator(".ref-chip")).toHaveText([`Launch plan ${run}`, `Salary review ${run}`]);
  await saved(a.page);
  await shot(a.page, "document-mentions");

  // Only ids are in the document: Bob, who may not read the salary review, sees "No access".
  await a.page.request.post(`/ui/share/${hidden}/restrict`, { headers: headers() });
  await b.page.goto(`/d/${doc}`);
  await expect(editor(b.page).locator(".mention")).toHaveText("@bob");
  await expect(editor(b.page).locator(".ref-chip")).toHaveText([`Launch plan ${run}`, "No access"]);
  expect(await editor(b.page).innerHTML()).not.toContain("Salary");
  // A chip shows the current title, and leads to its target.
  await a.page.request.post(`/ui/nodes/${target}/rename`, { form: { title: `Launch plan 2027 ${run}` }, headers: headers() });
  await b.page.reload();
  await expect(editor(b.page).locator(".ref-chip").first()).toHaveText(`Launch plan 2027 ${run}`);
  await editor(b.page).locator(".ref-chip").first().click();
  await expect(b.page).toHaveURL(new RegExp(`/d/${target}$`));

  // The target lists where it is mentioned.
  const linked = b.page.locator("#page [data-linked]");
  await expect(linked).toContainText("Mentioned in");
  await expect(linked.locator(".ref-chip")).toHaveText("Weekly notes");
  await linked.locator(".ref-chip").click();
  await expect(b.page).toHaveURL(new RegExp(`/d/${doc}$`));
  // Removing the mentions removes the link.
  await editor(a.page).click();
  await a.page.keyboard.press("Control+a");
  await a.page.keyboard.type("Nothing to see.");
  await expect(editor(a.page).locator(".ref-chip, .mention")).toHaveCount(0);
  await saved(a.page);
  await expect
    .poll(async () => (await (await a.page.request.get(`/d/${target}`)).text()).includes("data-linked"), { timeout: 15_000 })
    .toBe(false);
  await closeAll(a.ctx, b.ctx);
});

test("a chart embedded in a document shows each reader their own numbers, and 'No access' without rights", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const run = token();
  const t = await makeTable(a.page, `Sales ${run}`, [
    { name: "Amount", kind: "integer" },
    { name: "Region", kind: "text" },
  ]);
  const ids: string[] = [];
  for (const [name, amount, region] of [["One", 10, "north"], ["Two", 20, "north"], ["Three", 30, "south"], ["Four", 40, "south"]] as const) {
    ids.push(await addRow(a.page, t, { Name: name, Amount: amount, Region: region }));
  }
  const made = await a.page.request.post("/ui/views", {
    data: { source: t.id, name: "By region", renderer: "chart", config: { chart: { type: "bar", x: t.cols.Region, y: { agg: "sum", column: t.cols.Amount } } } },
    headers: headers(),
  });
  expect(made.status()).toBe(201);
  const doc = await makeDoc(a.page, "Dashboard");

  // The slash menu embeds a view: pick the table, then the view.
  await a.page.goto(`/d/${doc}`);
  await editor(a.page).click();
  await a.page.keyboard.type("Numbers of the quarter");
  await a.page.keyboard.press("Enter");
  await a.page.keyboard.type("/embed");
  await a.page.locator(".slash-menu .slash-item", { hasText: "Embedded view" }).click();
  const picker = a.page.locator("dialog.embed-picker[open]");
  await picker.locator("input").fill(run);
  await picker.locator("[data-source]", { hasText: run }).click();
  await expect(picker.locator("[data-view-pick]")).toHaveText([/All rows/, /By region/]);
  await picker.locator("[data-view-pick]", { hasText: "By region" }).click();
  await expect(picker).toHaveCount(0);

  const embed = a.page.locator(".embed");
  await expect(embed.locator(".embed__name")).toHaveText("By region");
  await expect(embed.locator(".embed__source")).toHaveText(`Sales ${run}`);
  await expect(embed.locator("canvas")).toBeVisible();
  await expect.poll(() => chartValues(a.page)).toEqual(["north 30", "south 70"]);
  // Read-only here: no filter, no settings, no save.
  await expect(embed.locator("[data-act=filter], select[data-set]")).toHaveCount(0);
  await saved(a.page);
  await shot(a.page, "document-embed");

  // Bob reads the same document: the same numbers.
  await b.page.goto(`/d/${doc}`);
  await expect.poll(() => chartValues(b.page)).toEqual(["north 30", "south 70"]);
  await expect(b.page.locator(".embed [data-incomplete]")).toHaveCount(0);
  // Ada restricts a row: Bob's number differs, without a reload, and says it may be incomplete.
  expect((await a.page.request.post(`/ui/share/${ids[3]}/restrict`, { headers: headers() })).status()).toBe(200);
  await expect.poll(() => chartValues(b.page)).toEqual(["north 30", "south 30"]);
  await expect(b.page.locator(".embed [data-incomplete]")).toBeVisible();
  await expect.poll(() => chartValues(a.page)).toEqual(["north 30", "south 70"]);
  await expect(a.page.locator(".embed [data-incomplete]")).toHaveCount(0);
  await shot(b.page, "document-embed-incomplete");

  // The table knows where it is embedded; "Open" leads to the view.
  await embed.locator("[data-embed-open]").click();
  await expect(a.page).toHaveURL(/\/t\/[0-9a-f-]+\?view=/);
  await expect(a.page.locator("#page [data-linked]")).toContainText("Embedded in");
  await expect(a.page.locator("#page [data-linked] .ref-chip")).toHaveText("Dashboard");

  // Without rights on the table, Bob sees a placeholder, not a number.
  expect((await a.page.request.post(`/ui/share/${t.id}/restrict`, { headers: headers() })).status()).toBe(200);
  await b.page.reload();
  await expect(b.page.locator(".embed .embed__none")).toContainText("No access");
  await expect(b.page.locator(".embed canvas")).toHaveCount(0);
  expect(await b.page.locator(".embed").innerText()).not.toContain("Sales");
  await shot(b.page, "document-embed-none");
  await closeAll(a.ctx, b.ctx);
});
