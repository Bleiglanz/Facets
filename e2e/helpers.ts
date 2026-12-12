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
    // E2E_DARK=1 runs a spec in the dark theme, for its screenshots (SHOTS).
    colorScheme: (opts.dark ?? !!process.env.E2E_DARK) ? "dark" : "light",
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
    // 409: the user exists already.
    expect([200, 409]).toContain(r.status());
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

export interface NewColumn {
  name: string;
  kind: string;
  target?: string;
  /** A relation whose cells hold several targets. */
  multi?: boolean;
  /** The first options of a select column. */
  choices?: { label: string; color?: string }[];
}

/**
 * Creates a table in Home through the API, as the user of `page`. Returns its id and the
 * column ids by name ("Name" is the primary column every table starts with).
 */
export async function makeTable(page: Page, title: string, columns: NewColumn[] = []) {
  const headers = { Origin: baseURL() };
  if (!(await page.locator(".tree-link:has-text('Home')").count())) await page.goto("/");
  const home = await homeId(page);
  const created = await page.request.post("/ui/nodes", { form: { container: home, facet: "datatable" }, headers });
  expect(created.status()).toBe(200);
  const id: string = (await created.json()).id;
  expect((await page.request.post(`/ui/nodes/${id}/rename`, { form: { title }, headers })).status()).toBe(200);
  for (const c of columns) {
    const r = await page.request.post(`/api/tables/${id}/columns`, { data: c, headers });
    expect(r.status(), await r.text()).toBe(201);
  }
  const schema = await (await page.request.get(`/api/tables/${id}/schema`)).json();
  const cols: Record<string, number> = {};
  for (const c of schema.columns) cols[c.name] = c.id;
  return { id, cols, home };
}

/** Adds a row through the API; `values` are by column name. Returns the row id. */
export async function addRow(page: Page, table: { id: string; cols: Record<string, number> }, values: Record<string, unknown>) {
  const data: Record<string, unknown> = {};
  for (const [name, v] of Object.entries(values)) data[String(table.cols[name])] = v;
  const r = await page.request.post(`/api/tables/${table.id}/rows`, { data, headers: { Origin: baseURL() } });
  expect(r.status(), await r.text()).toBe(201);
  return (await r.json()).id as string;
}

/** The cells of a row as the API returns them, by column name. */
export async function rowCells(page: Page, table: { id: string; cols: Record<string, number> }, row: string) {
  const r = await (await page.request.get(`/api/tables/${table.id}/rows/${row}`)).json();
  const out: Record<string, unknown> = {};
  for (const [name, id] of Object.entries(table.cols)) out[name] = r.cells[id] ?? r.relations?.[id] ?? null;
  return out;
}

/** The grid cell of a row (by the text of its first cell) in a column (by its title). */
export function gridCell(page: Page, rowText: string, column: number) {
  return page.locator(".tabulator-row", { hasText: rowText }).locator(`.tabulator-cell[tabulator-field="c${column}"]`);
}
