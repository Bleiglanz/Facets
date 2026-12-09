// The behaviour the review could not confirm (implementation3.md section 2), one test
// per item, each written before any change to the code.
import { expect, test, type Page } from "@playwright/test";
import { ADA, BOB, addRow, baseURL, closeAll, ensureUsers, homeId, makeTable, session } from "./helpers";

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

test("check 2: an embedded grid or chart says 'May be incomplete' exactly when the table page does", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const run = Math.random().toString(36).slice(2, 8);
  const t = await makeTable(a.page, `Stock ${run}`, [
    { name: "Amount", kind: "integer" },
    { name: "Region", kind: "text" },
  ]);
  const rows: string[] = [];
  for (const [name, amount, region] of [["One", 10, "north"], ["Two", 20, "south"], ["Three", 30, "south"]] as const) {
    rows.push(await addRow(a.page, t, { Name: name, Amount: amount, Region: region }));
  }
  const made = await a.page.request.post("/ui/views", {
    data: { source: t.id, name: "By region", renderer: "chart", config: { chart: { type: "bar", x: t.cols.Region, y: { agg: "sum", column: t.cols.Amount } } } },
    headers: headers(),
  });
  expect(made.status()).toBe(201);
  const chartView: string = (await made.json()).id;
  const home = await homeId(a.page);
  const doc: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "document" }, headers: headers() })).json()).id;

  // Ada embeds the grid and the chart.
  await a.page.goto(`/d/${doc}`);
  const editor = a.page.locator("#page .editor-host.is-ready .ProseMirror");
  await editor.click();
  for (const view of ["All rows", "By region"]) {
    await a.page.keyboard.type("/embed");
    await a.page.locator(".slash-menu .slash-item", { hasText: "Embedded view" }).click();
    const picker = a.page.locator("dialog.embed-picker[open]");
    await picker.locator("input").fill(run);
    await picker.locator("[data-source]", { hasText: run }).click();
    await picker.locator("[data-view-pick]", { hasText: view }).click();
    await expect(picker).toHaveCount(0);
    await a.page.keyboard.press("Control+End");
  }
  await expect(a.page.locator(".embed")).toHaveCount(2);
  await expect(a.page.locator("#page [data-sync]")).toBeHidden({ timeout: 15_000 });

  const gridEmbed = (p: Page) => p.locator(".embed", { has: p.locator(".grid-host") });
  const chartEmbed = (p: Page) => p.locator(".embed", { has: p.locator(".view-host") });
  // Where the chip shows for a reader: [table page, chart page, embedded grid, embedded chart].
  const chips = async (p: Page) => {
    const out: boolean[] = [];
    await p.goto(`/t/${t.id}`);
    await expect(p.locator(".grid-host .tabulator-row").first()).toBeVisible();
    out.push((await p.locator("#page .chip[data-incomplete]").count()) > 0);
    await p.goto(`/t/${t.id}?view=${chartView}`);
    await expect(p.locator(".view-host [data-chart-table] tbody tr").first()).toBeAttached();
    out.push((await p.locator("#page .view-host .chip[data-incomplete]").count()) > 0);
    await p.goto(`/d/${doc}`);
    await expect(gridEmbed(p).locator(".tabulator-row").first()).toBeVisible();
    await expect(chartEmbed(p).locator("[data-chart-table] tbody tr").first()).toBeAttached();
    out.push((await gridEmbed(p).locator(".chip[data-incomplete]").count()) > 0);
    out.push((await chartEmbed(p).locator(".chip[data-incomplete]").count()) > 0);
    return out;
  };

  // Everything visible to both: no chip anywhere.
  expect(await chips(b.page)).toEqual([false, false, false, false]);
  expect(await chips(a.page)).toEqual([false, false, false, false]);

  // Ada hides a row from Bob: his table page says so, and so do both embedded views.
  expect((await a.page.request.post(`/ui/share/${rows[2]}/restrict`, { headers: headers() })).status()).toBe(200);
  expect(await chips(b.page)).toEqual([true, true, true, true]);
  await expect(gridEmbed(b.page).locator(".tabulator-row")).toHaveCount(2);
  await expect(gridEmbed(b.page).locator(".chip[data-incomplete]")).toBeVisible();
  await expect(chartEmbed(b.page).locator(".chip[data-incomplete]")).toBeVisible();
  // Ada sees everything, so nothing is incomplete for her.
  expect(await chips(a.page)).toEqual([false, false, false, false]);
  await expect(gridEmbed(a.page).locator(".tabulator-row")).toHaveCount(3);
  await closeAll(a.ctx, b.ctx);
});

test("check 3: a refused board drag snaps back with the reason; columns that are not allowed are dimmed while dragging", async ({ browser }) => {
  const a = await session(browser, ADA);
  const home = await homeId(a.page);
  const space: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "space" }, headers: headers() })).json()).id;
  await a.page.goto(`/s/${space}?tab=tickets`);
  await a.page.locator(".viewbar [data-new-ticket]").click();
  const panel = a.page.locator("#panel-root .panel");
  await panel.locator("textarea[data-row-title]").fill("Order new chairs");
  await panel.locator("textarea[data-row-title]").press("Tab");
  await panel.locator("[data-close-panel]").first().click();
  await expect(panel).toHaveCount(0);

  const board = a.page.locator(".board").first();
  const col = (state: string) => a.page.locator(`.board-col[data-state="${state}"]`);
  const card = a.page.locator(".ticket-card", { hasText: "Order new chairs" });
  await expect(col("open").locator(".ticket-card")).toHaveCount(1);
  const opacity = (state: string) => col(state).evaluate((el) => Number(getComputedStyle(el).opacity));
  // What the workflow allows from "open", as the card itself says.
  const to = ((await card.getAttribute("data-to")) ?? "").split("|").filter(Boolean);
  const states = await a.page.locator(".board-col").evaluateAll((cols) => cols.map((c) => (c as HTMLElement).dataset.state!));
  const refused = states.filter((s) => s !== "open" && !to.includes(s));
  expect(to.length).toBeGreaterThan(0);
  expect(refused).toContain("on hold");

  // Pick the card up and carry it over a column it may not go to.
  const from = (await card.boundingBox())!;
  const target = (await col("on hold").locator("[data-cards]").boundingBox())!;
  await a.page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await a.page.mouse.down();
  await a.page.mouse.move(from.x + from.width / 2 + 12, from.y + from.height / 2 + 6, { steps: 4 });
  await a.page.mouse.move(target.x + target.width / 2, target.y + Math.min(target.height / 2, 40), { steps: 12 });
  await a.page.waitForTimeout(150);
  // While dragging: the columns that are not allowed are dimmed, the others are not.
  await expect(board).toHaveClass(/is-dragging/);
  for (const s of refused) {
    await expect(col(s)).toHaveClass(/is-refused/);
    expect(await opacity(s), s).toBeLessThan(0.6);
  }
  for (const s of ["open", ...to]) {
    await expect(col(s)).not.toHaveClass(/is-refused/);
    expect(await opacity(s), s).toBe(1);
  }
  await a.page.mouse.up();

  // It snaps back, and a toast gives the reason.
  await expect(a.page.locator(".toast").last()).toContainText("cannot go from “open” to “on hold”");
  await expect(col("open").locator(".ticket-card")).toHaveCount(1);
  await expect(col("on hold").locator(".ticket-card")).toHaveCount(0);
  await expect(board).not.toHaveClass(/is-dragging/);
  await expect(a.page.locator(".board-col.is-refused")).toHaveCount(0);
  for (const s of states) await expect.poll(() => opacity(s), s).toBe(1);
  // The server agrees: the ticket is still open after a reload.
  await a.page.reload();
  await expect(col("open").locator(".ticket-card")).toHaveCount(1);
  await closeAll(a.ctx);
});

test("check 4: every message toolbar action is reached with Tab and triggered with Enter; the toolbar shows while focus is inside", async ({ browser }) => {
  const a = await session(browser, ADA);
  await a.ctx.grantPermissions(["clipboard-read", "clipboard-write"]);
  const home = await homeId(a.page);
  const space: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "space" }, headers: headers() })).json()).id;
  await a.page.goto(`/s/${space}`);
  await a.page.locator("#page .page-actions button:has-text('New channel')").click();
  await a.page.waitForURL(/\/c\//);
  await a.page.keyboard.type("keys");
  await a.page.keyboard.press("Enter");
  const composer = a.page.locator("#page [data-composer] .ProseMirror");
  await composer.click();
  await a.page.keyboard.type("Reachable without a mouse");
  await a.page.keyboard.press("Enter");
  const msg = a.page.locator("#page .msg");
  await expect(msg).toHaveCount(1);
  const tools = msg.locator(".msg__tools");
  const id = (await msg.getAttribute("data-id"))!;
  // The pointer is nowhere near the message.
  await a.page.mouse.move(2, 2);
  const shown = () => tools.evaluate((el) => {
    const s = getComputedStyle(el);
    return s.display !== "none" && s.visibility !== "hidden" && Number(s.opacity) > 0.9;
  });
  expect(await shown()).toBe(false);

  /** Tabs backwards from the composer until the focus is on the action called `label`. */
  const tabTo = async (label: string) => {
    await composer.click();
    for (let i = 0; i < 20; i++) {
      await a.page.keyboard.press("Shift+Tab");
      const at = await a.page.evaluate(() => document.activeElement?.getAttribute("aria-label") ?? "");
      if (at === label) return;
    }
    throw new Error(`Tab never reached “${label}”`);
  };

  // Tab walks through the whole toolbar, in order, and it is visible all the while.
  await a.page.locator("#page textarea.channel__name").focus();
  const seen: string[] = [];
  for (let i = 0; i < 30; i++) {
    await a.page.keyboard.press("Tab");
    const at = await a.page.evaluate(() => {
      const el = document.activeElement as HTMLElement | null;
      return el?.closest(".msg__tools") ? (el.getAttribute("aria-label") ?? "?") : el?.closest("[data-composer]") ? "composer" : "";
    });
    if (at === "composer") break;
    if (at) {
      seen.push(at);
      expect(await shown(), `toolbar visible at “${at}”`).toBe(true);
      await expect(a.page.locator(":focus")).toBeVisible();
    }
  }
  expect(seen).toEqual(["Reply in thread", "Edit message", "Make a ticket from this", "Make a document from this", "Copy link", "Delete message"]);

  // Enter triggers each of them.
  await tabTo("Reply in thread");
  await a.page.keyboard.press("Enter");
  const thread = a.page.locator(`#panel-root [data-thread="${id}"]`);
  await expect(thread).toBeVisible();
  await thread.locator("[data-close-panel]").first().click();
  await expect(thread).toHaveCount(0);

  await tabTo("Make a ticket from this");
  await a.page.keyboard.press("Enter");
  const dialog = a.page.locator("#dialog-root dialog[open]");
  await expect(dialog).toContainText(/ticket/i);
  await a.page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);

  await tabTo("Make a document from this");
  await a.page.keyboard.press("Enter");
  await expect(dialog).toContainText(/document/i);
  await a.page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);

  await tabTo("Copy link");
  await a.page.keyboard.press("Enter");
  await expect(a.page.locator(".toast").last()).toContainText("Link copied");
  expect(await a.page.evaluate(() => navigator.clipboard.readText())).toBe(`${baseURL()}/m/${id}`);

  await tabTo("Edit message");
  await a.page.keyboard.press("Enter");
  await expect(msg).toHaveClass(/is-editing/);
  await a.page.keyboard.press("Escape");
  await expect(msg).not.toHaveClass(/is-editing/);

  await tabTo("Delete message");
  await a.page.keyboard.press("Enter");
  await expect(dialog).toContainText("Delete this message?");
  await a.page.keyboard.press("Enter");
  await expect(msg).toHaveCount(0);
  await closeAll(a.ctx);
});
