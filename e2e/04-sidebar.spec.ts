import { expect, test, type Page } from "@playwright/test";
import { ADA, ensureUsers, login } from "./helpers";

test.beforeAll(ensureUsers);

function treeItem(page: Page, title: string) {
  return page.locator(".sidebar .tree-item").filter({ has: page.locator(`:scope > .tree-row .tree-title:text-is("${title}")`) });
}

/** Opens a menu of a tree row (retrying if a live refresh re-renders the tree) and picks an item. */
async function rowMenu(page: Page, title: string, trigger: string, action: string) {
  const row = treeItem(page, title).locator(":scope > .tree-row");
  const item = row.locator(`.menu-item:has-text("${action}")`);
  await expect(async () => {
    await row.hover();
    if (!(await item.isVisible())) await row.locator(`button[aria-label="${trigger}"]`).click();
    await item.click({ timeout: 1_000 });
  }).toPass({ timeout: 15_000 });
}

const itemMenu = (page: Page, title: string, action: string) => rowMenu(page, title, `More actions for ${title}`, action);
const addInside = (page: Page, title: string, what: string) => rowMenu(page, title, `Add inside ${title}`, what);

test("sidebar: create nested, rename inline, move, delete and undo", async ({ page }) => {
  await login(page, ADA);
  await page.goto("/");

  // A document in Home, then one nested inside it; each opens with its title focused.
  await addInside(page, "Home", "New document");
  await page.waitForURL(/\/d\//);
  await expect(page.locator("textarea.page-title")).toBeFocused();
  await page.keyboard.type("Outer page");
  await expect(treeItem(page, "Outer page")).toBeVisible();

  const outerUrl = page.url();
  await addInside(page, "Outer page", "New document");
  await page.waitForURL((u) => /\/d\//.test(u.pathname) && !outerUrl.includes(u.pathname));
  const childUrl = page.url();
  await expect(treeItem(page, "Outer page").locator(".tree-children .tree-title:text-is('Untitled')")).toBeVisible();

  // Rename inline: Enter saves.
  await itemMenu(page, "Untitled", "Rename");
  const input = page.locator(".sidebar input.tree-rename");
  await expect(input).toBeFocused();
  await input.fill("Inner page");
  await input.press("Enter");
  await expect(treeItem(page, "Inner page")).toBeVisible();
  await expect(page.locator("textarea.page-title")).toHaveValue("Inner page");
  // Esc cancels.
  await itemMenu(page, "Inner page", "Rename");
  await page.locator(".sidebar input.tree-rename").fill("Not this");
  await page.keyboard.press("Escape");
  await expect(treeItem(page, "Inner page")).toBeVisible();

  // Move it from "Outer page" to Home.
  await itemMenu(page, "Inner page", "Move to");
  const dialog = page.locator("dialog[open]");
  await expect(dialog.locator(".picker-row:has-text('Inner page')")).toBeDisabled();
  await dialog.locator(".picker-row", { hasText: /^Home/ }).first().click();
  await expect(dialog).toBeHidden();
  const homeChildren = treeItem(page, "Home").locator(":scope > .tree-children > .tree-item > .tree-row .tree-title");
  await expect(homeChildren.filter({ hasText: /^Inner page$/ })).toHaveCount(1);
  await expect(page.locator(".breadcrumb")).not.toContainText("Outer page");

  // Delete with Undo.
  await itemMenu(page, "Inner page", "Delete");
  await expect(treeItem(page, "Inner page")).toHaveCount(0);
  await page.locator(".toast__action:has-text('Undo')").click();
  await expect(treeItem(page, "Inner page")).toBeVisible();
  await page.goto(childUrl);
  await expect(page.locator("textarea.page-title")).toHaveValue("Inner page");
});
