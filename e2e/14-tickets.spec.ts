import { expect, test, type Locator, type Page } from "@playwright/test";
import { ADA, BOB, baseURL, closeAll, ensureUsers, homeId, session } from "./helpers";

test.beforeAll(ensureUsers);

const shot = async (page: Page, name: string) => {
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/${name}.png` });
};

/** Drags a card onto a board column with the mouse, as a person does. */
async function drag(page: Page, card: Locator, column: Locator) {
  await card.waitFor();
  const from = (await card.boundingBox())!;
  const to = (await column.locator("[data-cards]").boundingBox())!;
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(from.x + from.width / 2 + 12, from.y + from.height / 2 + 6, { steps: 4 });
  await page.mouse.move(to.x + to.width / 2, to.y + Math.min(to.height / 2, 40), { steps: 12 });
  await page.waitForTimeout(150);
  await page.mouse.up();
}

test("a ticket is created, assigned and dragged across the board; an illegal drag snaps back", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const headers = { Origin: baseURL() };
  const home = await homeId(a.page);
  const space: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "space" }, headers })).json()).id;
  await a.page.request.post(`/ui/nodes/${space}/rename`, { form: { title: "Office" }, headers });

  // The space has a Tickets tab with an empty board.
  await a.page.goto(`/s/${space}`);
  await a.page.locator(".tabs .tab:has-text('Tickets')").click();
  await expect(a.page).toHaveURL(/tab=tickets/);
  await expect(a.page.locator("#board")).toContainText("No tickets yet");
  await b.page.goto(`/s/${space}?tab=tickets`);
  await expect(b.page.locator("#board")).toContainText("No tickets yet");

  // "New ticket" creates one and opens it in the side panel, the title ready to type.
  await a.page.locator(".viewbar [data-new-ticket]").click();
  const panel = a.page.locator("#panel-root .panel");
  await expect(panel).toBeVisible();
  await expect(panel.locator(".ticket__number")).toHaveText(/T-\d+/);
  const number = (await panel.locator(".ticket__number").innerText()).trim();
  await expect(panel.locator("[data-state-of] > .badge")).toContainText("open");
  await panel.locator("textarea[data-row-title]").fill("Replace the coffee machine");
  await panel.locator("textarea[data-row-title]").press("Tab");

  // The properties come from the catalog: priority, due date, assignee.
  const prop = (name: string) => panel.locator(`.props .prop-name:has-text("${name}") + .prop-value`);
  // The priority is a select column: a dropdown of its options as coloured chips.
  await expect(prop("Priority").locator(".chip--tag")).toHaveText("normal");
  await prop("Priority").locator(".choice-picker__value").click();
  const options = a.page.locator(".choice-popover .choice-option");
  await expect(options).toHaveText(["Empty", "low", "normal", "high", "urgent"]);
  await options.filter({ hasText: "high" }).click();
  await expect(prop("Priority").locator(".chip--tag")).toHaveText("high");
  await expect(prop("Priority").locator(".chip--tag")).toHaveAttribute("data-color", "amber");
  await prop("Assignee").locator(".relation-picker__value").click();
  const pop = a.page.locator(".relation-popover");
  await pop.locator("input").fill("bo");
  await pop.locator(".relation-option:has-text('bob')").click();
  await expect(prop("Assignee")).toContainText("bob");

  // The description is a collaborative editor.
  const desc = panel.locator(".rich-field .ProseMirror");
  await desc.click();
  await a.page.keyboard.type("The old one leaks.");
  await expect(panel.locator(".rich-field [data-sync]")).toBeHidden({ timeout: 15_000 });
  await shot(a.page, "ticket-panel");

  // Both boards show the card in "open", live, with what was set.
  for (const page of [a.page, b.page]) {
    const card = page.locator(".board-col[data-state='open'] .ticket-card");
    await expect(card).toHaveCount(1);
    await expect(card).toContainText("Replace the coffee machine");
    await expect(card).toContainText(number);
    await expect(card.locator(".priority[data-color='amber']")).toContainText("high");
    await expect(card.locator(".avatar")).toHaveAttribute("title", "bob");
  }
  await panel.locator("[data-close-panel]").first().click();
  await expect(panel).toHaveCount(0);

  // An illegal drag (open -> on hold) is refused: the card stays, no dialog opens.
  let dialogs = 0;
  a.page.on("dialog", (d) => {
    dialogs++;
    void d.dismiss();
  });
  const card = a.page.locator(".ticket-card", { hasText: "Replace the coffee machine" });
  const col = (state: string) => a.page.locator(`.board-col[data-state="${state}"]`);
  await drag(a.page, card, col("on hold"));
  if (process.env.DEBUG_BOARD) console.log(await a.page.locator("#board").evaluate((b) => b.outerHTML.replace(/<svg.*?<\/svg>/g, "")));
  await expect(a.page.locator(".toast").last()).toContainText("cannot go from “open” to “on hold”");
  await expect(col("open").locator(".ticket-card")).toHaveCount(1);
  await expect(col("on hold").locator(".ticket-card")).toHaveCount(0);
  await expect(col("in progress").locator(".ticket-card")).toHaveCount(0);

  // The same refusal from the server (a move the board would not offer) snaps back with the reason.
  const id = (await card.getAttribute("data-ticket"))!;
  await a.page.evaluate((t) => document.querySelector<HTMLElement>(`[data-ticket="${t}"]`)!.setAttribute("data-to", "in progress|closed|on hold"), id);
  await drag(a.page, card, col("on hold"));
  await expect(a.page.locator(".toast").last()).toContainText("Transition not allowed");
  await expect(col("open").locator(".ticket-card")).toHaveCount(1);
  await expect(col("on hold").locator(".ticket-card")).toHaveCount(0);
  expect(dialogs).toBe(0);

  // A legal drag moves it, for both.
  await drag(a.page, a.page.locator(".ticket-card", { hasText: "Replace the coffee machine" }), col("in progress"));
  await expect(col("in progress").locator(".ticket-card")).toHaveCount(1);
  await expect(col("open").locator("[data-count]")).toHaveText("0");
  await expect(b.page.locator(".board-col[data-state='in progress'] .ticket-card")).toHaveCount(1);
  await shot(a.page, "board");
  const state = await (await a.page.request.get(`/api/tables/${space}/rows/${id}`)).json();
  expect(state.meta.state).toBe("in progress");

  // Bob finds it under "My tickets", opens it as a page and reads the description.
  await b.page.locator(".sidebar a[data-nav='my-tickets']").click();
  await expect(b.page).toHaveURL(/\/my\/tickets$/);
  const mine = b.page.locator("#my-tickets .ticket-group[data-category='active'] .ticket-card");
  await expect(mine).toContainText("Replace the coffee machine");
  await shot(b.page, "my-tickets");
  await b.page.goto(`/k/${id}`);
  await expect(b.page.locator(".ticket__number")).toHaveText(number);
  await expect(b.page.locator(".rich-field .ProseMirror")).toContainText("The old one leaks.");
  await expect(b.page.locator(".breadcrumb")).toContainText("Office");
  await shot(b.page, "ticket-page");

  // The state badge moves it on; Bob's page follows without a reload.
  await a.page.goto(`/k/${id}`);
  await a.page.locator("[data-state-of] [data-menu-trigger]").click();
  await a.page.locator("[data-state-of] .menu-item:has-text('closed')").click();
  await expect(a.page.locator("[data-state-of]")).toContainText("closed");
  await expect(b.page.locator("[data-state-of]")).toContainText("closed");

  // The grid of all tickets lists it with number and state, and edits in place.
  await a.page.goto(`/s/${space}?tab=tickets&view=grid`);
  const row = a.page.locator(".tabulator-row", { hasText: "Replace the coffee machine" });
  await expect(row).toContainText(number);
  await expect(row.locator(".badge")).toHaveText("closed");
  await expect(row).toContainText("bob");
  await shot(a.page, "ticket-grid");
  await closeAll(a.ctx, b.ctx);
});
