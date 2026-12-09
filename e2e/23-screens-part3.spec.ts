// Screenshots of the screens changed in part 3 (implementation3.md section 8, step 7),
// light and dark at 1440×900, saved under e2e/screenshots/ as 31-… to 34-….
import { expect, test } from "@playwright/test";
import { ADA, addRow, baseURL, closeAll, ensureUsers, gridCell, homeId, makeTable, session } from "./helpers";

test.beforeAll(ensureUsers);

const DIR = "e2e/screenshots";
const headers = () => ({ Origin: baseURL() });

for (const theme of ["light", "dark"] as const) {
  test(`part 3 screens, ${theme}`, async ({ browser }) => {
    const a = await session(browser, ADA, { viewport: { width: 1440, height: 900 }, dark: theme === "dark" });
    const page = a.page;
    const run = Math.random().toString(36).slice(2, 7);
    const shot = (name: string) => page.screenshot({ path: `${DIR}/${name}-desktop-${theme}.png` });
    const home = await homeId(page);
    const space: string = (await (await page.request.post("/ui/nodes", { form: { container: home, facet: "space" }, headers: headers() })).json()).id;
    await page.request.post(`/ui/nodes/${space}/rename`, { form: { title: `Workshop ${run}` }, headers: headers() });

    // 31: a new ticket, open in the side panel with its title ready to type over.
    await page.goto(`/s/${space}?tab=tickets`);
    await page.locator(".viewbar [data-new-ticket]").click();
    const panel = page.locator("#panel-root .panel");
    await expect(panel.locator("textarea[data-row-title]")).toBeFocused();
    // The panel has slid in.
    await expect.poll(() => panel.evaluate((el) => el.getAnimations().length === 0 && Math.round(el.getBoundingClientRect().right) <= window.innerWidth)).toBe(true);
    await shot("31-ticket-new");

    // 33: the three pickers with nothing to offer.
    await panel.locator(`.props .prop-name:has-text("Assignee") + .prop-value .relation-picker__value`).click();
    const pop = page.locator(".relation-popover");
    await pop.locator("input").fill("nobody-by-that-name");
    await expect(pop.locator(".relation-popover__status")).toHaveText("No matching people");
    await shot("33-picker-people");
    await page.keyboard.press("Escape");

    const customers = await makeTable(page, `Customers ${run}`);
    const orders = await makeTable(page, `Orders ${run}`, [{ name: "Customer", kind: "relation", target: customers.id }]);
    await addRow(page, orders, { Name: "Order 1" });
    await page.goto(`/t/${orders.id}`);
    await page.locator("button[aria-label='Add a column']").click();
    const dialog = page.locator("dialog[open]");
    await dialog.locator("#col-name").fill("Scan");
    await dialog.locator(".kind-option:has-text('File')").click();
    await dialog.locator("button[type=submit]").click();
    await expect(dialog).toHaveCount(0);
    const schema = await (await page.request.get(`/api/tables/${orders.id}/schema`)).json();
    const scan: number = schema.columns.find((c: { name: string }) => c.name === "Scan").id;
    await gridCell(page, "Order 1", orders.cols["Customer"]).click();
    await expect(pop.locator(".relation-popover__status")).toContainText("No rows in");
    await shot("33-picker-rows");
    await page.keyboard.press("Escape");
    await expect(pop).toHaveCount(0);
    await gridCell(page, "Order 1", scan).click();
    await expect(pop.locator(".relation-popover__status")).toHaveText("No files yet");
    await shot("33-picker-files");
    await page.keyboard.press("Escape");

    // 32: a selected image and a selected embedded view, each with its own controls.
    await addRow(page, customers, { Name: "Northwind" });
    await addRow(page, customers, { Name: "Contoso" });
    const doc: string = (await (await page.request.post("/ui/nodes", { form: { container: space, facet: "document" }, headers: headers() })).json()).id;
    await page.request.post(`/ui/nodes/${doc}/rename`, { form: { title: "Notes on customers" }, headers: headers() });
    await page.goto(`/d/${doc}`);
    const editor = page.locator(".editor-host.is-ready .ProseMirror");
    await editor.click();
    await page.keyboard.type("The list below is the live table.");
    await page.keyboard.press("Enter");
    await page.keyboard.type("/embed");
    await page.locator(".slash-menu .slash-item", { hasText: "Embedded view" }).click();
    const picker = page.locator("dialog.embed-picker[open]");
    await picker.locator("input").fill(`Customers ${run}`);
    await picker.locator("[data-source]", { hasText: `Customers ${run}` }).click();
    await picker.locator("[data-view-pick]", { hasText: "All rows" }).click();
    await expect(picker).toHaveCount(0);
    const embed = editor.locator(".embed");
    await expect(embed.locator(".tabulator-row")).toHaveCount(2);
    await embed.locator(".embed__name").click();
    await expect(page.locator(".node-menu")).toBeVisible();
    await expect(page.locator(".node-menu [data-node-open]")).toHaveAttribute("href", /\/t\//);
    await shot("32-embed-selected");

    await editor.locator("p").first().click();
    await page.keyboard.press("End");
    await page.keyboard.press("Enter");
    await page.keyboard.type("/image");
    await expect(page.locator(".slash-item.is-active")).toContainText("Image");
    const chooser = page.waitForEvent("filechooser");
    await page.keyboard.press("Enter");
    // A picture of a size worth looking at, drawn here.
    const drawn = await page.evaluate(() => {
      const c = document.createElement("canvas");
      c.width = 480;
      c.height = 220;
      const g = c.getContext("2d")!;
      g.fillStyle = "#dfe7f5";
      g.fillRect(0, 0, 480, 220);
      g.strokeStyle = "#5b7bbd";
      g.lineWidth = 3;
      for (const [x, y, w, h] of [[30, 30, 180, 160], [240, 30, 210, 70], [240, 120, 210, 70]]) g.strokeRect(x, y, w, h);
      return c.toDataURL("image/png").split(",")[1];
    });
    await (await chooser).setFiles({ name: "plan.png", mimeType: "image/png", buffer: Buffer.from(drawn, "base64") });
    const img = editor.locator("img");
    await expect.poll(() => img.evaluate((i: HTMLImageElement) => i.naturalWidth)).toBe(480);
    await img.click();
    await expect(page.locator(".node-menu")).toBeVisible();
    await shot("32-image-selected");

    // 34: the message toolbar, reached with the keyboard.
    const channel: string = (await (await page.request.post("/ui/nodes", { form: { container: space, facet: "channel" }, headers: headers() })).json()).id;
    await page.request.post(`/ui/nodes/${channel}/rename`, { form: { title: "bench" }, headers: headers() });
    await page.goto(`/c/${channel}`);
    const composer = page.locator("#page [data-composer] .ProseMirror");
    await composer.click();
    await page.keyboard.type("The saw is back and sharpened.");
    await page.keyboard.press("Enter");
    await expect(page.locator("#page .msg")).toHaveCount(1);
    await page.mouse.move(2, 2);
    await composer.click();
    for (let i = 0; i < 20; i++) {
      await page.keyboard.press("Shift+Tab");
      if ((await page.evaluate(() => document.activeElement?.getAttribute("aria-label"))) === "Make a ticket from this") break;
    }
    await expect(page.locator("#page .msg .msg__tools")).toHaveCSS("opacity", "1");
    await shot("34-message-toolbar-keyboard");
    await closeAll(a.ctx);
  });
}
