import { expect, request, type Browser, type BrowserContext, type Page } from "@playwright/test";

export const MASTER = { name: "system", password: process.env.E2E_MASTER_PASSWORD ?? "master-password-123" };
export const ADA = { name: "ada", password: "ada-password-1" };
export const BOB = { name: "bob", password: "bob-password-1" };
export type Who = typeof MASTER;

export function baseURL(): string {
  return `http://127.0.0.1:${process.env.E2E_PORT ?? 8091}`;
}

export async function login(page: Page, who: Who) {
  await page.goto("/login");
  await page.fill("#username", who.name);
  await page.fill("#password", who.password);
  await page.click("button[type=submit]");
  await page.waitForURL((u) => !u.pathname.startsWith("/login"));
  await expect(page.locator("#main")).toBeVisible();
}

/** A new browser context signed in as `who`. */
export async function session(browser: Browser, who: Who, opts: { viewport?: { width: number; height: number }; dark?: boolean } = {}) {
  const ctx = await browser.newContext({
    baseURL: baseURL(),
    viewport: opts.viewport ?? { width: 1440, height: 900 },
    colorScheme: opts.dark ? "dark" : "light",
    locale: "en-US",
    timezoneId: "Europe/Berlin",
  });
  const page = await ctx.newPage();
  await login(page, who);
  return { ctx, page };
}

/** An API client signed in as `who` (sends the app's Origin, as a browser does). */
export async function api(who: Who) {
  const ctx = await request.newContext({ baseURL: baseURL(), extraHTTPHeaders: { Origin: baseURL() } });
  const r = await ctx.post("/login", { form: { username: who.name, password: who.password, next: "/" }, maxRedirects: 0 });
  expect(r.status()).toBe(303);
  return ctx;
}

/** Creates ada and bob through the admin endpoint when they do not exist yet. */
export async function ensureUsers() {
  const m = await api(MASTER);
  for (const u of [ADA, BOB]) {
    const r = await m.post("/ui/admin/users", { form: { name: u.name, password: u.password } });
    expect(r.status()).toBe(200);
  }
  await m.dispose();
}

export async function homeId(page: Page): Promise<string> {
  const href = await page.locator(".tree-link:has-text('Home')").first().getAttribute("href");
  return href!.split("/").pop()!;
}

/** Opens a page of the Home space by its title. */
export async function openFromHome(page: Page, title: string) {
  await page.goto("/");
  await page.locator(`#children a:has-text("${title}")`).first().click();
}

/** Waits until the editor has no unsaved local changes (the server saves 2 s later). */
export async function waitSaved(page: Page) {
  await expect(page.locator("[data-sync]").first()).not.toHaveAttribute("data-state", "saving", { timeout: 15_000 });
  await page.waitForTimeout(2_500);
}

export async function closeAll(...ctxs: BrowserContext[]) {
  for (const c of ctxs) await c.close();
}
