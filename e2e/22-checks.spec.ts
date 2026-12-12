// The behaviour the review could not confirm (implementation3.md section 2), one test
// per item, each written before any change to the code.
import { expect, test, type Page } from "@playwright/test";
import { ADA, BOB, MASTER, addRow, api, baseURL, closeAll, ensureUsers, homeId, makeTable, session } from "./helpers";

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
  expect(seen).toEqual(["Reply in thread", "Edit message", "Tags", "Make a ticket from this", "Make a document from this", "Copy link", "Delete message"]);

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

const CY = { name: "cy", password: "cy-password-12" };
const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=", "base64");

async function ensureCy() {
  const m = await api(MASTER);
  expect([200, 409]).toContain((await m.post("/ui/admin/users", { form: CY })).status());
  await m.dispose();
}

const bell = (page: Page) => page.locator('.sidebar-link[data-nav="inbox"]');
const badge = (page: Page) => bell(page).locator(".unread-badge");

test("check 5: a mention and an assignment each give the recipient one inbox entry; the badge rises without a reload and opening an entry reads it", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const run = Math.random().toString(36).slice(2, 8);
  for (const s of [a, b]) await s.page.request.post("/ui/inbox/read-all", { headers: headers() });
  const home = await homeId(a.page);
  const space: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "space" }, headers: headers() })).json()).id;
  await a.page.request.post(`/ui/nodes/${space}/rename`, { form: { title: `Desk ${run}` }, headers: headers() });
  const doc: string = (await (await a.page.request.post("/ui/nodes", { form: { container: space, facet: "document" }, headers: headers() })).json()).id;
  await a.page.request.post(`/ui/nodes/${doc}/rename`, { form: { title: `Plan ${run}` }, headers: headers() });

  // Bob sits on another page the whole time.
  await b.page.goto("/");
  await expect(bell(b.page)).toBeVisible();
  await expect(badge(b.page)).toHaveCount(0);
  let loads = 0;
  b.page.on("load", () => loads++);

  // A mention in a comment on the document.
  await a.page.goto(`/d/${doc}`);
  await a.page.locator("#comments [data-composer] .ProseMirror").click();
  await a.page.keyboard.type("Could you review this @bo");
  await expect(a.page.locator(".mention-menu .mention-item", { hasText: "bob" })).toBeVisible();
  await a.page.keyboard.press("Enter");
  await a.page.keyboard.press("Enter");
  await expect(a.page.locator("#comments .msg")).toHaveCount(1);
  await expect(badge(b.page)).toHaveText("1");

  // An assignment of a ticket.
  await a.page.goto(`/s/${space}?tab=tickets`);
  await a.page.locator(".viewbar [data-new-ticket]").click();
  const panel = a.page.locator("#panel-root .panel");
  await panel.locator("textarea[data-row-title]").fill(`Fix the door ${run}`);
  await panel.locator("textarea[data-row-title]").press("Tab");
  await panel.locator(`.props .prop-name:has-text("Assignee") + .prop-value .relation-picker__value`).click();
  const pop = a.page.locator(".relation-popover");
  await pop.locator("input").fill("bo");
  await pop.locator(".relation-option:has-text('bob')").click();
  await expect(panel.locator(`.props .prop-name:has-text("Assignee") + .prop-value`)).toContainText("bob");
  await expect(badge(b.page)).toHaveText("2");
  // Nothing for the one who did it.
  await expect(badge(a.page)).toHaveCount(0);
  expect(loads).toBe(0);

  // One entry each.
  await bell(b.page).click();
  await expect(b.page).toHaveURL(/\/inbox$/);
  const unread = b.page.locator(".inbox-item.is-unread");
  await expect(unread).toHaveCount(2);
  const mention = unread.filter({ hasText: "mentioned you" });
  const assigned = unread.filter({ hasText: "assigned you" });
  await expect(mention).toHaveCount(1);
  await expect(mention).toContainText(`Plan ${run}`);
  await expect(assigned).toHaveCount(1);
  await expect(assigned).toContainText(`Fix the door ${run}`);

  // Opening an entry leads there and marks it read; the other stays.
  await assigned.click();
  await expect(b.page.locator("textarea[data-row-title]").first()).toHaveValue(`Fix the door ${run}`);
  await expect(badge(b.page)).toHaveText("1");
  await bell(b.page).click();
  await expect(unread).toHaveCount(1);
  await expect(unread).toContainText("mentioned you");
  await unread.click();
  await expect(b.page).toHaveURL(new RegExp(`/d/${doc}`));
  await expect(badge(b.page)).toHaveCount(0);
  await bell(b.page).click();
  await expect(b.page.locator(".inbox-item.is-unread")).toHaveCount(0);
  // Both are still listed, read (other tests leave entries of their own).
  await expect(b.page.locator(".inbox-item", { hasText: run })).toHaveCount(2);
  await closeAll(a.ctx, b.ctx);
});

test("check 6: files end to end: attached to a document, an image in the text, a file column; a third user gets none of them", async ({ browser }) => {
  await ensureCy();
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const c = await session(browser, CY);
  const run = Math.random().toString(36).slice(2, 8);
  // A space for Ada and Bob only; everything in it inherits that.
  const home = await homeId(a.page);
  const space: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "space" }, headers: headers() })).json()).id;
  await a.page.request.post(`/ui/nodes/${space}/rename`, { form: { title: `Files ${run}` }, headers: headers() });
  await a.page.goto(`/s/${space}`);
  await a.page.locator("#page .topbar button:has-text('Share')").click();
  const dialog = a.page.locator("dialog[open]");
  await dialog.locator("button:has-text('Restrict access')").click();
  await expect(dialog).toContainText("Restricted");
  await dialog.locator("[data-share-search]").fill("bob");
  await dialog.locator(".share-suggest [data-label='bob']").click();
  await dialog.locator("[data-share-add] select[name=rights]").selectOption({ label: "Can view" });
  await dialog.locator("[data-share-submit]").click();
  await expect(dialog.locator(".share-list")).toContainText("bob");
  await dialog.locator("button:has-text('Done')").click();
  const doc: string = (await (await a.page.request.post("/ui/nodes", { form: { container: space, facet: "document" }, headers: headers() })).json()).id;
  const table: string = (await (await a.page.request.post("/ui/nodes", { form: { container: space, facet: "datatable" }, headers: headers() })).json()).id;

  // 1. A file attached to the document.
  await a.page.goto(`/d/${doc}`);
  const files = a.page.locator("[data-attachments]");
  const chooser1 = a.page.waitForEvent("filechooser");
  await files.locator("[data-upload]").click();
  await (await chooser1).setFiles({ name: "minutes.txt", mimeType: "text/plain", buffer: Buffer.from("minutes of the meeting") });
  await expect(files.locator(".attach")).toHaveCount(1);
  await expect(files).toContainText("minutes.txt");
  const attached = (await files.locator(".attach").getAttribute("href"))!.replace(/\/page$/, "");

  // 2. An image in the text.
  const editor = a.page.locator(".document .editor-host.is-ready .ProseMirror").first();
  await editor.click();
  await a.page.keyboard.type("/image");
  await expect(a.page.locator(".slash-item.is-active")).toContainText("Image");
  const chooser2 = a.page.waitForEvent("filechooser");
  await a.page.keyboard.press("Enter");
  await (await chooser2).setFiles({ name: "plan.png", mimeType: "image/png", buffer: PNG });
  const img = editor.locator("img");
  await expect(img).toHaveCount(1);
  const image = (await img.getAttribute("src"))!;
  await expect.poll(() => img.evaluate((i: HTMLImageElement) => i.naturalWidth)).toBe(2);
  await expect(files.locator(".attach")).toHaveCount(2);
  await expect(a.page.locator("#page [data-sync]")).toBeHidden({ timeout: 15_000 });

  // 3. A file column in a table.
  const made = await a.page.request.post(`/api/tables/${table}/rows`, { data: {}, headers: headers() });
  expect(made.status()).toBe(201);
  const row: string = (await made.json()).id;
  await a.page.goto(`/t/${table}`);
  await a.page.locator("button[aria-label='Add a column']").click();
  const colDialog = a.page.locator("dialog[open]");
  await colDialog.locator("#col-name").fill("Scan");
  await colDialog.locator(".kind-option:has-text('File')").click();
  await colDialog.locator("button[type=submit]").click();
  await expect(colDialog).toHaveCount(0);
  const schema = await (await a.page.request.get(`/api/tables/${table}/schema`)).json();
  const scan: number = schema.columns.find((x: { name: string }) => x.name === "Scan").id;
  const cell = a.page.locator(`.tabulator-row .tabulator-cell[tabulator-field="c${scan}"]`).first();
  await cell.click();
  const chooser3 = a.page.waitForEvent("filechooser");
  await a.page.locator(".relation-popover [data-upload]").click();
  await (await chooser3).setFiles({ name: "scan.png", mimeType: "image/png", buffer: PNG });
  await expect(cell.locator(".chip--file")).toContainText("scan.png");
  const cells = await (await a.page.request.get(`/api/tables/${table}/rows/${row}`)).json();
  const inCell = `/f/${cells.relations[scan][0].id}`;

  // Bob reads all three: in the pages and as downloads.
  await b.page.goto(`/d/${doc}`);
  await expect(b.page.locator("[data-attachments] .attach")).toHaveCount(2);
  const bImg = b.page.locator(".document .ProseMirror img");
  await expect.poll(() => bImg.evaluate((i: HTMLImageElement) => i.naturalWidth)).toBe(2);
  await b.page.goto(`/t/${table}`);
  await expect(b.page.locator(".tabulator-row .chip--file")).toContainText("scan.png");
  for (const path of [attached, image, inCell]) {
    const res = await b.page.request.get(path);
    expect(res.status(), path).toBe(200);
    expect(res.headers()["x-content-type-options"]).toBe("nosniff");
    const down = await b.page.request.get(`${path}?download=1`);
    expect(down.status(), path).toBe(200);
    expect(down.headers()["content-disposition"]).toMatch(/^attachment;/);
  }
  expect((await (await b.page.request.get(attached)).text())).toBe("minutes of the meeting");
  // A reader cannot add files.
  const refused = await b.page.request.post(`/ui/files/${doc}`, { multipart: { file: { name: "x.txt", mimeType: "text/plain", buffer: Buffer.from("x") } }, headers: headers() });
  expect([403, 404]).toContain(refused.status());

  // Cy has no rights on the space: none of the files exists for them, in any form.
  for (const path of [attached, image, inCell]) {
    for (const p of [path, `${path}?download=1`, `${path}/page`]) {
      expect((await c.page.request.get(p)).status(), p).toBe(404);
    }
  }
  expect((await c.page.request.get(`/ui/files/${doc}`)).status()).toBe(404);
  await closeAll(a.ctx, b.ctx, c.ctx);
});

test("check 7: direct messages between two users; a third user sees nothing of them", async ({ browser }) => {
  await ensureCy();
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const c = await session(browser, CY);
  const run = Math.random().toString(36).slice(2, 8);
  await a.page.goto("/");
  await b.page.goto("/");
  await c.page.goto("/");

  // Ada writes to Bob.
  await a.page.locator("#dm-root button[aria-label='New direct message']").click();
  const dialog = a.page.locator("dialog[open]");
  await dialog.locator("[data-picker-filter]").fill("bob");
  await a.page.keyboard.press("Enter");
  await a.page.waitForURL(/\/c\//);
  const url = new URL(a.page.url()).pathname;
  const id = url.split("/").pop()!;
  await a.page.locator("#page [data-composer] .ProseMirror").click();
  await a.page.keyboard.type(`Between us ${run}`);
  await a.page.keyboard.press("Enter");
  await expect(a.page.locator("#page .msg").last()).toContainText(`Between us ${run}`);
  const message = (await a.page.locator("#page .msg").last().getAttribute("data-id"))!;

  // Bob gets it without a reload and answers; Ada gets the answer.
  const bLink = b.page.locator("#dm-root .dm-link", { hasText: "ada" });
  await expect(bLink.locator(".unread-badge")).toBeVisible();
  await bLink.click();
  await b.page.waitForURL(url);
  await expect(b.page.locator("#page .msg").last()).toContainText(`Between us ${run}`);
  await b.page.locator("#page [data-composer] .ProseMirror").click();
  await b.page.keyboard.type(`Only us ${run}`);
  await b.page.keyboard.press("Enter");
  await expect(a.page.locator("#page .msg").last()).toContainText(`Only us ${run}`);

  // Cy: nothing in the sidebar, no badge, no page, no message, no search result, no events.
  await expect(c.page.locator("#dm-root .dm-link", { hasText: "ada" })).toHaveCount(0);
  await expect(c.page.locator("#dm-root .dm-link", { hasText: "bob" })).toHaveCount(0);
  await expect(c.page.locator("#dm-root .unread-badge")).toHaveCount(0);
  await expect(c.page.locator(`[data-id="${id}"]`)).toHaveCount(0);
  for (const path of [url, `/m/${message}`, `/ui/messages/${id}`, `/ui/thread/${message}`, `/ui/message/${message}/source`]) {
    expect((await c.page.request.get(path)).status(), path).toBe(404);
  }
  expect(await (await c.page.request.get("/ui/dm")).text()).not.toContain(id);
  for (const path of [`/search?q=${run}`, `/ui/palette?q=${run}&type=`, `/ui/palette?q=${run}&type=message`]) {
    const body = await (await c.page.request.get(path)).text();
    expect(body, path).not.toContain("Between us");
    expect(body, path).not.toContain("Only us");
    expect(body, path).not.toContain(id);
  }
  expect((await (await c.page.request.get("/ui/unread")).text())).not.toContain(id);
  // Cy cannot post into it.
  const post = await c.page.request.post(`/ui/messages/${id}`, { data: { content: { type: "doc", content: [{ type: "paragraph", content: [{ type: "text", text: "hello" }] }] } }, headers: headers() });
  expect([403, 404]).toContain(post.status());
  // The two find it; a search of theirs shows the words.
  expect(await (await a.page.request.get(`/search?q=${run}`)).text()).toContain("Between us");
  await closeAll(a.ctx, b.ctx, c.ctx);
});

test("check 8: a board and a calendar on a table: dragging changes the value, and it stays", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const run = Math.random().toString(36).slice(2, 8);
  const now = new Date();
  const day = (d: number) => `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(d).padStart(2, "0")}`;
  const t = await makeTable(a.page, `Jobs ${run}`, [
    { name: "Stage", kind: "text" },
    { name: "Due", kind: "date" },
  ]);
  const ids: Record<string, string> = {};
  for (const [name, stage, d] of [["Paint", "todo", 5], ["Wire", "todo", 6], ["Tile", "doing", 12]] as const) {
    ids[name] = await addRow(a.page, t, { Name: name, Stage: stage, Due: day(d) });
  }
  const drag = async (page: Page, item: ReturnType<Page["locator"]>, target: ReturnType<Page["locator"]>) => {
    await item.waitFor();
    const from = (await item.boundingBox())!;
    const to = (await target.boundingBox())!;
    await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
    await page.mouse.down();
    await page.mouse.move(from.x + from.width / 2 + 10, from.y + from.height / 2 + 6, { steps: 4 });
    await page.mouse.move(to.x + to.width / 2, to.y + Math.min(to.height / 2, 40), { steps: 12 });
    await page.waitForTimeout(150);
    await page.mouse.up();
  };
  const addView = async (name: string, renderer: string) => {
    await a.page.locator(".viewbar [data-add-view]").click();
    const d = a.page.locator("dialog[open]");
    await d.locator("input[name=name]").fill(name);
    await d.locator(`.view-kind:has(input[value=${renderer}])`).click();
    await d.locator("button[type=submit]").click();
    await expect(a.page.locator(".viewbar .subtab[aria-current=page]")).toContainText(name);
  };
  const cellOf = async (row: string, col: string) => (await (await a.page.request.get(`/api/tables/${t.id}/rows/${row}`)).json()).cells[t.cols[col]];

  // This is a table, not the tickets of a space.
  await a.page.goto(`/t/${t.id}`);
  await expect(a.page.locator("#page")).toHaveAttribute("data-kind", "table");

  // Board by Stage.
  await addView("By stage", "board");
  const boardUrl = a.page.url();
  const col = (p: Page, key: string) => p.locator(`.board-col[data-group="${key}"]`);
  await expect(col(a.page, "todo").locator(".ticket-card")).toHaveCount(2);
  await expect(col(a.page, "doing").locator(".ticket-card")).toHaveCount(1);
  await b.page.goto(boardUrl);
  await expect(col(b.page, "todo").locator(".ticket-card")).toHaveCount(2);
  await drag(a.page, col(a.page, "todo").locator(".ticket-card", { hasText: "Paint" }), col(a.page, "doing").locator("[data-cards]"));
  await expect(col(a.page, "doing").locator(".ticket-card", { hasText: "Paint" })).toHaveCount(1);
  await expect.poll(() => cellOf(ids.Paint, "Stage")).toBe("doing");
  // The other reader sees it move; after a reload it is still there.
  await expect(col(b.page, "doing").locator(".ticket-card", { hasText: "Paint" })).toHaveCount(1);
  await a.page.reload();
  await expect(col(a.page, "doing").locator(".ticket-card")).toHaveCount(2);
  await expect(col(a.page, "todo").locator(".ticket-card")).toHaveCount(1);

  // Calendar by Due.
  await addView("When", "calendar");
  const calUrl = a.page.url();
  const cell = (p: Page, d: number) => p.locator(`.calendar-day[data-day="${day(d)}"]`);
  await expect(cell(a.page, 5).locator(".calendar-item")).toHaveText(/Paint/);
  await b.page.goto(calUrl);
  await expect(cell(b.page, 5).locator(".calendar-item")).toHaveText(/Paint/);
  await drag(a.page, cell(a.page, 5).locator(".calendar-item"), cell(a.page, 18));
  await expect(cell(a.page, 18).locator(".calendar-item")).toHaveText(/Paint/);
  await expect(cell(a.page, 5).locator(".calendar-item")).toHaveCount(0);
  await expect.poll(() => cellOf(ids.Paint, "Due")).toBe(day(18));
  await expect(cell(b.page, 18).locator(".calendar-item")).toHaveText(/Paint/);
  await a.page.reload();
  await expect(cell(a.page, 18).locator(".calendar-item")).toHaveText(/Paint/);
  await expect(cell(a.page, 6).locator(".calendar-item")).toHaveText(/Wire/);
  await closeAll(a.ctx, b.ctx);
});
