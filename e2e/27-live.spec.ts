import { expect, test } from "@playwright/test";
import { ADA, BOB, baseURL, closeAll, ensureUsers, homeId, session } from "./helpers";

test.beforeAll(ensureUsers);

const para = (text: string) => ({ type: "doc", content: [{ type: "paragraph", content: [{ type: "text", text }] }] });

test("live: a burst of messages is fetched in one request, and a stream that was down catches up", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const headers = { Origin: baseURL() };

  const home = await homeId(a.page);
  const channel: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "channel" }, headers })).json()).id;
  await a.page.request.post(`/ui/nodes/${channel}/rename`, { form: { title: "bursts" }, headers });
  const post = async (text: string): Promise<string> => {
    const r = await a.page.request.post(`/ui/messages/${channel}`, { data: { content: para(text) }, headers });
    expect(r.status()).toBe(201);
    return /data-id="([^"]+)"/.exec(await r.text())![1];
  };
  const first = await post("before anyone looks");

  // Bob reads the channel; what his page asks the server for is recorded.
  const asked: string[] = [];
  b.page.on("request", (r) => {
    const path = new URL(r.url()).pathname + new URL(r.url()).search;
    if (path.startsWith("/ui/message")) asked.push(path);
  });
  await b.page.goto(`/c/${channel}`);
  const msgs = b.page.locator("#page .msgs--channel .msg");
  await expect(msgs).toHaveCount(1);
  // The page settles (its stream opened and merged) before the burst.
  await b.page.waitForTimeout(800);
  asked.length = 0;

  // Five messages at once: one request names them all, none is fetched by itself.
  await Promise.all(["one", "two", "three", "four", "five"].map((t) => post(`burst ${t}`)));
  await expect(msgs).toHaveCount(6);
  const changed = asked.filter((p) => p.includes("/changed?ids="));
  expect(asked.filter((p) => /^\/ui\/message\/[0-9a-f-]{36}$/.test(p))).toEqual([]);
  expect(changed.length).toBeGreaterThanOrEqual(1);
  expect(changed.length).toBeLessThanOrEqual(2);
  expect(changed.flatMap((p) => p.split("ids=")[1].split(",")).length).toBe(5);
  // In the order they were written, whatever order they arrived in.
  const ids = await msgs.evaluateAll((els) => els.map((e) => (e as HTMLElement).dataset.id!));
  expect([...ids].sort()).toEqual(ids);

  // An edit and a deletion come the same way.
  asked.length = 0;
  await a.page.request.post(`/ui/messages/${first}/edit`, { data: { content: para("rewritten meanwhile") }, headers });
  await a.page.request.post(`/ui/messages/${ids[1]}/delete`, { headers });
  await expect(msgs).toHaveCount(5);
  await expect(msgs.first()).toContainText("rewritten meanwhile");
  await expect(msgs.first()).toContainText("(edited)");

  // Bob's stream is down for a while: he opens a thread, which makes the page open its
  // stream anew, and the new one is held back. Three messages are written meanwhile.
  let release = () => {};
  const held = new Promise<void>((r) => (release = r));
  let reopened = "";
  await b.page.route("**/events?**", async (route) => {
    reopened = route.request().url();
    await held;
    await route.continue();
  });
  await msgs.last().hover();
  await msgs.last().locator("[data-msg-action=thread]").first().click();
  await expect(b.page.locator("#panel-root [data-thread]")).toBeVisible();
  await expect.poll(() => reopened).toMatch(/[?&]last=[0-9a-f]+-[0-9]+/);
  for (const t of ["missed one", "missed two", "missed three"]) await post(t);
  await b.page.waitForTimeout(500);
  await expect(msgs).toHaveCount(5);
  asked.length = 0;
  release();
  // The stream said what it saw last and is sent the three: they are fetched by id, and
  // the newest page of the channel is not fetched again.
  await expect(msgs).toHaveCount(8);
  await expect(msgs.last()).toContainText("missed three");
  const after = asked.filter((p) => p.includes(`/ui/messages/${channel}`));
  expect(after.length).toBeGreaterThanOrEqual(1);
  expect(after.filter((p) => !p.includes("/changed?ids="))).toEqual([]);
  expect(after.flatMap((p) => p.split("ids=")[1].split(",")).length).toBe(3);

  await closeAll(a.ctx, b.ctx);
});
