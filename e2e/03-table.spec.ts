import { expect, test } from "@playwright/test";
import { ADA, BOB, closeAll, ensureUsers, session } from "./helpers";

test.beforeAll(ensureUsers);

test("table edits appear for another user without reload", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);

  // Ada creates a table (she owns it, so she may change its columns).
  await a.page.goto("/");
  await a.page.locator("#page .page-actions button:has-text('New table')").click();
  await a.page.waitForURL(/\/t\//);
  await expect(a.page.locator("textarea.page-title")).toBeFocused();
  await a.page.keyboard.type("Sprint board");
  await b.page.goto(a.page.url());
  const bGrid = b.page.locator(".grid-host");
  await expect(bGrid).toBeVisible();

  // Add a row.
  await a.page.locator(".grid-add-row").click();
  await expect(a.page.locator(".tabulator-cell input.grid-editor")).toBeFocused();
  await a.page.keyboard.type("Write the release notes");
  await a.page.keyboard.press("Enter");
  await expect(bGrid.locator(".tabulator-row")).toContainText("Write the release notes");

  // Edit a cell.
  const cell = a.page.locator(".tabulator-row").first().locator(".tabulator-cell[tabulator-field]").first();
  await cell.click();
  await expect(a.page.locator(".tabulator-cell input.grid-editor")).toBeFocused();
  await a.page.keyboard.press("Control+A");
  await a.page.keyboard.type("Publish the release notes");
  await a.page.keyboard.press("Enter");
  await expect(bGrid.locator(".tabulator-row")).toContainText("Publish the release notes");

  // Add a column.
  await a.page.locator(".grid-add-col").click();
  const d = a.page.locator("dialog[open]");
  await d.locator("#col-name").fill("Owner");
  await d.locator("button[type=submit]").click();
  await expect(d).toBeHidden();
  await expect(b.page.locator(".tabulator-col-title:has-text('Owner')")).toBeVisible();

  // Bob, a writer who does not own the table, gets no column controls.
  await expect(b.page.locator(".grid-add-col")).toHaveCount(0);
  await closeAll(a.ctx, b.ctx);
});
