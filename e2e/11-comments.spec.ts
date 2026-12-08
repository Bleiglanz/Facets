import { expect, test } from "@playwright/test";
import { ADA, BOB, baseURL, closeAll, ensureUsers, homeId, session } from "./helpers";

test.beforeAll(ensureUsers);

test("a comment-only user comments on a document they cannot edit, live for both", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const headers = { Origin: baseURL() };

  // Ada's document, restricted; Bob gets "Can comment" in the share dialog.
  const home = await homeId(a.page);
  const doc: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "document" }, headers })).json()).id;
  await a.page.request.post(`/ui/nodes/${doc}/rename`, { form: { title: "Launch notes" }, headers });
  await a.page.goto(`/d/${doc}`);
  await a.page.locator("#page .topbar button:has-text('Share')").click();
  const dialog = a.page.locator("dialog[open]");
  await dialog.locator("button:has-text('Restrict access')").click();
  await expect(dialog).toContainText("Restricted");
  await dialog.locator("[data-share-search]").fill("bob");
  await dialog.locator(".share-suggest [data-label='bob']").click();
  await dialog.locator("[data-share-add] select[name=rights]").selectOption({ label: "Can comment" });
  await dialog.locator("[data-share-submit]").click();
  await expect(dialog.locator(".share-list")).toContainText("bob");
  await expect(dialog.locator(".share-list select[aria-label='Access for bob']")).toHaveValue("3");
  await dialog.locator("button:has-text('Done')").click();

  // Bob: the document is read-only for him, the comments are not.
  await b.page.goto(`/d/${doc}`);
  await expect(b.page.locator(".document .ProseMirror").first()).toHaveAttribute("contenteditable", "false");
  await expect(b.page.locator(".document [data-title-input]")).toHaveAttribute("readonly", "");
  const bComments = b.page.locator("#comments");
  await expect(bComments).toContainText("No comments yet.");
  const bEditor = bComments.locator("[data-composer] .ProseMirror");
  await expect(bEditor).toBeVisible();
  await expect(bComments.locator("[data-composer-send]")).toBeDisabled();

  // Shift+Enter breaks the line, Enter sends.
  await bEditor.click();
  await b.page.keyboard.type("First line");
  await b.page.keyboard.press("Shift+Enter");
  await b.page.keyboard.type("second line");
  await expect(bComments.locator("[data-composer-send]")).toBeEnabled();
  await b.page.keyboard.press("Enter");
  const bMsg = bComments.locator(".msg").first();
  await expect(bMsg).toContainText("First line");
  await expect(bMsg.locator(".msg__body br")).toHaveCount(1);
  await expect(bEditor).toHaveText("");
  await expect(bComments.locator("[data-msg-empty]")).toBeHidden();

  // Ada sees it without a reload.
  const aComments = a.page.locator("#comments");
  await expect(aComments.locator(".msg")).toHaveCount(1);
  await expect(aComments.locator(".msg")).toContainText("second line");

  // "@" offers people; the mention is rendered by the server with the current name.
  await bEditor.click();
  await b.page.keyboard.type("Thanks @ad");
  const menu = b.page.locator(".mention-menu");
  await expect(menu.locator(".slash-item.is-active")).toContainText("ada");
  await b.page.keyboard.press("Enter");
  await expect(bEditor.locator(".mention")).toHaveText("@ada");
  await b.page.keyboard.type("for the notes");
  await b.page.keyboard.press("Enter");
  await expect(bComments.locator(".msg")).toHaveCount(2);
  await expect(bComments.locator(".msg").nth(1).locator(".mention")).toHaveText("@ada");
  // The second message continues the first: one avatar and name for both.
  await expect(bComments.locator(".msg").nth(1)).toHaveClass(/msg--cont/);
  await expect(aComments.locator(".msg")).toHaveCount(2);

  // Up arrow in the empty composer edits the last own message; Enter saves.
  await bEditor.click();
  await b.page.keyboard.press("ArrowUp");
  const edit = bComments.locator(".msg__edit .ProseMirror");
  await expect(edit).toBeFocused();
  await b.page.keyboard.type(" again");
  await b.page.keyboard.press("Enter");
  await expect(bComments.locator(".msg__edit")).toHaveCount(0);
  await expect(bComments.locator(".msg").nth(1)).toContainText("for the notes again");
  await expect(bComments.locator(".msg").nth(1)).toContainText("(edited)");
  await expect(aComments.locator(".msg").nth(1)).toContainText("for the notes again");

  // Escape cancels an edit and keeps the text.
  await bComments.locator(".msg").first().hover();
  await bComments.locator(".msg").first().locator("[data-msg-action=edit]").click();
  await expect(bComments.locator(".msg__edit .ProseMirror")).toBeFocused();
  await b.page.keyboard.type("discard me");
  await b.page.keyboard.press("Escape");
  await expect(bComments.locator(".msg__edit")).toHaveCount(0);
  await expect(bComments.locator(".msg").first()).not.toContainText("discard me");

  // Ada, who administers the document, may delete Bob's comment but not edit it.
  const aFirst = aComments.locator(".msg").first();
  await aFirst.hover();
  await expect(aFirst.locator("[data-msg-action=edit]")).toHaveCount(0);
  await aFirst.locator("[data-msg-action=delete]").click();
  const confirm = a.page.locator("dialog[open]");
  await expect(confirm).toContainText("Delete this message?");
  await confirm.locator("button:has-text('Delete')").click();
  await expect(aComments.locator(".msg")).toHaveCount(1);
  await expect(bComments.locator(".msg")).toHaveCount(1);
  await expect(bComments.locator(".msg")).toContainText("for the notes again");

  // Ada answers; Bob gets it live.
  await aComments.locator("[data-composer] .ProseMirror").click();
  await a.page.keyboard.type("You are welcome");
  await aComments.locator("[data-composer-send]").click();
  await expect(bComments.locator(".msg")).toHaveCount(2);
  await expect(bComments.locator(".msg").nth(1)).toContainText("You are welcome");

  // With "Can view" Bob reads the comments but gets no composer.
  const r = await a.page.request.post(`/ui/share/${doc}/grant`, { form: { principal: await b.page.locator("body").getAttribute("data-user") as string, rights: "1" }, headers });
  expect(r.status()).toBe(200);
  await b.page.reload();
  await expect(b.page.locator("#comments .msg")).toHaveCount(2);
  await expect(b.page.locator("#comments [data-composer]")).toHaveCount(0);
  await expect(b.page.locator("#comments")).toContainText("but not add any");

  await closeAll(a.ctx, b.ctx);
});

test("comments on a row in the side panel", async ({ browser }) => {
  const a = await session(browser, ADA);
  const headers = { Origin: baseURL() };
  const home = await homeId(a.page);
  const t: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "datatable" }, headers })).json()).id;
  await a.page.request.post(`/ui/nodes/${t}/rename`, { form: { title: "Candidates" }, headers });
  const schema = await (await a.page.request.get(`/api/tables/${t}/schema`)).json();
  const row = await a.page.request.post(`/api/tables/${t}/rows`, { data: { [String(schema.columns[0].id)]: "Grace" }, headers });
  expect(row.status()).toBe(201);

  await a.page.goto(`/t/${t}`);
  const line = a.page.locator(".tabulator-row").first();
  await line.hover();
  await line.locator(".grid-open").click();
  const panel = a.page.locator("#panel-root .panel");
  await expect(panel.locator("#comments")).toContainText("No comments yet.");
  await panel.locator("[data-composer] .ProseMirror").click();
  await a.page.keyboard.type("Strong candidate");
  await a.page.keyboard.press("Enter");
  await expect(panel.locator(".msg")).toHaveCount(1);

  // The same comment on the row's own page.
  const rowId = (await row.json()).id;
  await a.page.goto(`/t/${t}/r/${rowId}`);
  await expect(a.page.locator("#comments .msg")).toContainText("Strong candidate");
  await closeAll(a.ctx);
});
