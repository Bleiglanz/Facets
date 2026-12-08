import { expect, test, type Page } from "@playwright/test";
import { ADA, BOB, baseURL, closeAll, ensureUsers, homeId, session } from "./helpers";

test.beforeAll(ensureUsers);

const headers = () => ({ Origin: baseURL() });
const shot = async (page: Page, name: string) => {
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/${name}.png` });
};

test("the palette and the search page find messages, tickets and channels, narrowed by type", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  // One word that nothing else contains.
  const word = "quokka" + Math.random().toString(36).slice(2, 8);
  await a.page.goto("/");
  const home = await homeId(a.page);
  const channel: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "channel" }, headers: headers() })).json()).id;
  await a.page.request.post(`/ui/nodes/${channel}/rename`, { form: { title: `${word}-talk` }, headers: headers() });
  const ticket = await (await a.page.request.post("/ui/tickets", { form: { container: home, title: `Feed the ${word}` }, headers: headers() })).json();
  await a.page.goto(`/c/${channel}`);
  await a.page.locator("#page [data-composer] .ProseMirror").click();
  await a.page.keyboard.type(`Has anyone seen the ${word} today`);
  await a.page.keyboard.press("Enter");
  await expect(a.page.locator("#page .msg")).toHaveCount(1);

  // Bob's palette: the channel and the ticket by title, the message by its text.
  await b.page.goto("/");
  await b.page.keyboard.press("Control+k");
  const palette = b.page.locator("dialog.palette[open]");
  await palette.locator(".palette__input").fill(word);
  await expect(palette.locator(".palette__item")).toHaveCount(3);
  await expect(palette.locator(".palette__item[data-facet=ticket]")).toContainText(`T-${ticket.number} Feed the ${word}`);
  await expect(palette.locator(".palette__item[data-facet=channel]")).toContainText(`${word}-talk`);
  const message = palette.locator(".palette__item[data-facet=message]");
  await expect(message).toContainText(`${word}-talk`);
  await expect(message.locator(".palette__item-sub")).toContainText("ada: ");
  await expect(message.locator("mark")).toHaveText(word);
  await shot(b.page, "palette-types");
  // The type filter, by mouse and back to the input.
  await palette.locator("[data-type=message]").click();
  await expect(palette.locator("[data-type=message]")).toHaveAttribute("aria-pressed", "true");
  await expect(palette.locator(".palette__input")).toBeFocused();
  await expect(palette.locator(".palette__item")).toHaveCount(1);
  await expect(palette.locator(".palette__item")).toHaveAttribute("data-facet", "message");
  // Enter opens the channel at the message.
  await b.page.keyboard.press("Enter");
  await expect(b.page).toHaveURL(new RegExp(`/c/${channel}\\?at=`));
  await expect(b.page.locator("#page .msg")).toContainText(`Has anyone seen the ${word} today`);

  // By ticket number.
  await b.page.keyboard.press("Control+k");
  await b.page.locator("dialog.palette[open] .palette__input").fill(`T-${ticket.number}`);
  const byNumber = b.page.locator("dialog.palette[open] .palette__item").first();
  await expect(byNumber).toContainText(`Feed the ${word}`);
  await b.page.keyboard.press("Enter");
  await expect(b.page).toHaveURL(new RegExp(`/k/${ticket.id}$`));

  // The search page has the same filter as links.
  await b.page.goto(`/search?q=${word}`);
  await expect(b.page.locator(".search-hit")).toHaveCount(3);
  await shot(b.page, "search-types");
  await b.page.locator(".search-types [data-type=ticket]").click();
  await expect(b.page).toHaveURL(new RegExp(`type=ticket`));
  await expect(b.page.locator(".search-types [data-type=ticket]")).toHaveAttribute("aria-current", "true");
  await expect(b.page.locator(".search-hit")).toHaveCount(1);
  await expect(b.page.locator(".search-hit")).toContainText(`Feed the ${word}`);
  await b.page.locator(".search-types [data-type=file]").click();
  await expect(b.page.locator("#page")).toContainText("No results");
  await expect(b.page.locator(".search-hit")).toHaveCount(0);
  await closeAll(a.ctx, b.ctx);
});
