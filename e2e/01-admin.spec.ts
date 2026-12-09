import { expect, test } from "@playwright/test";
import { ADA, BOB, MASTER, login } from "./helpers";

test("the login page asks the server for nothing it would be refused", async ({ page }) => {
  const refused: string[] = [];
  page.on("response", (r) => {
    if (r.status() >= 400) refused.push(`${r.status()} ${new URL(r.url()).pathname}`);
  });
  await page.goto("/login");
  await expect(page.locator("input[name=username]")).toBeVisible();
  await page.waitForLoadState("networkidle");
  // The unread counts are fetched a moment after the page starts.
  await page.waitForTimeout(600);
  expect(refused).toEqual([]);
});

test("master signs in, creates two users and signs out", async ({ page }) => {
  await login(page, MASTER);
  await page.locator(".user-button").click();
  await page.locator(".menu-item:has-text('Users and groups')").click();
  await expect(page.locator("h1")).toHaveText("Users and groups");

  for (const u of [ADA, BOB]) {
    await page.locator("button:has-text('New user')").click();
    const dialog = page.locator("dialog[open]");
    await dialog.locator("#nu-name").fill(u.name);
    await dialog.locator("#nu-pw").fill(u.password);
    await dialog.locator("button:has-text('Create user')").click();
    await expect(page.locator(".form-success")).toContainText(`Created user “${u.name}”`);
    await expect(page.locator(`#admin-users td .cell-user:has-text("${u.name}")`)).toBeVisible();
  }
  await expect(page.locator(".admin-toolbar__count")).toHaveText("2 active users");

  await page.locator(".user-button").click();
  await page.locator(".menu-item:has-text('Sign out')").click();
  await expect(page).toHaveURL(/\/login/);

  // The new users can sign in; they do not reach the admin pages.
  await login(page, ADA);
  const r = await page.goto("/admin/users");
  expect(r!.status()).toBe(404);
});
