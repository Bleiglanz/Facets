import { expect, test } from "@playwright/test";
import { ADA, MASTER, addRow, closeAll, ensureUsers, gridCell, makeTable, rowCells, session } from "./helpers";

// The smaller defects of the review (implementation2.md section 2).

test.beforeAll(ensureUsers);

test("a submitting control is busy while its request is pending, and a taken name is said at the field", async ({ browser }) => {
  const a = await session(browser, ADA);
  const t = await makeTable(a.page, "Busy states");
  await a.page.goto(`/t/${t.id}`);
  await expect(a.page.locator(".grid-add-col")).toBeVisible();

  // Hold the request back, so that the pending state can be looked at.
  let posts = 0;
  let release: () => void = () => {};
  const held = new Promise<void>((r) => (release = r));
  await a.page.route(`**/api/tables/${t.id}/columns`, async (route) => {
    posts += 1;
    await held;
    await route.continue();
  });
  await a.page.locator(".grid-add-col").click();
  const dialog = a.page.locator("dialog[open]");
  await dialog.locator("#col-name").fill("Amount");
  const submit = dialog.locator("button[type=submit]");
  await submit.click();
  await expect(submit).toBeDisabled();
  await expect(submit).toHaveAttribute("aria-busy", "true");
  // A second click and a second Enter send nothing.
  await submit.click({ force: true });
  await dialog.locator("#col-name").press("Enter");
  await a.page.waitForTimeout(300);
  expect(posts).toBe(1);
  release();
  await expect(dialog).toBeHidden();
  await expect(a.page.locator(".tabulator-col-title:has-text('Amount')")).toBeVisible();
  await a.page.unroute(`**/api/tables/${t.id}/columns`);

  // The same name again: 409, shown under the field; no toast.
  await a.page.locator(".grid-add-col").click();
  await dialog.locator("#col-name").fill("Amount");
  await submit.click();
  await expect(dialog.locator(".field-error")).toHaveText("A column with this name already exists");
  await expect(dialog.locator("#col-name")).toHaveAttribute("aria-invalid", "true");
  await expect(dialog.locator("#col-name")).toBeFocused();
  await expect(submit).toBeEnabled();
  await expect(a.page.locator(".toast--error")).toHaveCount(0);
  // Typing clears the message; another name goes through.
  await dialog.locator("#col-name").fill("Amount due");
  await expect(dialog.locator(".field-error")).toHaveCount(0);
  await submit.click();
  await expect(dialog).toBeHidden();

  // Renaming to a taken name: the same.
  await a.page.locator(".tabulator-col", { hasText: "Amount due" }).locator(".grid-th__menu").click();
  await a.page.locator(".menu.is-open .menu-item:has-text('Rename')").click();
  await dialog.locator("#col-rename").fill("Amount");
  await dialog.locator("button[type=submit]").click();
  await expect(dialog.locator(".field-error")).toHaveText("A column with this name already exists");
  await dialog.locator("button:has-text('Cancel')").click();

  // "New" row: one click, one row, while the request is pending.
  let rows = 0;
  let releaseRow: () => void = () => {};
  const heldRow = new Promise<void>((r) => (releaseRow = r));
  await a.page.route(`**/api/tables/${t.id}/rows`, async (route) => {
    if (route.request().method() !== "POST") return route.continue();
    rows += 1;
    await heldRow;
    await route.continue();
  });
  const add = a.page.locator(".grid-add-row");
  await add.click();
  await expect(add).toBeDisabled();
  await expect(a.page.locator(".grid-toolbar [data-grid=new]")).toBeDisabled();
  await add.click({ force: true });
  await a.page.waitForTimeout(300);
  expect(rows).toBe(1);
  releaseRow();
  await expect(a.page.locator(".tabulator-row")).toHaveCount(1);
  await expect(add).toBeEnabled();
  await a.ctx.close();
});

test("controls that send their request through htmx are busy too", async ({ browser }) => {
  const m = await session(browser, MASTER);
  await m.page.goto("/admin/groups");
  let release: () => void = () => {};
  const held = new Promise<void>((r) => (release = r));
  let posts = 0;
  await m.page.route("**/ui/admin/groups", async (route) => {
    if (route.request().method() !== "POST") return route.continue();
    posts += 1;
    await held;
    await route.continue();
  });
  const name = `Reviewers ${Date.now()}`;
  await m.page.locator("input[name=name]").fill(name);
  const create = m.page.locator("button:has-text('Create group')");
  await create.click();
  await expect(create).toBeDisabled();
  await expect(create).toHaveAttribute("aria-busy", "true");
  await create.click({ force: true });
  await m.page.waitForTimeout(300);
  expect(posts).toBe(1);
  release();
  await expect(m.page.locator(".group-card", { hasText: name })).toHaveCount(1);
  await m.page.unroute("**/ui/admin/groups");

  // The same name again is said at the field.
  await m.page.locator("input[name=name]").fill(name);
  await m.page.locator("button:has-text('Create group')").click();
  await expect(m.page.locator(".field-error")).toBeVisible();
  await expect(m.page.locator("input[name=name]")).toHaveAttribute("aria-invalid", "true");
  await expect(m.page.locator(".group-card", { hasText: name })).toHaveCount(1);

  // The sign-in button as well.
  await m.page.goto("/account");
  await m.ctx.clearCookies();
  await m.page.goto("/login");
  // The answer replaces the page, so the page itself notes what the button looked like
  // while the request was on its way.
  await m.page.evaluate(() => {
    document.addEventListener("submit", () => {
      setTimeout(() => {
        const b = document.querySelector<HTMLButtonElement>("button[type=submit]")!;
        sessionStorage.setItem("sign-in-busy", `${b.disabled} ${b.getAttribute("aria-busy")}`);
      }, 20);
    });
  });
  await m.page.fill("#username", MASTER.name);
  await m.page.fill("#password", MASTER.password);
  await m.page.locator("button[type=submit]").click();
  await m.page.waitForURL((u) => !u.pathname.startsWith("/login"));
  expect(await m.page.evaluate(() => sessionStorage.getItem("sign-in-busy"))).toBe("true true");
  await m.ctx.close();
});

test("the column count follows the schema and is singular for one", async ({ browser }) => {
  const a = await session(browser, ADA);
  const t = await makeTable(a.page, "Counting columns");
  await a.page.goto(`/t/${t.id}`);
  const meta = a.page.locator(".table-header__meta");
  await expect(meta).toContainText("1 column");
  await expect(meta).not.toContainText("1 columns");

  await a.page.locator(".grid-add-col").click();
  const dialog = a.page.locator("dialog[open]");
  await dialog.locator("#col-name").fill("Stage");
  await dialog.locator("button[type=submit]").click();
  await expect(dialog).toBeHidden();
  await expect(meta).toContainText("2 columns");

  await a.page.locator(".tabulator-col", { hasText: "Stage" }).locator(".grid-th__menu").click();
  await a.page.locator(".menu.is-open .menu-item:has-text('Delete column')").click();
  await dialog.locator("button[type=submit]").click();
  await expect(dialog).toBeHidden();
  await expect(meta).toContainText("1 column");
  await expect(meta).not.toContainText("columns");

  // The server renders the same.
  await a.page.reload();
  await expect(meta).toContainText("1 column");
  await expect(meta).not.toContainText("columns");
  // Rows: "1 row", "2 rows".
  await addRow(a.page, t, { Name: "One" });
  await a.page.reload();
  await expect(a.page.locator(".grid-count")).toHaveText("1 row");
  // The page's event stream opens just after the page; give it that moment.
  await a.page.waitForTimeout(1_000);
  await addRow(a.page, t, { Name: "Two" });
  await expect(a.page.locator(".grid-count")).toHaveText("2 rows");
  await a.ctx.close();
});

test("after Restrict access the share dialog lists the caller and the administrator's access", async ({ browser }) => {
  const a = await session(browser, ADA);
  await a.page.goto("/");
  await a.page.locator("#page .page-actions button:has-text('New document')").click();
  await a.page.waitForURL(/\/d\//);
  await a.page.keyboard.type("Only mine");
  await a.page.waitForTimeout(800);
  await a.page.locator("#page .topbar button:has-text('Share')").click();
  const dialog = a.page.locator("dialog[open]");
  await dialog.locator("button:has-text('Restrict access')").click();
  await expect(dialog).toContainText("Restricted");
  const me = dialog.locator(".share-entry", { hasText: "ada" });
  await expect(me).toHaveCount(1);
  await expect(me.locator(".share-entry__you")).toHaveText("you");
  await expect(dialog).toContainText("The workspace administrator always has access");
  await expect(dialog).not.toContainText("Nobody has access");
  await dialog.locator("button:has-text('Done')").click();

  // The master restricting a page of their own reads the same way.
  const m = await session(browser, MASTER);
  await m.page.goto("/");
  await m.page.locator("#page .page-actions button:has-text('New document')").click();
  await m.page.waitForURL(/\/d\//);
  await m.page.keyboard.type("Board only");
  await m.page.waitForTimeout(800);
  await m.page.locator("#page .topbar button:has-text('Share')").click();
  const md = m.page.locator("dialog[open]");
  await md.locator("button:has-text('Restrict access')").click();
  await expect(md).toContainText("Restricted");
  await expect(md.locator(".share-entry", { hasText: "system" }).locator(".share-entry__you")).toHaveText("you");
  await expect(md).not.toContainText("Nobody has access");
  await closeAll(a.ctx, m.ctx);
});

test("date and date-time cells: typed or picked from the app's own calendar", async ({ browser }) => {
  const a = await session(browser, ADA);
  const t = await makeTable(a.page, "Deadlines", [
    { name: "Due", kind: "date" },
    { name: "Starts", kind: "timestamp" },
  ]);
  const row = await addRow(a.page, t, { Name: "Launch" });
  await a.page.goto(`/t/${t.id}`);
  const due = gridCell(a.page, "Launch", t.cols.Due);
  const starts = gridCell(a.page, "Launch", t.cols.Starts);
  const popover = a.page.locator(".date-popover");

  // Typed with the keyboard.
  await due.click();
  const editor = a.page.locator(".tabulator-cell input.grid-editor");
  await expect(editor).toBeFocused();
  await expect(editor).toHaveAttribute("type", "text");
  await expect(popover).toBeVisible();
  await a.page.keyboard.type("2026-03-14");
  await expect(popover.locator(".date-popover__day.is-selected")).toHaveAttribute("data-date", "2026-03-14");
  await a.page.keyboard.press("Enter");
  await expect(popover).toHaveCount(0);
  await expect(due).toHaveText("Mar 14, 2026");
  await expect.poll(async () => (await rowCells(a.page, t, row)).Due).toBe("2026-03-14");

  // Picked with the keyboard: into the grid, one day on, one week on, a month on.
  await due.click();
  await a.page.keyboard.press("ArrowDown");
  await expect(popover.locator("[data-date='2026-03-14']")).toBeFocused();
  await a.page.keyboard.press("ArrowRight");
  await a.page.keyboard.press("ArrowDown");
  await expect(popover.locator("[data-date='2026-03-22']")).toBeFocused();
  await a.page.keyboard.press("PageDown");
  await expect(popover.locator(".date-popover__month")).toHaveText("April 2026");
  await expect(popover.locator("[data-date='2026-04-22']")).toBeFocused();
  await a.page.keyboard.press("Enter");
  await expect(popover).toHaveCount(0);
  await expect(due).toHaveText("Apr 22, 2026");
  await expect.poll(async () => (await rowCells(a.page, t, row)).Due).toBe("2026-04-22");

  // Picked with the pointer.
  await due.click();
  await popover.locator("[aria-label='Previous month']").click();
  await popover.locator("[data-date='2026-03-05']").click();
  await expect(due).toHaveText("Mar 5, 2026");
  // Something that is not a date changes nothing; Escape gives up.
  await due.click();
  await a.page.keyboard.type("soon");
  await a.page.keyboard.press("Enter");
  await expect(due).toHaveText("Mar 5, 2026");
  await due.click();
  await a.page.keyboard.type("2030-01-01");
  await a.page.keyboard.press("Escape");
  await expect(popover).toHaveCount(0);
  await expect(due).toHaveText("Mar 5, 2026");
  await expect.poll(async () => (await rowCells(a.page, t, row)).Due).toBe("2026-03-05");

  // Date and time: a day from the grid, the time typed.
  await starts.click();
  await expect(popover).toBeVisible();
  await a.page.keyboard.type("2026-03-14 09:30");
  await a.page.keyboard.press("Enter");
  await expect(starts).toContainText("Mar 14, 2026");
  await expect(starts).toContainText("09:30");
  // 09:30 in Berlin (the browser's zone in these tests) is 08:30 UTC.
  await expect.poll(async () => String((await rowCells(a.page, t, row)).Starts)).toContain("2026-03-14T08:30");
  await starts.click();
  await popover.locator("[data-date='2026-03-16']").click();
  await expect(popover).toBeVisible();
  const time = popover.locator(".date-popover__time input");
  await expect(time).toHaveValue("09:30");
  await time.fill("17:45");
  await time.press("Enter");
  await expect(popover).toHaveCount(0);
  await expect(starts).toContainText("Mar 16, 2026");
  await expect.poll(async () => String((await rowCells(a.page, t, row)).Starts)).toContain("2026-03-16T16:45");
  // Clear.
  await starts.click();
  await popover.locator("button:has-text('Clear')").click();
  await expect(starts).toHaveText("");
  await expect.poll(async () => (await rowCells(a.page, t, row)).Starts).toBeNull();

  // The row form uses the same picker.
  await a.page.goto(`/t/${t.id}/r/${row}`);
  const field = a.page.locator(`.row-form input[data-col="${t.cols.Due}"]`);
  await expect(field).toHaveValue("2026-03-05");
  await field.click();
  await expect(popover).toBeVisible();
  await popover.locator("[data-date='2026-03-09']").click();
  await expect(field).toHaveValue("2026-03-09");
  await expect.poll(async () => (await rowCells(a.page, t, row)).Due).toBe("2026-03-09");
  await field.fill("11.03.2026");
  await field.press("Enter");
  await expect(field).toHaveValue("2026-03-11");
  await expect.poll(async () => (await rowCells(a.page, t, row)).Due).toBe("2026-03-11");

  // No native date control anywhere.
  await expect(a.page.locator("input[type=date], input[type=datetime-local]")).toHaveCount(0);
  await a.page.goto(`/t/${t.id}`);
  await gridCell(a.page, "Launch", t.cols.Due).click();
  await expect(a.page.locator("input[type=date], input[type=datetime-local]")).toHaveCount(0);
  await a.ctx.close();
});

test("Tab visits every editable cell, and Space toggles a focused checkbox", async ({ browser }) => {
  const a = await session(browser, ADA);
  const t = await makeTable(a.page, "Checklist", [
    { name: "Done", kind: "boolean" },
    { name: "Note", kind: "text" },
  ]);
  const row = await addRow(a.page, t, { Name: "Pack" });
  await a.page.goto(`/t/${t.id}`);
  const done = gridCell(a.page, "Pack", t.cols.Done);
  const box = done.locator("[role=checkbox]");

  await gridCell(a.page, "Pack", t.cols.Name).click();
  await expect(a.page.locator(".tabulator-cell input.grid-editor")).toBeFocused();
  await a.page.keyboard.press("Tab");
  // The checkbox has the focus.
  await expect(box).toBeFocused();
  await expect(box).toHaveAttribute("aria-checked", "false");
  await a.page.keyboard.press("Space");
  await expect(box).toHaveAttribute("aria-checked", "true");
  await expect.poll(async () => (await rowCells(a.page, t, row)).Done).toBe(true);
  // Still there: Space again, then Tab goes on to the next cell.
  await expect(box).toBeFocused();
  await a.page.keyboard.press("Space");
  await expect(box).toHaveAttribute("aria-checked", "false");
  await expect.poll(async () => (await rowCells(a.page, t, row)).Done).toBe(false);
  await expect(box).toBeFocused();
  await a.page.keyboard.press("Tab");
  const note = gridCell(a.page, "Pack", t.cols.Note);
  await expect(note.locator("input.grid-editor")).toBeFocused();
  await a.page.keyboard.type("Passport");
  // Back with Shift+Tab: the checkbox again.
  await a.page.keyboard.press("Shift+Tab");
  await expect(box).toBeFocused();
  await expect(note).toHaveText("Passport");
  await a.page.keyboard.press("Escape");

  // The pointer still toggles with one click.
  await done.click();
  await expect(box).toHaveAttribute("aria-checked", "true");
  await expect.poll(async () => (await rowCells(a.page, t, row)).Done).toBe(true);
  await done.click();
  await expect(box).toHaveAttribute("aria-checked", "false");
  await expect.poll(async () => (await rowCells(a.page, t, row)).Done).toBe(false);
  await a.ctx.close();
});
