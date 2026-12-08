import { expect, test, type Locator, type Page } from "@playwright/test";
import { ADA, BOB, baseURL, closeAll, ensureUsers, homeId, session } from "./helpers";

test.beforeAll(ensureUsers);

/** Opens a tree node, retried across live re-renders of the sidebar. */
async function expand(page: Page, item: Locator, inside: Locator) {
  await expect(async () => {
    if (!(await inside.isVisible()) && (await item.getAttribute("aria-expanded")) !== "true") {
      await item.locator(":scope > .tree-row .tree-toggle").click({ timeout: 1_000 });
    }
    await expect(inside).toBeVisible({ timeout: 1_500 });
  }).toPass({ timeout: 15_000 });
}

test("chat: a message arrives live with an unread badge, and is answered in a thread", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const headers = { Origin: baseURL() };

  // A space of its own, so that other tests' pages do not get in the way.
  const home = await homeId(a.page);
  const space: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "space" }, headers })).json()).id;
  await a.page.request.post(`/ui/nodes/${space}/rename`, { form: { title: "Chat room" }, headers });

  // Ada creates the channel from the space page and names it.
  await a.page.goto(`/s/${space}`);
  await a.page.locator("#page .page-actions button:has-text('New channel')").click();
  await a.page.waitForURL(/\/c\//);
  const channelUrl = new URL(a.page.url()).pathname;
  const channel = channelUrl.split("/").pop()!;
  const name = a.page.locator("#page textarea.channel__name");
  await expect(name).toBeFocused();
  await a.page.keyboard.type("launch");
  await a.page.keyboard.press("Enter");
  await expect(a.page.locator(".sidebar .tree-item[data-facet=channel] .tree-title", { hasText: "launch" })).toBeVisible();
  await expect(a.page.locator("#page .channel__members")).toContainText("members");
  await expect(a.page.locator("#page .msgs")).toContainText("No messages yet.");

  // Bob is somewhere else, with the space collapsed in his sidebar.
  await b.page.goto("/");
  const bHome = b.page.locator(`.sidebar .tree-item[data-id="${home}"]`);
  await expect(bHome).toBeVisible();
  await expect(b.page.locator("#sidebar-nav .unread-badge")).toHaveCount(0);

  // Ada posts. Bob's sidebar shows it without a reload: a dot on the collapsed space...
  const aEditor = a.page.locator("#page [data-composer] .ProseMirror");
  await aEditor.click();
  await a.page.keyboard.type("Hello team");
  await a.page.keyboard.press("Enter");
  await expect(a.page.locator("#page .msg")).toHaveCount(1);
  await expect(a.page.locator("#sidebar-nav .unread-badge")).toHaveCount(0);
  await expect(bHome.locator(":scope > .tree-row .unread-dot")).toBeVisible();

  // ... and, once the channel is on screen, bold with a count.
  const bSpace = b.page.locator(`.sidebar .tree-item[data-id="${space}"]`);
  await expand(b.page, bHome, bSpace);
  const bChannel = b.page.locator(`.sidebar .tree-item[data-id="${channel}"]`);
  await expand(b.page, bSpace, bChannel);
  await expect(bChannel.locator(":scope > .tree-row")).toHaveClass(/is-unread/);
  await expect(bChannel.locator(".unread-badge")).toHaveText("1");
  await expect(b.page.locator(".sidebar .unread-dot")).toHaveCount(0);

  // Opening the channel reads it: the badge goes away.
  await bChannel.locator(".tree-link").click();
  await b.page.waitForURL(channelUrl);
  await expect(b.page.locator("#page .msg")).toContainText("Hello team");
  await expect(b.page.locator("#sidebar-nav .unread-badge")).toHaveCount(0);

  // A message that arrives while Bob is reading shows at once and leaves no badge.
  await aEditor.click();
  await a.page.keyboard.type("Standup at ten");
  await a.page.keyboard.press("Enter");
  await expect(b.page.locator("#page .msgs--channel .msg")).toHaveCount(2);
  await expect(b.page.locator("#page .msgs--channel .msg").nth(1)).toContainText("Standup at ten");
  await b.page.waitForTimeout(1_000);
  await expect(b.page.locator("#sidebar-nav .unread-badge")).toHaveCount(0);

  // Bob answers in a thread.
  const bSecond = b.page.locator("#page .msgs--channel .msg").nth(1);
  await bSecond.hover();
  await bSecond.locator("[data-msg-action=thread]").click();
  const bThread = b.page.locator("#panel-root .panel--thread");
  await expect(bThread).toBeVisible();
  await expect(bThread.locator("[data-thread-root]")).toContainText("Standup at ten");
  await expect(bThread.locator(".msgs--thread")).toContainText("No replies yet.");
  await bThread.locator("[data-composer] .ProseMirror").click();
  await b.page.keyboard.type("Make it a quarter past");
  await b.page.keyboard.press("Enter");
  await expect(bThread.locator(".msgs--thread .msg")).toHaveCount(1);
  // The reply is not a channel message.
  await expect(b.page.locator("#page .msgs--channel .msg")).toHaveCount(2);

  // Ada sees the reply count appear, opens the thread and answers; Bob gets it live.
  const aSecond = a.page.locator("#page .msgs--channel .msg").nth(1);
  await expect(aSecond.locator(".msg__thread")).toContainText("1 reply");
  await aSecond.locator(".msg__thread").click();
  const aThread = a.page.locator("#panel-root .panel--thread");
  await expect(aThread.locator(".msgs--thread .msg")).toContainText("Make it a quarter past");
  await aThread.locator("[data-composer] .ProseMirror").click();
  await a.page.keyboard.type("Fine");
  await a.page.keyboard.press("Enter");
  await expect(bThread.locator(".msgs--thread .msg")).toHaveCount(2);
  await expect(bSecond.locator(".msg__thread")).toContainText("2 replies");

  // Bob leaves; the thread closes with the channel. A new message is unread for him, and
  // the channel opens at a "New" line above it.
  await b.page.locator(`.sidebar .tree-item[data-id="${space}"] > .tree-row .tree-link`).click();
  await b.page.waitForURL(`/s/${space}`);
  await expect(b.page.locator("#panel-root .panel")).toHaveCount(0);
  await a.page.locator("#panel-root [data-close-panel]").click();
  await aEditor.click();
  await a.page.keyboard.type("Third message");
  await a.page.keyboard.press("Enter");
  await expect(bChannel.locator(".unread-badge")).toHaveText("1");
  await bChannel.locator(".tree-link").click();
  await b.page.waitForURL(channelUrl);
  const line = b.page.locator("#page .msg-new");
  await expect(line).toHaveCount(1);
  await expect(b.page.locator("#page .msg-new + .msg")).toContainText("Third message");
  await expect(b.page.locator("#sidebar-nav .unread-badge")).toHaveCount(0);

  // The copied link of a message opens the channel at that message.
  const r = await b.page.request.get(`/m/${await bSecond.getAttribute("data-id")}`, { maxRedirects: 0 });
  expect(r.status()).toBe(303);
  await b.page.goto(r.headers()["location"]);
  await expect(b.page.locator("#page .msg.is-target")).toContainText("Standup at ten");

  await closeAll(a.ctx, b.ctx);
});

test("direct messages: started from the sidebar, private to the two, live for the other side", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  await a.page.goto("/");
  await b.page.goto("/");
  await expect(a.page.locator("#dm-root")).toContainText("Direct messages");

  // Bob starts a conversation with Ada from the "+" of the section.
  await b.page.locator("#dm-root button[aria-label='New direct message']").click();
  const dialog = b.page.locator("dialog[open]");
  await dialog.locator("[data-picker-filter]").fill("ad");
  await expect(dialog.locator(".picker-item:visible")).toHaveCount(1);
  await dialog.locator(".picker-row:visible").click();
  await b.page.waitForURL(/\/c\//);
  const url = new URL(b.page.url()).pathname;
  await expect(b.page.locator("#page .channel__name")).toHaveText("ada");
  await expect(b.page.locator("#page .channel__header")).toContainText("Only the two of you");
  await expect(b.page.locator("#dm-root .dm-link.is-current")).toContainText("ada");
  // No sharing, renaming or deleting of a direct conversation.
  await expect(b.page.locator("#page .topbar button:has-text('Share')")).toHaveCount(0);
  await expect(b.page.locator("#page [data-title-input]")).toHaveCount(0);

  // Ada's sidebar gets the conversation, then the unread count, without a reload.
  await expect(a.page.locator("#dm-root .dm-link", { hasText: "bob" })).toBeVisible();
  await b.page.locator("#page [data-composer] .ProseMirror").click();
  await b.page.keyboard.type("Got a minute?");
  await b.page.keyboard.press("Enter");
  const aLink = a.page.locator("#dm-root .dm-link", { hasText: "bob" });
  await expect(aLink.locator(".unread-badge")).toHaveText("1");
  await expect(aLink).toHaveClass(/is-unread/);
  await aLink.click();
  await a.page.waitForURL(url);
  await expect(a.page.locator("#page .msg")).toContainText("Got a minute?");
  await expect(a.page.locator("#dm-root .unread-badge")).toHaveCount(0);

  // Opening it again from the other side leads to the same conversation.
  await a.page.goto("/");
  await a.page.locator("#dm-root button[aria-label='New direct message']").click();
  await a.page.locator("dialog[open] [data-picker-filter]").fill("bob");
  await a.page.keyboard.press("Enter");
  await a.page.waitForURL(url);

  await closeAll(a.ctx, b.ctx);
});
