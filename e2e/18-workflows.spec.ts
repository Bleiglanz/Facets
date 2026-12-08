import { expect, test, type Page } from "@playwright/test";
import { ADA, MASTER, addRow, baseURL, closeAll, ensureUsers, homeId, makeTable, session } from "./helpers";

test.beforeAll(ensureUsers);

const headers = () => ({ Origin: baseURL() });
const token = () => Math.random().toString(36).slice(2, 8);
const shot = async (page: Page, name: string) => {
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/${name}.png`, fullPage: true });
};

test("the master builds a workflow, makes it a table's default, and a state in use cannot be removed", async ({ browser }) => {
  const m = await session(browser, MASTER);
  const a = await session(browser, ADA);
  const run = token();
  const t = await makeTable(a.page, `Contracts ${run}`, []);
  const before = await addRow(a.page, t, { Name: "Before" });

  // A new workflow starts with two states; the master names it and adds a third.
  await m.page.goto("/admin/workflows");
  await expect(m.page.locator("#admin-workflows .data-table")).toContainText("document review");
  await m.page.locator("a:has-text('New workflow')").click();
  await expect(m.page).toHaveURL(/\/admin\/workflows\/new$/);
  const editor = m.page.locator("[data-workflow-editor] form");
  await expect(editor.locator(".wf-state")).toHaveCount(2);
  // Saving without a name says what is missing.
  await editor.locator("button[type=submit]").click();
  await expect(editor.locator("[data-error]")).toContainText("Give the workflow a name.");
  await editor.locator("#wf-name").fill(`Approval ${run}`);
  await editor.locator("[data-act=add]").click();
  const added = editor.locator(".wf-state").nth(2);
  await expect(added.locator("[data-f=name]")).toBeFocused();
  await m.page.keyboard.type("Review");
  await added.locator("[data-f=category]").selectOption("active");
  // Order: Open, Review, Done.
  await added.locator("[data-act=up]").click();
  await expect(editor.locator(".wf-state [data-f=name]").nth(1)).toHaveValue("Review");
  await expect(editor.locator(".wf-matrix thead th")).toHaveText(["FromTo", "Open", "Review", "Done"]);
  // Transitions: Open → Review for writers, Review → Done for admins, Review → Open.
  await editor.locator("[aria-label='Allow Open to Done']").uncheck();
  await editor.locator("[aria-label='Allow Done to Open']").uncheck();
  await editor.locator("[aria-label='Allow Open to Review']").check();
  await editor.locator("[aria-label='Allow Review to Open']").check();
  await editor.locator("[aria-label='Allow Review to Done']").check();
  await editor.locator("[aria-label='Right needed for Review to Done']").selectOption("8");
  await expect(editor.locator("[aria-label='Right needed for Open to Done']")).toBeHidden();
  await shot(m.page, "workflow-editor");
  await editor.locator("button[type=submit]").click();
  await expect(m.page).toHaveURL(/\/admin\/workflows\/\d+\?saved=1$/);
  await expect(m.page.locator("#admin-workflow .form-success")).toContainText("Saved");
  // It comes back as saved.
  const again = m.page.locator("[data-workflow-editor] form");
  await expect(again.locator(".wf-state [data-f=name]").nth(2)).toHaveValue("Done");
  await expect(again.locator("[aria-label='Allow Review to Done']")).toBeChecked();
  await expect(again.locator("[aria-label='Right needed for Review to Done']")).toHaveValue("8");
  await expect(again.locator("[aria-label='Allow Open to Done']")).not.toBeChecked();

  // The default of Ada's table; the page says whom the change concerns.
  await m.page.locator("a:has-text('All workflows')").click();
  await expect(m.page.locator("#admin-defaults")).toContainText("objects created from then on");
  // The page that was just swapped in takes a moment to wire up its forms.
  await m.page.waitForFunction(() => !document.querySelector(".htmx-settling, .htmx-swapping, .htmx-request"));
  await m.page.locator(`select[data-default-for="Contracts ${run}"]`).selectOption({ label: `Approval ${run}` });
  await expect(m.page.locator("#admin-workflows .form-success")).toContainText("objects created from now on");
  await expect(m.page.locator("#admin-workflows tr", { hasText: `Approval ${run}` }).locator("[data-used]")).toContainText(`Contracts ${run}`);
  await shot(m.page, "workflows");

  // Ada's new row starts in "Open" and moves along the allowed transitions; the old row has no state.
  const row = await addRow(a.page, t, { Name: "After" });
  await a.page.goto(`/t/${t.id}/r/${row}`);
  const state = a.page.locator("#page [data-state-of]");
  await expect(state).toContainText("Open");
  await state.locator("[data-menu-trigger]").click();
  await expect(state.locator(".menu-item")).toHaveText(["Review"]);
  await state.locator(".menu-item", { hasText: "Review" }).click();
  await expect(a.page.locator("#page [data-state-of]")).toContainText("Review");
  await a.page.goto(`/t/${t.id}/r/${before}`);
  await expect(a.page.locator("#page textarea[data-row-title]")).toHaveValue("Before");
  await expect(a.page.locator("#page [data-state-of]")).toHaveCount(0);

  // "Review" now holds one object: the editor says so and refuses to remove it.
  await m.page.locator(`a:has-text("Approval ${run}")`).click();
  const edit = m.page.locator("[data-workflow-editor] form");
  const review = edit.locator(".wf-state").nth(1);
  await expect(review.locator("[data-in-use]")).toHaveText("1 object");
  await review.locator("[data-act=remove]").click();
  const dialog = m.page.locator("dialog[open]");
  await expect(dialog).toContainText("“Review” cannot be removed");
  await expect(dialog).toContainText("1 object is in this state");
  await dialog.locator("button[type=submit]").click();
  await expect(edit.locator(".wf-state")).toHaveCount(3);
  // A state nothing is in can go; its transitions go with it.
  await edit.locator(".wf-state").nth(2).locator("[data-act=remove]").click();
  await expect(edit.locator(".wf-state")).toHaveCount(2);
  await expect(edit.locator(".wf-matrix thead th")).toHaveText(["FromTo", "Open", "Review"]);
  await edit.locator("button[type=submit]").click();
  await expect(m.page.locator("#admin-workflow .form-success")).toContainText("Saved");
  await expect(m.page.locator("[data-workflow-editor] .wf-state")).toHaveCount(2);
  await closeAll(m.ctx, a.ctx);
});

test("a space overrides the workflow of its new documents", async ({ browser }) => {
  const a = await session(browser, ADA);
  await a.page.goto("/");
  const home = await homeId(a.page);
  const run = token();
  const space: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "space" }, headers: headers() })).json()).id;
  await a.page.request.post(`/ui/nodes/${space}/rename`, { form: { title: `Legal ${run}` }, headers: headers() });

  await a.page.goto(`/s/${space}`);
  await a.page.locator("#page .topbar [data-menu-trigger][aria-label='More actions']").click();
  await a.page.locator("#page .menu .menu-item", { hasText: "Workflows in this space" }).click();
  const dialog = a.page.locator("dialog[data-space-workflows][open]");
  await expect(dialog.locator(".dialog__title")).toHaveText(`Workflows in “Legal ${run}”`);
  await expect(dialog).toContainText("created from then on");
  const docs = dialog.locator('select[data-override-for="Documents"]');
  await expect(docs.locator("option:checked")).toHaveText("Inherit (document review)");
  await shot(a.page, "space-workflows");
  // Documents of this space use the ticket workflow from now on.
  await docs.selectOption({ label: "ticket" });
  await expect(dialog.locator(".form-success")).toContainText("Saved");
  await expect(dialog.locator('select[data-override-for="Documents"] option:checked')).toHaveText("ticket");
  await dialog.locator("button:has-text('Done')").click();
  await expect(dialog).toHaveCount(0);

  const doc: string = (await (await a.page.request.post("/ui/nodes", { form: { container: space, facet: "document" }, headers: headers() })).json()).id;
  await a.page.goto(`/d/${doc}`);
  await expect(a.page.locator("#page [data-state-of]")).toContainText("open");
  const outside: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "document" }, headers: headers() })).json()).id;
  await a.page.goto(`/d/${outside}`);
  await expect(a.page.locator("#page [data-state-of]")).toContainText("draft");
  await closeAll(a.ctx);
});
