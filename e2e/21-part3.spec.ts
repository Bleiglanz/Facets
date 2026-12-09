// Part 3 (implementation3.md): the defects of section 1, the checks of section 2 and the
// link rule of section 3, each from the user's side.

import { expect, test, type Browser, type Page } from "@playwright/test";
import { ADA, BOB, addRow, baseURL, closeAll, ensureUsers, gridCell, homeId, login, makeTable, session } from "./helpers";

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

// --- Defect 1.2 ---------------------------------------------------------------------

const principalOf = (page: Page) => page.locator('meta[name="facets-principal"]').getAttribute("content");

/**
 * One browser, two tabs: the second has the login form open from before anyone signed in,
 * the first is then signed in as Ada. (Once signed in, the login address leads away.)
 */
async function twoTabs(browser: Browser) {
  const ctx = await browser.newContext({ baseURL: baseURL(), viewport: { width: 1440, height: 900 }, locale: "en-US", timezoneId: "Europe/Berlin" });
  const second = await ctx.newPage();
  await second.goto("/login");
  await expect(second.locator("#username")).toBeVisible();
  const first = await ctx.newPage();
  await login(first, ADA);
  return { ctx, first, second };
}

/** Submits the login form that is open in `page`. */
async function signInHere(page: Page, who: typeof ADA) {
  await page.fill("#username", who.name);
  await page.fill("#password", who.password);
  await page.click("button[type=submit]");
  await page.waitForURL((u) => !u.pathname.startsWith("/login"));
  await expect(page.locator("body")).toHaveAttribute("data-user-name", who.name);
}

test("defect 1.2: a page left open follows the session: it reloads for the person who signed in, and goes to the login page after signing out", async ({ browser }) => {
  const { ctx, first, second } = await twoTabs(browser);
  await first.goto("/account");
  await expect(first.locator("body")).toHaveAttribute("data-user-name", "ada");
  const ada = await principalOf(first);
  expect(ada).toMatch(/^[0-9a-f-]{36}$/);
  expect(await first.locator("body").getAttribute("data-user")).toBe(ada);

  // Every answer to the page's own requests says whom it was made for.
  const answer = await first.evaluate(async () => {
    const res = await fetch("/ui/unread", { credentials: "same-origin", headers: { Accept: "application/json" } });
    return res.headers.get("x-facets-principal");
  });
  expect(answer).toBe(ada);

  // In a second tab of the same browser, someone else signs in.
  await signInHere(second, BOB);
  const bob = await principalOf(second);
  expect(bob).not.toBe(ada);

  // The first tab is not touched by anyone. It notices, and shows the page again for Bob.
  await expect(first.locator("body")).toHaveAttribute("data-user-name", "bob", { timeout: 15_000 });
  expect(await principalOf(first)).toBe(bob);
  await expect(first).toHaveURL(/\/account$/);

  // Signing out in the second tab sends the first to the login page.
  await second.request.post("/logout", { headers: { Origin: baseURL() }, maxRedirects: 0 });
  await expect(first).toHaveURL(/\/login\?next=%2Faccount$/, { timeout: 15_000 });
  await expect(first.locator('meta[name="facets-principal"]')).toHaveCount(0);
  await closeAll(ctx);
});

test("defect 1.2: a click in a page whose session has changed does not show the other person's content in it", async ({ browser }) => {
  const { ctx, first, second } = await twoTabs(browser);
  await first.goto("/");
  await expect(first.locator("body")).toHaveAttribute("data-user-name", "ada");
  // No event stream in this tab: only the answer to the click can tell.
  await first.evaluate(() => window.dispatchEvent(new Event("pagehide")));
  await signInHere(second, BOB);

  // A fragment request (htmx navigation inside the shell) is answered for Bob: reload.
  const reloaded = first.waitForEvent("load");
  await first.locator('.sidebar-link[data-nav="inbox"]').click();
  await reloaded;
  await expect(first.locator("body")).toHaveAttribute("data-user-name", "bob");

  // Signed out elsewhere: the next fragment request is answered 401 and leads to the login page.
  await first.evaluate(() => window.dispatchEvent(new Event("pagehide")));
  await second.request.post("/logout", { headers: { Origin: baseURL() }, maxRedirects: 0 });
  await first.locator('.sidebar-link[data-nav="inbox"]').click();
  await expect(first).toHaveURL(/\/login/);
  await closeAll(ctx);
});

// --- Defect 1.4 ---------------------------------------------------------------------

const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=", "base64");

test("defect 1.4: the formatting toolbar belongs to selected text; a selected image or embedded view has an outline and its own controls", async ({ browser }) => {
  const a = await session(browser, ADA);
  const run = Date.now().toString(36);
  const table = await makeTable(a.page, `Figures ${run}`);
  await a.page.goto("/");
  await a.page.locator("#page .page-actions button:has-text('New document')").click();
  await a.page.waitForURL(/\/d\//);
  await a.page.keyboard.type("Toolbars");
  await a.page.keyboard.press("Enter");
  const editor = a.page.locator(".editor-host.is-ready .ProseMirror");
  await expect(editor).toBeVisible();
  const bubble = a.page.locator(".bubble-menu");
  const controls = a.page.locator(".node-menu");
  const outlined = (sel: string) => editor.locator(sel).evaluate((el) => getComputedStyle(el).outlineStyle !== "none" && parseFloat(getComputedStyle(el).outlineWidth) > 0);

  // Selected text: the formatting toolbar.
  await editor.click();
  await a.page.keyboard.type("Some words to format");
  await a.page.keyboard.press("Shift+Home");
  await expect(bubble).toBeVisible();
  await expect(controls).toBeHidden();

  // An image.
  await a.page.keyboard.press("End");
  await a.page.keyboard.press("Enter");
  await a.page.keyboard.type("/image");
  await expect(a.page.locator(".slash-item.is-active")).toContainText("Image");
  const chooser = a.page.waitForEvent("filechooser");
  await a.page.keyboard.press("Enter");
  await (await chooser).setFiles({ name: "plan.png", mimeType: "image/png", buffer: PNG });
  const img = editor.locator("img");
  await expect(img).toHaveCount(1);
  const src = (await img.getAttribute("src"))!;
  await img.click();
  await expect(img).toHaveClass(/ProseMirror-selectednode/);
  // Not the formatting toolbar: an outline, and the image's own controls.
  await expect(bubble).toBeHidden();
  expect(await outlined("img")).toBe(true);
  await expect(controls).toBeVisible();
  await expect(controls.locator("[data-node-open]")).toHaveAttribute("href", src);
  await expect(controls.locator("[data-node-open]")).toContainText("Open");
  await controls.locator("[data-node-remove]").click();
  await expect(img).toHaveCount(0);
  await expect(controls).toBeHidden();

  // An embedded view.
  await editor.locator("p").first().click();
  await a.page.keyboard.press("End");
  await a.page.keyboard.press("Enter");
  await a.page.keyboard.type("/embed");
  await a.page.locator(".slash-menu .slash-item", { hasText: "Embedded view" }).click();
  const picker = a.page.locator("dialog.embed-picker[open]");
  await picker.locator("input").fill(run);
  await picker.locator("[data-source]", { hasText: run }).click();
  await picker.locator("[data-view-pick]", { hasText: "All rows" }).click();
  await expect(picker).toHaveCount(0);
  const embed = editor.locator(".embed");
  await expect(embed.locator(".embed__name")).toHaveText(`Figures ${run}`);
  await embed.locator(".embed__name").click();
  await expect(embed).toHaveClass(/ProseMirror-selectednode/);
  await expect(bubble).toBeHidden();
  expect(await outlined(".embed")).toBe(true);
  await expect(controls).toBeVisible();
  await expect(controls.locator("[data-node-open]")).toHaveAttribute("href", new RegExp(`/t/${table.id}`));
  await expect(controls.locator("[data-node-open]")).toContainText("Open source");
  // The keyboard reaches the controls and removes the view.
  await controls.locator("[data-node-remove]").focus();
  await a.page.keyboard.press("Enter");
  await expect(embed).toHaveCount(0);
  await expect(controls).toBeHidden();

  // Inside a code block, and across lines without text: no toolbar.
  await editor.locator("p").first().click();
  await a.page.keyboard.press("End");
  await a.page.keyboard.press("Enter");
  await a.page.keyboard.press("Enter");
  await a.page.keyboard.press("Shift+ArrowUp");
  await expect(bubble).toBeHidden();
  await a.page.keyboard.type("/code");
  await expect(a.page.locator(".slash-item.is-active")).toContainText("Code block");
  await a.page.keyboard.press("Enter");
  await a.page.keyboard.type("let answer = 42");
  await a.page.keyboard.press("Shift+Home");
  await expect(editor.locator("pre")).toContainText("let answer = 42");
  await expect(bubble).toBeHidden();
  // And text is still text.
  await editor.locator("p").first().click();
  await a.page.keyboard.press("Shift+Home");
  await expect(bubble).toBeVisible();
  await closeAll(a.ctx);
});

// --- Defect 1.5 ---------------------------------------------------------------------

test("defect 1.5: an empty picker says what is missing: people, rows of the named table, files", async ({ browser }) => {
  const a = await session(browser, ADA);
  const run = Date.now().toString(36);
  const headers = { Origin: baseURL() };
  const target = await makeTable(a.page, `Customers ${run}`);
  const t = await makeTable(a.page, `Orders ${run}`, [{ name: "Customer", kind: "relation", target: target.id }]);
  await addRow(a.page, t, { Name: "Order 1" });
  await a.page.goto(`/t/${t.id}`);
  // A File column, made in the dialog.
  await a.page.locator("button[aria-label='Add a column']").click();
  const dialog = a.page.locator("dialog[open]");
  await dialog.locator("#col-name").fill("Scan");
  await dialog.locator(".kind-option:has-text('File')").click();
  await dialog.locator("button[type=submit]").click();
  await expect(dialog).toHaveCount(0);
  const schema = await (await a.page.request.get(`/api/tables/${t.id}/schema`)).json();
  t.cols["Scan"] = schema.columns.find((c: { name: string }) => c.name === "Scan").id;
  const pop = a.page.locator(".relation-popover");
  const status = pop.locator(".relation-popover__status");
  const cell = (col: number) => gridCell(a.page, "Order 1", col);

  // Rows: the table is named, in italics; a search that finds nothing says so.
  await cell(t.cols["Customer"]).click();
  await expect(status).toHaveText(`No rows in Customers ${run} yet`);
  await expect(status.locator("em")).toHaveText(`Customers ${run}`);
  await pop.locator("input").fill("zzz");
  await expect(status).toHaveText("No matching rows");
  await a.page.keyboard.press("Escape");
  await expect(pop).toHaveCount(0);

  // Files.
  await cell(t.cols["Scan"]).click();
  await expect(status).toHaveText("No files yet");
  await pop.locator("input").fill("zzz");
  await expect(status).toHaveText("No matching files");
  await a.page.keyboard.press("Escape");
  await expect(pop).toHaveCount(0);

  // People: the assignee of a ticket.
  await a.page.goto(`/s/${t.home}?tab=tickets`);
  await a.page.locator(".viewbar [data-new-ticket]").click();
  const panel = a.page.locator("#panel-root .panel");
  await expect(panel).toBeVisible();
  await panel.locator(`.props .prop-name:has-text("Assignee") + .prop-value .relation-picker__value`).click();
  await expect(pop.locator(".relation-option").first()).toBeVisible();
  await pop.locator("input").fill("zzz-nobody");
  await expect(status).toHaveText("No matching people");
  await closeAll(a.ctx);
});
