import { expect, test } from "@playwright/test";
import { ADA, BOB, closeAll, ensureUsers, session, waitSaved } from "./helpers";

test.beforeAll(ensureUsers);

test("two users edit one document at the same time", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);

  await a.page.goto("/");
  await a.page.locator("#page .page-actions button:has-text('New document')").click();
  await a.page.waitForURL(/\/d\//);
  await a.page.keyboard.type("Pairing notes");
  await a.page.keyboard.press("Enter"); // into the body
  const url = a.page.url();

  await b.page.goto(url);
  const ea = a.page.locator(".editor-host.is-ready .ProseMirror");
  const eb = b.page.locator(".editor-host.is-ready .ProseMirror");
  await expect(ea).toBeVisible();
  await expect(eb).toBeVisible();

  await ea.click();
  await a.page.keyboard.type("Ada writes the first line.");
  await a.page.keyboard.press("Enter");
  await expect(eb).toContainText("Ada writes the first line.");

  // Both type at the same time, in different paragraphs.
  await eb.locator("p").first().click();
  await b.page.keyboard.press("End");
  await Promise.all([
    a.page.keyboard.type("Ada keeps typing here.", { delay: 15 }),
    b.page.keyboard.type(" Bob adds to it.", { delay: 15 }),
  ]);
  for (const e of [ea, eb]) {
    await expect(e).toContainText("Ada keeps typing here.");
    await expect(e).toContainText("Bob adds to it.");
  }
  // Each sees the other's named caret, and the other's avatar in the presence list.
  await expect(a.page.locator(".collab-caret").filter({ hasText: "bob" })).toBeVisible();
  await expect(b.page.locator(".collab-caret").filter({ hasText: "ada" })).toBeVisible();
  await expect(a.page.locator("#presence .avatar")).toHaveCount(1);

  await waitSaved(a.page);
  await waitSaved(b.page);
  await Promise.all([a.page.reload(), b.page.reload()]);
  for (const p of [a.page, b.page]) {
    const e = p.locator(".editor-host.is-ready .ProseMirror");
    await expect(e).toContainText("Ada writes the first line. Bob adds to it.");
    await expect(e).toContainText("Ada keeps typing here.");
  }
  await closeAll(a.ctx, b.ctx);
});
