// Screenshots of the screens added in part 2 (implementation2.md section 15), light and
// dark, at 1440×900 and 390×844, saved under e2e/screenshots/ as 20-… to 30-….
import { expect, test, type Browser, type Page } from "@playwright/test";
import { ADA, BOB, MASTER, baseURL, ensureUsers, session } from "./helpers";

const DIR = "e2e/screenshots";
const VARIANTS = [
  { name: "desktop", viewport: { width: 1440, height: 900 } },
  { name: "mobile", viewport: { width: 390, height: 844 } },
];
const THEMES = ["light", "dark"] as const;

const at = { channel: "", dm: "", doc: "", ticket: "", space: "", calendar: "", chart: "", file: "", workflow: "" };

const headers = () => ({ Origin: baseURL() });
async function post(page: Page, path: string, form: Record<string, string>) {
  const r = await page.request.post(path, { form, headers: headers() });
  expect(r.ok(), `${path}: ${r.status()} ${await r.text()}`).toBeTruthy();
  return r;
}
async function send(page: Page, method: string, path: string, data: unknown) {
  const r = await page.request.fetch(path, { method, data, headers: headers() });
  expect(r.ok(), `${method} ${path}: ${r.status()} ${await r.text()}`).toBeTruthy();
  return r.json();
}
type Inline = string | { mention: string };
/** Posts a message of one paragraph; answers its id. */
async function say(page: Page, container: string, ...parts: Inline[]): Promise<string> {
  const content = {
    type: "doc",
    content: [{ type: "paragraph", content: parts.map((p) => (typeof p === "string" ? { type: "text", text: p } : { type: "mention", attrs: { id: p.mention } })) }],
  };
  const r = await page.request.post(`/ui/messages/${container}`, { data: { content }, headers: headers() });
  expect(r.status(), await r.text()).toBe(201);
  return (await r.text()).match(/data-id="([0-9a-f-]{36})"/)![1];
}
const day = (offset: number) => {
  const d = new Date();
  d.setUTCDate(Math.min(28, Math.max(1, d.getUTCDate() + offset)));
  return d.toISOString().slice(0, 10);
};

/** Seeds what the screens show, once. */
async function seed(browser: Browser) {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const m = await session(browser, MASTER);
  await a.page.goto("/");
  const home = (await a.page.locator(".tree-link:has-text('Home')").first().getAttribute("href"))!.split("/").pop()!;
  const ada = (await a.page.locator("body").getAttribute("data-user"))!;
  const bob = (await b.page.locator("body").getAttribute("data-user"))!;
  for (const s of [a, b]) await s.page.request.post("/ui/inbox/read-all", { headers: headers() });

  const space: string = (await (await post(a.page, "/ui/nodes", { container: home, facet: "space" })).json()).id;
  await post(a.page, `/ui/nodes/${space}/rename`, { title: "Studio" });
  at.space = space;

  // A channel with a conversation and a thread.
  const channel: string = (await (await post(a.page, "/ui/nodes", { container: space, facet: "channel" })).json()).id;
  await post(a.page, `/ui/nodes/${channel}/rename`, { title: "launch" });
  await post(a.page, `/ui/channels/${channel}/topic`, { topic: "Everything about the January launch" });
  await say(a.page, channel, "Morning. The pilot with the design team starts on Monday.");
  await say(b.page, channel, "Good. I moved the migration of the old wiki to the week after.");
  const root = await say(a.page, channel, "Can someone check the onboarding guide before Friday? ", { mention: bob });
  await say(b.page, root, "I can take it. Is the draft in the Launch folder?");
  await say(a.page, root, "Yes, it is the first document there. Thank you.");
  await say(b.page, channel, "Reminder: the support training is on Thursday at ten.");
  at.channel = `/c/${channel}?thread=${root}`;

  // A direct conversation.
  const dm: string = (await (await a.page.request.post(`/ui/dm/${bob}`, { headers: headers() })).json()).id;
  await say(a.page, dm, "Do you have ten minutes for the budget numbers this afternoon?");
  await say(b.page, dm, "Sure, after three works.");
  await say(a.page, dm, "Perfect. I will send an invitation.");
  at.dm = `/c/${dm}`;

  // A table with dates and regions: a calendar and a chart on it.
  const t: string = (await (await post(a.page, "/ui/nodes", { container: space, facet: "datatable" })).json()).id;
  await post(a.page, `/ui/nodes/${t}/rename`, { title: "Campaigns" });
  for (const [name, kind] of [["Region", "text"], ["Budget", "integer"], ["Starts", "date"]]) await send(a.page, "POST", `/api/tables/${t}/columns`, { name, kind });
  const schema = await (await a.page.request.get(`/api/tables/${t}/schema`)).json();
  const col = (n: string) => String(schema.columns.find((c: { name: string }) => c.name === n).id);
  const rows: [string, string, number, number][] = [
    ["Spring newsletter", "North", 12000, -5], ["Trade fair", "South", 48000, -2], ["Webinar series", "North", 9000, 0],
    ["Partner event", "West", 27000, 3], ["Product video", "South", 18000, 3], ["Customer survey", "West", 6000, 8],
  ];
  for (const [name, region, budget, offset] of rows) {
    await send(a.page, "POST", `/api/tables/${t}/rows`, { [col("Name")]: name, [col("Region")]: region, [col("Budget")]: budget, [col("Starts")]: day(offset) });
  }
  const calendar = await send(a.page, "POST", "/ui/views", { source: t, name: "Schedule", renderer: "calendar", config: { date: Number(col("Starts")) } });
  const chart = await send(a.page, "POST", "/ui/views", {
    source: t, name: "Budget by region", renderer: "chart",
    config: { chart: { type: "bar", x: Number(col("Region")), y: { agg: "sum", column: Number(col("Budget")) } } },
  });
  at.calendar = `/t/${t}?view=${calendar.id}`;
  at.chart = `/t/${t}?view=${chart.id}`;

  // Tickets across the board; one with everything filled in, a comment, and a notification.
  const tschema = await (await a.page.request.get(`/api/tables/${space}/schema`)).json();
  const tcol = (n: string) => String(tschema.columns.find((c: { name: string }) => c.name === n).id);
  const tickets: [string, string | null, string, string, number][] = [
    ["Write the onboarding guide", "in progress", bob, "high", 2], ["Train the support team", null, ada, "normal", 4],
    ["Migrate the old wiki", "in progress", ada, "urgent", -1], ["Order the launch banners", "closed", bob, "low", -6],
    ["Collect pilot feedback", null, bob, "normal", 9], ["Review the price list", "on hold", ada, "normal", 6],
  ];
  // The priority is a select column: a cell holds the id of one of its options.
  const options: { id: number; label: string }[] = tschema.columns.find((c: { name: string }) => c.name === "Priority").choices;
  const option = (label: string) => options.find((o) => o.label === label)!.id;
  let firstTicket = "";
  for (const [title, state, who, priority, due] of tickets) {
    const k = await (await post(a.page, "/ui/tickets", { container: space, title })).json();
    await send(a.page, "PATCH", `/api/tables/${space}/rows/${k.id}`, { [tcol("Assignee")]: who, [tcol("Priority")]: option(priority), [tcol("Due")]: day(due) });
    if (state) {
      await post(a.page, `/ui/nodes/${k.id}/state`, { state: "in progress" });
      if (state !== "in progress") await post(a.page, `/ui/nodes/${k.id}/state`, { state });
    }
    firstTicket ||= k.id;
  }
  await say(b.page, firstTicket, "The first three chapters are done. Screenshots follow tomorrow.");
  await say(a.page, firstTicket, "Looks good so far. Please add a section about sharing, ", { mention: bob });
  at.ticket = `/k/${firstTicket}`;

  // A document with text, the chart embedded, a file and comments.
  await a.page.goto(`/s/${space}`);
  await a.page.locator("#page .page-actions button:has-text('New document')").click();
  await a.page.waitForURL(/\/d\//);
  await a.page.keyboard.type("Launch report");
  await a.page.keyboard.press("Enter");
  const editor = a.page.locator("#page .editor-host.is-ready .ProseMirror");
  await expect(editor).toBeFocused();
  const k = a.page.keyboard;
  await k.type("The campaign budget by region, as of today. Ask @bo");
  await expect(a.page.locator(".mention-menu .mention-item", { hasText: "bob" })).toBeVisible();
  await k.press("Enter");
  await k.type("about the numbers for the South.");
  await k.press("Enter");
  await k.type("/embed");
  await a.page.locator(".slash-menu .slash-item", { hasText: "Embedded view" }).click();
  const picker = a.page.locator("dialog.embed-picker[open]");
  await picker.locator("input").fill("Campaigns");
  await picker.locator("[data-source]", { hasText: "Campaigns" }).first().click();
  await picker.locator("[data-view-pick]", { hasText: "Budget by region" }).click();
  await expect(a.page.locator(".embed canvas")).toBeVisible();
  await expect(a.page.locator("#page [data-sync]")).toBeHidden({ timeout: 15_000 });
  const doc = new URL(a.page.url()).pathname.split("/").pop()!;
  await say(b.page, doc, "The South looks high because of the trade fair. I would keep it.");
  await say(a.page, doc, "Agreed. I will note that in the summary.");
  at.doc = `/d/${doc}`;
  // A drawing of a real size, made in the page.
  const drawing: string = await a.page.evaluate(() => {
    const c = document.createElement("canvas");
    c.width = 960;
    c.height = 540;
    const g = c.getContext("2d")!;
    g.fillStyle = "#f1f3f7";
    g.fillRect(0, 0, 960, 540);
    const boxes: [number, number, number, number, string][] = [
      [60, 60, 380, 200, "#2563eb"], [480, 60, 420, 120, "#0f766e"], [480, 220, 200, 260, "#b45309"],
      [720, 220, 180, 260, "#7c3aed"], [60, 300, 380, 180, "#475569"],
    ];
    for (const [x, y, w, h, colour] of boxes) {
      g.fillStyle = colour;
      g.fillRect(x, y, w, h);
    }
    return c.toDataURL("image/png").split(",")[1];
  });
  const up = await a.page.request.post(`/ui/files/${doc}`, { multipart: { file: { name: "stand-layout.png", mimeType: "image/png", buffer: Buffer.from(drawing, "base64") } }, headers: headers() });
  expect(up.status(), await up.text()).toBe(201);
  at.file = `/f/${(await up.json()).id}/page`;

  // A workflow for the editor.
  // Workflow names are unique: on a database that has one already, this one gets a number.
  const listed = await (await m.page.request.get("/admin/workflows")).text();
  const taken = (listed.match(/Campaign approval/g) ?? []).length;
  const flow = await send(m.page, "POST", "/ui/admin/workflows", {
    name: taken ? `Campaign approval ${Date.now() % 1000}` : "Campaign approval",
    states: [
      { name: "Idea", category: "open", initial: true }, { name: "Planned", category: "active" },
      { name: "Running", category: "active" }, { name: "Finished", category: "done" },
    ],
    transitions: [
      { from: "Idea", to: "Planned", right: 4 }, { from: "Planned", to: "Idea", right: 4 }, { from: "Planned", to: "Running", right: 8 },
      { from: "Running", to: "Finished", right: 4 }, { from: "Finished", to: "Running", right: 8 },
    ],
  });
  at.workflow = `/admin/workflows/${flow.id}`;
  for (const s of [a, b, m]) await s.ctx.close();
}

async function shot(page: Page, name: string) {
  await page.waitForTimeout(400);
  await page.screenshot({ path: `${DIR}/${name}.png`, animations: "disabled", caret: "initial" });
}

test.describe.configure({ mode: "serial" });

test.beforeAll(async ({ browser }) => {
  test.setTimeout(240_000);
  await ensureUsers();
  await seed(browser);
});

for (const v of VARIANTS) {
  for (const theme of THEMES) {
    test(`part 2 screens ${v.name} ${theme}`, async ({ browser }) => {
      test.setTimeout(240_000);
      const suffix = `${v.name}-${theme}`;
      const opts = { viewport: v.viewport, dark: theme === "dark" };
      const a = await session(browser, ADA, opts);
      const b = await session(browser, BOB, opts);
      const m = await session(browser, MASTER, opts);

      // Channel with a thread open.
      await a.page.goto(at.channel);
      await expect(a.page.locator("#panel-root .panel--thread .msgs--thread .msg")).toHaveCount(2);
      // The panel takes the focus when it opens; the pictures show it as after a click.
      await a.page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
      await shot(a.page, `20-channel-thread-${suffix}`);
      if (await a.page.locator("#panel-root [data-close-panel]").isVisible()) await a.page.locator("#panel-root [data-close-panel]").click();

      // Composer with the mention menu.
      await a.page.goto(at.channel.split("?")[0]);
      await a.page.locator("#page [data-composer] .ProseMirror").click();
      await a.page.keyboard.type("Thanks for the reminder @");
      await expect(a.page.locator(".mention-menu .mention-item").first()).toBeVisible();
      await shot(a.page, `21-mention-menu-${suffix}`);
      await a.page.keyboard.press("Escape");

      // Direct message.
      await a.page.goto(at.dm);
      // The two may have talked before, in another test: the conversation ends with ours.
      await expect(a.page.locator("#page .msg").last()).toContainText("I will send an invitation.");
      await shot(a.page, `22-direct-message-${suffix}`);

      // Document with an embedded chart and comments.
      await a.page.goto(at.doc);
      await expect(a.page.locator(".embed canvas")).toBeVisible();
      await expect(a.page.locator("#page .comments .msg")).toHaveCount(2);
      await shot(a.page, `23-document-embed-${suffix}`);
      await a.page.locator("#page .comments [data-composer]").scrollIntoViewIfNeeded();
      await shot(a.page, `23-document-comments-${suffix}`);

      // Ticket page.
      await b.page.goto(at.ticket);
      await expect(b.page.locator("#page .ticket__number")).toBeVisible();
      await expect(b.page.locator("#page .comments .msg")).toHaveCount(2);
      await shot(b.page, `24-ticket-${suffix}`);

      // Board.
      await a.page.goto(`/s/${at.space}?tab=tickets`);
      await expect(a.page.locator(".board-col .ticket-card")).toHaveCount(6);
      await shot(a.page, `25-board-${suffix}`);

      // Calendar and chart views.
      await a.page.goto(at.calendar);
      await expect(a.page.locator(".calendar-item").first()).toBeVisible();
      await shot(a.page, `26-calendar-${suffix}`);
      await a.page.goto(at.chart);
      await expect(a.page.locator(".view-host canvas")).toBeVisible();
      await shot(a.page, `27-chart-${suffix}`);

      // File page.
      await a.page.goto(at.file);
      await expect(a.page.locator(".file-page .page-title")).toHaveText("stand-layout.png");
      await shot(a.page, `28-file-${suffix}`);

      // Inbox (Bob: mentions, replies, assignments, state changes).
      await b.page.goto("/inbox");
      await expect(b.page.locator(".inbox-item").first()).toBeVisible();
      await shot(b.page, `29-inbox-${suffix}`);

      // Workflow editor.
      await m.page.goto(at.workflow);
      await expect(m.page.locator("[data-workflow-editor] .wf-matrix")).toBeVisible();
      await shot(m.page, `30-workflow-editor-${suffix}`);
      await m.page.locator("[data-workflow-editor] .wf-matrix").scrollIntoViewIfNeeded();
      await m.page.locator("[data-workflow-editor] button", { hasText: "Save" }).scrollIntoViewIfNeeded();
      await shot(m.page, `30-workflow-matrix-${suffix}`);

      for (const s of [a, b, m]) await s.ctx.close();
    });
  }
}
