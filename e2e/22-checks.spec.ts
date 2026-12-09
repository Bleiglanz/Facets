// The behaviour the review could not confirm (implementation3.md section 2), one test
// per item, each written before any change to the code.
import { expect, test, type Page } from "@playwright/test";
import { ADA, BOB, baseURL, closeAll, ensureUsers, homeId, session } from "./helpers";

test.beforeAll(ensureUsers);

const headers = () => ({ Origin: baseURL() });

/** Ada's document in Home, restricted to her, with Bob at `level` (3 comment, 7 edit). */
async function sharedDoc(page: Page, title: string, level: number) {
  const home = await homeId(page);
  const doc: string = (await (await page.request.post("/ui/nodes", { form: { container: home, facet: "document" }, headers: headers() })).json()).id;
  await page.request.post(`/ui/nodes/${doc}/rename`, { form: { title }, headers: headers() });
  await page.goto(`/d/${doc}`);
  await page.locator("#page .topbar button:has-text('Share')").click();
  const dialog = page.locator("dialog[open]");
  await dialog.locator("button:has-text('Restrict access')").click();
  await expect(dialog).toContainText("Restricted");
  await dialog.locator("[data-share-search]").fill("bob");
  await dialog.locator(".share-suggest [data-label='bob']").click();
  await dialog.locator("[data-share-add] select[name=rights]").selectOption(String(level));
  await dialog.locator("[data-share-submit]").click();
  await expect(dialog.locator(".share-list select[aria-label='Access for bob']")).toHaveValue(String(level));
  await dialog.locator("button:has-text('Done')").click();
  return doc;
}

/** Ada sets Bob's level in the share dialog of the page she has open. */
async function setLevel(page: Page, level: number) {
  await page.locator("#page .topbar button:has-text('Share')").click();
  const dialog = page.locator("dialog[open]");
  const select = dialog.locator(".share-list select[aria-label='Access for bob']");
  // The dialog's controls are wired a moment after it shows (htmx settles): wait for that.
  await expect.poll(() => select.evaluate((el) => "htmx-internal-data" in el)).toBe(true);
  const saved = page.waitForResponse((r) => r.url().includes("/grant") && r.request().method() === "POST");
  await select.selectOption(String(level));
  expect((await saved).status()).toBe(200);
  await expect(dialog.locator(".share-list select[aria-label='Access for bob']")).toHaveValue(String(level));
  await dialog.locator("button:has-text('Done')").click();
  await expect(dialog).toHaveCount(0);
}

test("check 1: rights withdrawn while the page is open make it read-only within five seconds, and back", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const doc = await sharedDoc(a.page, "Minutes", 7);
  const aEditor = a.page.locator(".document .editor-host.is-ready .ProseMirror").first();
  await expect(aEditor).toBeVisible();

  // Bob is editing.
  await b.page.goto(`/d/${doc}`);
  const bEditor = b.page.locator(".document .editor-host.is-ready .ProseMirror").first();
  const bTitle = b.page.locator(".document [data-title-input]");
  await expect(bEditor).toHaveAttribute("contenteditable", "true");
  await bEditor.click();
  await b.page.keyboard.type("Bob writes while he may.");
  await expect(aEditor).toContainText("Bob writes while he may.");
  let loads = 0;
  b.page.on("load", () => loads++);

  // Ada lowers him to "Can comment". Nobody reloads anything.
  await setLevel(a.page, 3);
  const changed = Date.now();
  await expect(bEditor).toHaveAttribute("contenteditable", "false", { timeout: 5000 });
  await expect(bTitle).toHaveAttribute("readonly", "", { timeout: 5000 });
  expect(Date.now() - changed).toBeLessThan(5000);
  // Typing does nothing now, here or there.
  await bEditor.click();
  await b.page.keyboard.type(" And after it.");
  await expect(bEditor).not.toContainText("And after it.");
  // The comment box is usable.
  const bComments = b.page.locator("#comments");
  await bComments.locator("[data-composer] .ProseMirror").click();
  await b.page.keyboard.type("May I have it back?");
  await b.page.keyboard.press("Enter");
  await expect(bComments.locator(".msg")).toContainText("May I have it back?");
  await expect(a.page.locator("#comments .msg")).toContainText("May I have it back?");
  await expect(aEditor).not.toContainText("And after it.");
  // Nothing typed after the change is stored.
  await a.page.waitForTimeout(2600);
  const stored = await (await a.page.request.get(`/d/${doc}`)).text();
  expect(stored).toContain("Bob writes while he may.");
  expect(stored).not.toContain("And after it.");

  // Raised again: editing comes back without a reload.
  await setLevel(a.page, 7);
  await expect(bEditor).toHaveAttribute("contenteditable", "true", { timeout: 5000 });
  await expect(bTitle).not.toHaveAttribute("readonly", "");
  await bEditor.click();
  await b.page.keyboard.press("Control+End");
  await b.page.keyboard.type(" Back again.");
  await expect(aEditor).toContainText("Back again.");
  expect(loads).toBe(0);
  await closeAll(a.ctx, b.ctx);
});
