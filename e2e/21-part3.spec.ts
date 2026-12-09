// Part 3 (implementation3.md): the defects of section 1, the checks of section 2 and the
// link rule of section 3, each from the user's side.

import { expect, test } from "@playwright/test";
import { ADA, closeAll, ensureUsers, session } from "./helpers";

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
