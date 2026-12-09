// Part 3 (implementation3.md): the defects of section 1, the checks of section 2 and the
// link rule of section 3, each from the user's side.

import { expect, test, type Page } from "@playwright/test";
import { ADA, baseURL, closeAll, ensureUsers, homeId, session } from "./helpers";

test.beforeAll(ensureUsers);

test("the editor's link input takes http, https, mailto and in-app paths only", async ({ browser }) => {
  const a = await session(browser, ADA);
  await a.page.goto("/");
  await a.page.locator("#page .page-actions button:has-text('New document')").click();
  await a.page.waitForURL(/\/d\//);
  await a.page.keyboard.type("Link rules");
  await a.page.keyboard.press("Enter");
  const editor = a.page.locator(".editor-host.is-ready .ProseMirror");
  await expect(editor).toBeVisible();
  await editor.click();
  await a.page.keyboard.type("anchor");
  await a.page.keyboard.press("Shift+Home");

  const bubble = a.page.locator(".bubble-menu");
  await bubble.locator('[data-mark="link"]').click();
  const input = bubble.locator(".bubble-menu__link input");
  await expect(input).toBeFocused();

  // Another scheme is refused: no link, the field says so and stays open.
  await input.fill("ftp://example.com/file");
  await input.press("Enter");
  await expect(input).toHaveAttribute("aria-invalid", "true");
  await expect(input).toBeVisible();
  await expect(editor.locator("a")).toHaveCount(0);

  await input.fill("javascript:alert(1)");
  await input.press("Enter");
  await expect(input).toHaveAttribute("aria-invalid", "true");
  await expect(editor.locator("a")).toHaveCount(0);

  // A bare host is completed with https.
  await input.fill("example.com/page");
  await expect(input).not.toHaveAttribute("aria-invalid", "true");
  await input.press("Enter");
  await expect(editor.locator('a[href="https://example.com/page"]')).toHaveText("anchor");

  // A path inside the application is a link too.
  await editor.locator("a").click();
  await a.page.keyboard.press("End");
  await a.page.keyboard.press("Shift+Home");
  await bubble.locator('[data-mark="link"]').click();
  await input.fill("/search?q=anchor");
  await input.press("Enter");
  await expect(editor.locator('a[href="/search?q=anchor"]')).toHaveText("anchor");
  await closeAll(a.ctx);
});

// --- Defect 1.1 ---------------------------------------------------------------------

/** What has the keyboard focus: a description, and the text selected in it. */
const focused = (page: Page) =>
  page.evaluate(() => {
    const el = document.activeElement as HTMLTextAreaElement | HTMLInputElement | null;
    if (!el) return { what: "", selected: "", value: "" };
    const what = el.matches("#panel-root textarea[data-row-title]")
      ? "panel-title"
      : el.matches("#page textarea[data-title-input]")
        ? "page-title"
        : el.matches("dialog[open] input[name=name]")
          ? "dialog-name"
          : el.matches(".grid-editor")
            ? "grid-editor"
            : el.tagName.toLowerCase() + "." + el.className;
    const value = "value" in el ? el.value : "";
    const selected = "selectionStart" in el && el.selectionStart != null ? value.slice(el.selectionStart, el.selectionEnd ?? 0) : "";
    return { what, selected, value };
  });

/** A new ticket is open in the side panel with its whole title selected: typing names it. */
async function expectNewTicketReady(page: Page, name: string) {
  const panel = page.locator("#panel-root .panel");
  await expect(panel).toBeVisible();
  await expect(panel.locator(".ticket__number")).toHaveText(/T-\d+/);
  const title = panel.locator("textarea[data-row-title]");
  await expect(title).toBeFocused();
  const f = await focused(page);
  expect(f.what).toBe("panel-title");
  expect(f.selected).toBe(f.value);
  await page.keyboard.type(name);
  await expect(title).toHaveValue(name);
  await page.keyboard.press("Tab");
  await page.locator("#panel-root [data-close-panel]").first().click();
  await expect(panel).toHaveCount(0);
}

test("defect 1.1: a new ticket opens in the side panel with the title focused and selected, from every place", async ({ browser }) => {
  const a = await session(browser, ADA);
  const headers = { Origin: baseURL() };
  const home = await homeId(a.page);
  const space: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "space" }, headers })).json()).id;
  await a.page.request.post(`/ui/nodes/${space}/rename`, { form: { title: "Helpdesk" }, headers });

  // The create bar of the space page.
  await a.page.goto(`/s/${space}`);
  await a.page.locator("#page .page-actions [data-new-ticket]").click();
  await expectNewTicketReady(a.page, "From the create bar");

  // The board.
  await a.page.goto(`/s/${space}?tab=tickets`);
  await a.page.locator(".viewbar [data-new-ticket]").click();
  await expectNewTicketReady(a.page, "From the board");
  await expect(a.page.locator("#board")).toContainText("From the board");

  // The "+" of the space in the sidebar.
  const row = a.page.locator(`#sidebar-nav .tree-item[data-id="${space}"] > .tree-row`);
  const item = row.locator('.menu-item:has-text("New ticket")');
  await expect(async () => {
    await row.hover();
    if (!(await item.isVisible())) await row.locator('button[aria-label="Add inside Helpdesk"]').click();
    await item.click({ timeout: 1_000 });
  }).toPass({ timeout: 15_000 });
  await expectNewTicketReady(a.page, "From the sidebar");

  // A grid view of the tickets.
  await a.page.locator(".viewbar [data-add-view]").click();
  const d = a.page.locator("dialog[open]");
  await d.locator("input[name=name]").fill("As a list");
  await d.locator(".view-kind:has(input[value=grid])").click();
  await d.locator("button[type=submit]").click();
  await expect(a.page).toHaveURL(/view=[0-9a-f-]{36}/);
  await expect(a.page.locator(".tabulator-row")).toHaveCount(3);
  await a.page.locator("[data-grid=new]").first().click();
  await expectNewTicketReady(a.page, "From the grid");
  await expect(a.page.locator(".tabulator-row")).toHaveCount(4);
  await expect(a.page.locator(".tabulator")).toContainText("From the grid");
  await closeAll(a.ctx);
});

test("defect 1.1: whatever is created, its name can be typed at once", async ({ browser }) => {
  const a = await session(browser, ADA);
  await a.page.goto("/");
  const created: Record<string, { what: string; selected: boolean }> = {};
  let tableUrl = "";

  // Document, table, channel and space from the create bar: the page opens on its title.
  for (const [kind, label, path] of [
    ["document", "New document", /\/d\//],
    ["table", "New table", /\/t\//],
    ["channel", "New channel", /\/c\//],
    ["space", "New space", /\/s\//],
  ] as [string, string, RegExp][]) {
    await a.page.goto("/");
    await a.page.locator(`#page .page-actions button:has-text('${label}')`).click();
    await a.page.waitForURL(path);
    await expect(a.page.locator("#page textarea[data-title-input]")).toBeFocused();
    const f = await focused(a.page);
    created[kind] = { what: f.what, selected: f.selected === f.value };
    await a.page.keyboard.type(`Named ${kind}`);
    await expect(a.page.locator("#page textarea[data-title-input]")).toHaveValue(`Named ${kind}`);
    await a.page.keyboard.press("Enter");
    await expect(a.page.locator("#sidebar-nav")).toContainText(`Named ${kind}`);
    if (kind === "table") tableUrl = a.page.url();
  }
  expect(created).toEqual({
    document: { what: "page-title", selected: true },
    table: { what: "page-title", selected: true },
    channel: { what: "page-title", selected: true },
    space: { what: "page-title", selected: true },
  });

  // A table row: the cell of its name is being edited.
  await a.page.goto(tableUrl);
  await a.page.locator("[data-grid=new]").first().click();
  await expect(a.page.locator(".grid-editor")).toBeFocused();
  await a.page.keyboard.type("Named row");
  await a.page.keyboard.press("Enter");
  await expect(a.page.locator(".tabulator-row")).toContainText("Named row");

  // A view: the dialog opens on its name.
  await a.page.locator(".viewbar [data-add-view]").click();
  await expect(a.page.locator("dialog[open] input[name=name]")).toBeFocused();
  await a.page.keyboard.type("Named view");
  await a.page.keyboard.press("Enter");
  await expect(a.page.locator(".viewbar .subtab[aria-current=page]")).toContainText("Named view");
  await closeAll(a.ctx);
});
