// Tags (implementation4.md, item 3): a tag is created from the picker, applied to a
// document, a ticket and a row, has a page that lists them by kind, and filters a board.
import { expect, test, type Page } from "@playwright/test";
import { ADA, addRow, baseURL, closeAll, ensureUsers, homeId, makeTable, session } from "./helpers";

test.beforeAll(ensureUsers);

const shot = async (page: Page, name: string) => {
  if (!process.env.SHOTS) return;
  // A dialog that is still fading in would be photographed half transparent.
  await page.evaluate(() => Promise.all(document.getAnimations().map((x) => x.finished.catch(() => null))));
  await page.screenshot({ path: `${process.env.SHOTS}/${name}.png` });
};

/** Opens the tag picker of the object shown, picks or creates `name`, and closes it. */
async function tagWith(page: Page, scope: string, name: string, create = false) {
  await page.locator(`${scope} [data-tag-edit]`).first().click();
  const pop = page.locator(".tag-popover");
  await pop.locator("input[type=search]").fill(name);
  if (create) await pop.locator(".tag-popover__new").click();
  else await pop.locator(".relation-option", { hasText: name }).first().click();
  await pop.locator("[data-done]").click();
  await expect(pop).toHaveCount(0);
  await expect(page.locator(`${scope} .tag-chip`, { hasText: name })).toBeVisible();
}

test("a tag is created in the picker, applied to a document, a ticket and a row, and filters a board", async ({ browser }) => {
  const a = await session(browser, ADA);
  const headers = { Origin: baseURL() };
  const run = Date.now().toString(36);
  const tag = `urgent-${run}`;
  const home = await homeId(a.page);
  const post = async (path: string, form: Record<string, string>) => (await a.page.request.post(path, { form, headers })).json();
  const space: string = (await post("/ui/nodes", { container: home, facet: "space" })).id;
  await post(`/ui/nodes/${space}/rename`, { title: `Tagged ${run}` });
  const doc: string = (await post("/ui/nodes", { container: space, facet: "document" })).id;
  await post(`/ui/nodes/${doc}/rename`, { title: `Plan ${run}` });

  // A document: the tag does not exist yet, so the picker offers to create it, with a colour.
  await a.page.goto(`/d/${doc}`);
  await a.page.locator("#main [data-tag-edit]").first().click();
  const pop = a.page.locator(".tag-popover");
  await expect(pop.locator("input[type=search]")).toBeFocused();
  await pop.locator("input[type=search]").fill(tag);
  await expect(pop.locator(".tag-popover__new")).toContainText(tag);
  await pop.locator(".tag-colors .swatch[data-color=red]").click();
  await shot(a.page, "tag-picker-create");
  await pop.locator(".tag-popover__new").click();
  await expect(pop.locator(".relation-option.is-selected")).toContainText(tag);
  await pop.locator("[data-done]").click();
  const chip = a.page.locator("#main .tag-chip", { hasText: tag });
  await expect(chip).toHaveAttribute("data-color", "red");
  // It is there after a reload: it was saved.
  await a.page.reload();
  await expect(chip).toBeVisible();

  // Two tickets, one of them tagged, from its panel.
  const t1: string = (await post("/ui/tickets", { container: space, title: `Door ${run}` })).id;
  await post("/ui/tickets", { container: space, title: `Window ${run}` });
  await a.page.goto(`/k/${t1}`);
  await tagWith(a.page, "#main", tag);

  // A row of a table.
  const table = await makeTable(a.page, `Orders ${run}`);
  await a.page.request.post(`/ui/nodes/${table.id}/move`, { form: { container: space }, headers });
  const row = await addRow(a.page, table, { Name: `Order ${run}` });
  await a.page.goto(`/t/${table.id}/r/${row}`);
  await tagWith(a.page, "#main", tag);
  // The grid shows the tags of its rows.
  await a.page.goto(`/t/${table.id}`);
  await expect(a.page.locator(".tabulator-row", { hasText: `Order ${run}` }).locator(".chip--tag", { hasText: tag })).toBeVisible();

  // The chip leads to the tag page: everything that carries it, by kind.
  await a.page.goto(`/d/${doc}`);
  await chip.click();
  await expect(a.page).toHaveURL(/\/g\//);
  await expect(a.page.locator(".tag-page__name")).toHaveText(tag);
  await expect(a.page.locator(".tag-group .section__title")).toContainText(["Documents", "Tickets", "Rows"]);
  for (const title of [`Plan ${run}`, `Door ${run}`, `Order ${run}`]) await expect(a.page.locator(".tag-group .item-row", { hasText: title })).toBeVisible();
  await expect(a.page.locator(".tag-group .item-row", { hasText: `Window ${run}` })).toHaveCount(0);
  await shot(a.page, "tag-page");

  // The Tags tab of the space counts its use; "#name" in the palette finds it.
  await a.page.goto(`/s/${space}?tab=tags`);
  await expect(a.page.locator("[data-space-tags]")).toContainText(tag);
  await expect(a.page.locator("[data-space-tags]")).toContainText("3 objects");
  await a.page.keyboard.press("Control+k");
  const palette = a.page.locator("dialog.palette[open]");
  await palette.locator(".palette__input").fill(`#${tag.slice(0, 10)}`);
  await expect(palette.locator(".palette__item[data-facet=tag]", { hasText: tag })).toBeVisible();
  await a.page.keyboard.press("Escape");

  // The board of the space's tickets, filtered by the tag: only the tagged ticket is left.
  await a.page.goto(`/s/${space}?tab=tickets`);
  await expect(a.page.locator("#board .ticket-card")).toHaveCount(2);
  await a.page.locator(".view-host [data-act=filter]").click();
  const filter = a.page.locator(".filter-popover");
  await filter.locator("select[name=col]").selectOption({ label: "Tags" });
  await expect(filter.locator("select[name=op] option")).toHaveText(["has any of", "has all of", "has none of"]);
  await filter.locator("[data-pick-tags]").click();
  await a.page.locator(".tag-popover input[type=search]").fill(tag);
  await a.page.locator(".tag-popover .relation-option", { hasText: tag }).first().click();
  await a.page.locator(".tag-popover [data-done]").click();
  await expect(filter.locator("[data-pick-tags]")).toContainText(tag);
  await filter.locator("button[type=submit]").click();
  await expect(a.page.locator(".view-host .chip--filter")).toContainText(tag);
  await expect(a.page.locator("#board .ticket-card")).toHaveCount(1);
  await expect(a.page.locator("#board .ticket-card")).toContainText(`Door ${run}`);
  await expect(a.page.locator("#board .ticket-card .chip--tag", { hasText: tag })).toBeVisible();
  await shot(a.page, "board-filtered-by-tag");

  // Removing the tag from the document: the picker shows it selected; a click unselects it.
  await a.page.goto(`/d/${doc}`);
  await a.page.locator("#main [data-tag-edit]").first().click();
  await pop.locator(".relation-option.is-selected", { hasText: tag }).click();
  await pop.locator("[data-done]").click();
  await expect(a.page.locator("#main .tag-chip", { hasText: tag })).toHaveCount(0);
  await closeAll(a.ctx);
});
