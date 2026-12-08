import { expect, test, type Page } from "@playwright/test";
import { ADA, BOB, baseURL, closeAll, ensureUsers, homeId, session } from "./helpers";

test.beforeAll(ensureUsers);

const headers = () => ({ Origin: baseURL() });
const token = () => Math.random().toString(36).slice(2, 8);
const shot = async (page: Page, name: string) => {
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/${name}.png` });
};

async function make(page: Page, facet: string, title: string): Promise<string> {
  if (!(await page.locator(".tree-link:has-text('Home')").count())) await page.goto("/");
  const home = await homeId(page);
  const id: string = (await (await page.request.post("/ui/nodes", { form: { container: home, facet }, headers: headers() })).json()).id;
  await page.request.post(`/ui/nodes/${id}/rename`, { form: { title }, headers: headers() });
  return id;
}

const bell = (page: Page) => page.locator('.sidebar-link[data-nav="inbox"]');
const badge = (page: Page) => bell(page).locator(".unread-badge");

test("a mention notifies: the badge rises without a reload and opening clears it; a thread reply notifies the author", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const run = token();
  const channel = await make(a.page, "channel", `ops-${run}`);
  // Earlier tests left notifications behind.
  for (const s of [a, b]) await s.page.request.post("/ui/inbox/read-all", { headers: headers() });

  await b.page.goto("/");
  await expect(bell(b.page)).toBeVisible();
  await expect(badge(b.page)).toHaveCount(0);

  // Ada mentions Bob in the channel.
  await a.page.goto(`/c/${channel}`);
  await a.page.locator("#page [data-composer] .ProseMirror").click();
  await a.page.keyboard.type("Please check the backup @bo");
  await expect(a.page.locator(".mention-menu .mention-item", { hasText: "bob" })).toBeVisible();
  await a.page.keyboard.press("Enter");
  await a.page.keyboard.press("Enter");
  await expect(a.page.locator("#page .msg")).toHaveCount(1);

  // Bob's badge rises without a reload; Ada's does not.
  await expect(badge(b.page)).toHaveText("1");
  await expect(badge(a.page)).toHaveCount(0);

  // The inbox says who did what, where, with the words.
  await bell(b.page).click();
  await expect(b.page).toHaveURL(/\/inbox$/);
  await expect(bell(b.page)).toHaveAttribute("aria-current", "page");
  const item = b.page.locator(".inbox-item.is-unread");
  await expect(item).toHaveCount(1);
  await expect(item).toContainText(`ada mentioned you in ops-${run}`);
  await expect(item.locator(".inbox-item__excerpt")).toContainText("Please check the backup @bob");
  await expect(b.page.locator("[data-inbox-summary]")).toHaveText("1 unread notification");
  await shot(b.page, "inbox");

  // A second one arrives while the inbox is open.
  await a.page.locator("#page [data-composer] .ProseMirror").click();
  await a.page.keyboard.type("And the restore @bo");
  await expect(a.page.locator(".mention-menu .mention-item", { hasText: "bob" })).toBeVisible();
  await a.page.keyboard.press("Enter");
  await a.page.keyboard.press("Enter");
  await expect(item).toHaveCount(2);
  await expect(badge(b.page)).toHaveText("2");

  // Opening one leads to the message and clears it.
  await item.filter({ hasText: "Please check the backup" }).click();
  await expect(b.page).toHaveURL(new RegExp(`/c/${channel}\\?at=`));
  await expect(b.page.locator("#page .msg").first()).toContainText("Please check the backup");
  await expect(badge(b.page)).toHaveText("1");
  // "Mark all read" clears the rest.
  await bell(b.page).click();
  await expect(b.page.locator(".inbox-item.is-unread")).toHaveCount(1);
  await b.page.locator("button:has-text('Mark all read')").click();
  await expect(b.page.locator(".inbox-item.is-unread")).toHaveCount(0);
  await expect(b.page.locator("[data-inbox-summary]")).toHaveText("Everything is read");
  await expect(b.page.locator("button:has-text('Mark all read')")).toBeDisabled();
  await expect(badge(b.page)).toHaveCount(0);

  // Bob replies in a thread: Ada, the author, is notified.
  await b.page.goto(`/c/${channel}`);
  const first = b.page.locator("#page .msgs--channel .msg").first();
  await first.hover();
  await first.locator("[data-msg-action=thread]").click();
  const thread = b.page.locator("#panel-root .panel--thread");
  await thread.locator("[data-composer] .ProseMirror").click();
  await b.page.keyboard.type("Backup is green");
  await b.page.keyboard.press("Enter");
  await expect(thread.locator(".msgs--thread .msg")).toHaveCount(1);
  await expect(badge(a.page)).toHaveText("1");
  await bell(a.page).click();
  const reply = a.page.locator(".inbox-item.is-unread");
  await expect(reply).toContainText(`bob replied in ops-${run}`);
  await expect(reply).toContainText("Backup is green");
  await reply.click();
  await expect(a.page).toHaveURL(new RegExp(`/c/${channel}\\?at=.*thread=`));
  await expect(a.page.locator("#panel-root .panel--thread .msgs--thread .msg")).toContainText("Backup is green");
  await expect(badge(a.page)).toHaveCount(0);
  await closeAll(a.ctx, b.ctx);
});

test("a ticket is made from a message and from a document, and both sides show the link", async ({ browser }) => {
  const a = await session(browser, ADA);
  const run = token();
  const channel = await make(a.page, "channel", `help-${run}`);
  const home = await homeId(a.page);

  // From a message: the hover toolbar, then the place.
  await a.page.goto(`/c/${channel}`);
  await a.page.locator("#page [data-composer] .ProseMirror").click();
  await a.page.keyboard.type(`Order toner ${run}`);
  await a.page.keyboard.press("Enter");
  const msg = a.page.locator("#page .msg").first();
  await msg.hover();
  await msg.locator("[data-msg-action=ticket]").click();
  const dialog = a.page.locator("dialog[data-derive-dialog=ticket][open]");
  await expect(dialog.locator(".dialog__title")).toHaveText(`Make a ticket from “Order toner ${run}”`);
  await shot(a.page, "derive-dialog");
  await dialog.locator(`.picker-row[value="${home}"]`).click();
  await expect(a.page).toHaveURL(/\/k\/[0-9a-f-]+$/);
  const ticketUrl = new URL(a.page.url()).pathname;
  await expect(a.page.locator("#page textarea[data-row-title]")).toHaveValue(`Order toner ${run}`);
  const linked = a.page.locator("#page [data-linked]");
  await expect(linked.locator(".linked__group[data-kind=source]")).toContainText("Made from");
  await expect(linked.locator(".linked__group[data-kind=source] .ref-chip")).toContainText(`Order toner ${run}`);
  // The chip leads back to the message, which says what was made from it.
  await linked.locator(".linked__group[data-kind=source] .ref-chip").click();
  await expect(a.page).toHaveURL(new RegExp(`/c/${channel}`));
  const made = a.page.locator("#page .msg [data-made] .ref-chip");
  await expect(made).toContainText(`Order toner ${run}`);
  await expect(made).toHaveAttribute("href", ticketUrl);

  // From the ticket: a document, by the "more" menu.
  await made.click();
  await expect(a.page).toHaveURL(ticketUrl);
  await a.page.locator("#page .topbar [data-menu-trigger][aria-label='More actions']").click();
  await a.page.locator("#page .menu [data-derive=document]").click();
  const docDialog = a.page.locator("dialog[data-derive-dialog=document][open]");
  await docDialog.locator("[data-picker-filter]").fill("home");
  await docDialog.locator(`.picker-row[value="${home}"]`).click();
  await expect(a.page).toHaveURL(/\/d\/[0-9a-f-]+$/);
  await expect(a.page.locator("#page .page-title")).toHaveValue(`Order toner ${run}`);
  await expect(a.page.locator("#page [data-linked] .linked__group[data-kind=source] .ref-chip")).toContainText(`Order toner ${run}`);
  // And from that document a ticket again; the document lists it.
  const docUrl = new URL(a.page.url()).pathname;
  await a.page.locator("#page .topbar [data-menu-trigger][aria-label='More actions']").click();
  await a.page.locator("#page .menu [data-derive=ticket]").click();
  await a.page.locator(`dialog[data-derive-dialog=ticket][open] .picker-row[value="${home}"]`).click();
  await expect(a.page).toHaveURL(/\/k\/[0-9a-f-]+$/);
  await a.page.goto(docUrl);
  await expect(a.page.locator("#page [data-linked] .linked__group[data-kind=derived]")).toContainText("Made from this");
  await shot(a.page, "derived-document");
  await closeAll(a.ctx);
});
