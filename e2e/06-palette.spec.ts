import { expect, test } from "@playwright/test";
import { ADA, ensureUsers, login } from "./helpers";

test.beforeAll(ensureUsers);

test("quick open finds a document by a word from its text", async ({ page }) => {
  await login(page, ADA);
  await page.keyboard.press("Control+k");
  const palette = page.locator("dialog.palette[open]");
  await expect(palette).toBeVisible();
  await expect(palette.locator(".palette__section")).toHaveText("Recently changed");

  // "workflow" occurs only in the text of the seeded Welcome document.
  await palette.locator(".palette__input").fill("workflow");
  const hit = palette.locator(".palette__item", { hasText: "Welcome" });
  await expect(hit).toBeVisible();
  await expect(hit.locator("mark")).toHaveText(/workflow/i);
  await expect(hit).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("Enter");
  await expect(palette).toBeHidden();
  await page.waitForURL(/\/d\//);
  await expect(page.locator("textarea.page-title")).toHaveValue("Welcome");

  // Esc closes; arrows move the selection.
  await page.keyboard.press("Control+k");
  await expect(palette).toBeVisible();
  await expect(palette.locator(".palette__item").first()).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("ArrowDown");
  await expect(palette.locator(".palette__item").nth(1)).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("Escape");
  await expect(palette).toBeHidden();
});
