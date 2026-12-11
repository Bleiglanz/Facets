import { expect, test } from "@playwright/test";
import { ADA, BOB, addRow, api, baseURL, closeAll, ensureUsers, gridCell, homeId, makeTable, session, waitSaved } from "./helpers";

test.beforeAll(ensureUsers);

// A real 2x2 PNG.
const PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  "base64",
);
const CY = { name: "cy", password: "cy-password-12" };

test("an image uploaded into a document is seen by the other reader and hidden from a third user", async ({ browser }) => {
  const m = await api({ name: "system", password: process.env.E2E_MASTER_PASSWORD ?? "master-password-123" });
  expect([200, 409]).toContain((await m.post("/ui/admin/users", { form: CY })).status());
  await m.dispose();

  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const headers = { Origin: baseURL() };

  // Ada's document, restricted to her and Bob (read).
  const home = await homeId(a.page);
  const doc: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "document" }, headers })).json()).id;
  await a.page.request.post(`/ui/nodes/${doc}/rename`, { form: { title: "Floor plan" }, headers });
  await a.page.goto(`/d/${doc}`);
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

  await b.page.goto(`/d/${doc}`);
  const bEditor = b.page.locator(".document .ProseMirror").first();
  await expect(bEditor).toHaveAttribute("contenteditable", "false");
  // A reader sees no attachment section while there is nothing attached.
  await expect(b.page.locator("[data-attachments]")).toBeHidden();

  // Ada: the slash menu offers "Image"; the chosen file is uploaded and placed in the text.
  const aEditor = a.page.locator(".document .ProseMirror").first();
  await aEditor.click();
  await a.page.keyboard.type("The plan:");
  await a.page.keyboard.press("Enter");
  await a.page.keyboard.type("/image");
  await expect(a.page.locator(".slash-item.is-active")).toContainText("Image");
  const chooser = a.page.waitForEvent("filechooser");
  await a.page.keyboard.press("Enter");
  await (await chooser).setFiles({ name: "plan.png", mimeType: "image/png", buffer: PNG });
  const aImg = aEditor.locator("img");
  await expect(aImg).toHaveCount(1);
  const src = (await aImg.getAttribute("src"))!;
  expect(src).toMatch(/^\/f\/[0-9a-f-]{36}$/);
  await expect.poll(() => aImg.evaluate((i: HTMLImageElement) => i.naturalWidth)).toBe(2);
  await waitSaved(a.page);

  // The file is attached to the document.
  const aFiles = a.page.locator("[data-attachments]");
  await expect(aFiles.locator(".attach")).toHaveCount(1);
  await expect(aFiles.locator(".attach img")).toHaveAttribute("alt", "plan.png");

  // Bob sees the image arrive, loaded, and the attachment, without a reload.
  const bImg = bEditor.locator("img");
  await expect(bImg).toHaveCount(1);
  await expect(bImg).toHaveAttribute("src", src);
  await expect.poll(() => bImg.evaluate((i: HTMLImageElement) => i.naturalWidth)).toBe(2);
  await expect(b.page.locator("[data-attachments] .attach")).toHaveCount(1);
  await expect(b.page.locator("[data-attachments] [data-upload]")).toHaveCount(0);

  // A dropped text file is attached, not placed in the text.
  const data = await a.page.evaluateHandle(() => {
    const dt = new DataTransfer();
    dt.items.add(new File(["minutes of the meeting"], "minutes.txt", { type: "text/plain" }));
    return dt;
  });
  const box = (await aEditor.locator("p").first().boundingBox())!;
  await aEditor.dispatchEvent("drop", { dataTransfer: data, clientX: box.x + 20, clientY: box.y + box.height / 2 });
  await expect(aFiles.locator(".attach")).toHaveCount(2);
  await expect(aFiles).toContainText("minutes.txt");
  await expect(aEditor.locator("img")).toHaveCount(1);
  await expect(b.page.locator("[data-attachments] .attach")).toHaveCount(2);

  // The file page: preview, metadata, download; the text file is served as a download.
  await b.page.locator("[data-attachments] .attach--image").click();
  await expect(b.page).toHaveURL(new RegExp(`${src}/page$`));
  await expect(b.page.locator(".file-page .page-title")).toHaveText("plan.png");
  await expect(b.page.locator(".file-page .page-meta")).toContainText("Uploaded by ada");
  await expect(b.page.locator(".file-preview img")).toBeVisible();
  const raw = await b.page.request.get(src);
  expect(raw.status()).toBe(200);
  expect(raw.headers()["content-type"]).toBe("image/png");
  expect(raw.headers()["x-content-type-options"]).toBe("nosniff");
  expect(raw.headers()["content-security-policy"]).toBe("default-src 'none'; sandbox");
  const txtHref = (await a.page.locator("[data-attachments] .attach:has-text('minutes.txt')").getAttribute("href"))!;
  const txt = await b.page.request.get(txtHref.replace(/\/page$/, ""));
  expect(txt.headers()["content-disposition"]).toMatch(/^attachment;/);
  expect(txt.headers()["content-type"]).toBe("application/octet-stream");

  // Cy has no access to the document: the file does not exist for them.
  const c = await session(browser, CY);
  for (const path of [src, `${src}/page`, `${src}?download=1`, txtHref]) {
    expect((await c.page.request.get(path)).status(), path).toBe(404);
  }
  await c.page.goto(`${src}/page`);
  await expect(c.page.locator("#main")).toContainText(/not found|doesn't exist|no access/i);

  // No console errors from the content security policy on either side.
  await closeAll(a.ctx, b.ctx, c.ctx);
});

test("files go out with a chat message and show under it for both", async ({ browser }) => {
  const a = await session(browser, ADA);
  const b = await session(browser, BOB);
  const headers = { Origin: baseURL() };
  const home = await homeId(a.page);
  const ch: string = (await (await a.page.request.post("/ui/nodes", { form: { container: home, facet: "channel" }, headers })).json()).id;
  await a.page.goto(`/c/${ch}`);
  await b.page.goto(`/c/${ch}`);

  const composer = a.page.locator(".msgs--channel [data-composer]");
  await expect(composer.locator(".ProseMirror")).toBeVisible();
  const chooser = a.page.waitForEvent("filechooser");
  await composer.locator("[data-composer-attach]").click();
  await (await chooser).setFiles([
    { name: "shot.png", mimeType: "image/png", buffer: PNG },
    { name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("notes") },
  ]);
  await expect(composer.locator("[data-attachment]")).toHaveCount(2);
  // One is taken back before sending.
  await composer.locator("[data-attachment]:has-text('notes.txt') .attach__remove").click();
  await expect(composer.locator("[data-attachment]")).toHaveCount(1);
  // Files alone are enough to send.
  await expect(composer.locator("[data-composer-send]")).toBeEnabled();
  await composer.locator("[data-composer-send]").click();
  await expect(composer.locator("[data-attachment]")).toHaveCount(0);

  for (const page of [a.page, b.page]) {
    const msg = page.locator(".msgs--channel .msg").last();
    const img = msg.locator(".msg__files .attach--image img");
    await expect(img).toHaveCount(1);
    await expect.poll(() => img.evaluate((i: HTMLImageElement) => i.naturalWidth)).toBe(2);
  }
  await closeAll(a.ctx, b.ctx);
});

test("a File column takes an upload in the grid and shows it as a chip with a thumbnail", async ({ browser }) => {
  const a = await session(browser, ADA);
  const headers = { Origin: baseURL() };
  const t = await makeTable(a.page, "Invoices", []);
  const row = await addRow(a.page, t, { Name: "Invoice 7" });
  await a.page.goto(`/t/${t.id}`);

  // "File" is one of the column types.
  await a.page.locator("button[aria-label='Add a column']").click();
  const dialog = a.page.locator("dialog[open]");
  await dialog.locator("#col-name").fill("Scan");
  await dialog.locator(".kind-option:has-text('File')").click();
  await dialog.locator("button[type=submit]").click();
  await expect(dialog).toHaveCount(0);
  const schema = await (await a.page.request.get(`/api/tables/${t.id}/schema`)).json();
  const scan: number = schema.columns.find((c: { name: string }) => c.name === "Scan").id;

  // The cell's editor uploads a file into the row and puts it in the cell.
  const cell = gridCell(a.page, "Invoice 7", scan);
  await cell.click();
  const pop = a.page.locator(".relation-popover");
  await expect(pop).toContainText("No files yet");
  const chooser = a.page.waitForEvent("filechooser");
  await pop.locator("[data-upload]").click();
  await (await chooser).setFiles({ name: "scan.png", mimeType: "image/png", buffer: PNG });
  const chip = cell.locator(".chip--file");
  await expect(chip).toContainText("scan.png");
  await expect(chip.locator("img.chip__thumb")).toHaveCount(1);
  if (process.env.SHOTS) await a.page.screenshot({ path: `${process.env.SHOTS}/grid-file.png` });

  // The file belongs to the row: its page lists it, and the cell there offers it.
  const cells = await (await a.page.request.get(`/api/tables/${t.id}/rows/${row}`)).json();
  const file: string = cells.relations[scan][0].id;
  await a.page.goto(`/t/${t.id}/r/${row}`);
  await expect(a.page.locator("[data-attachments] .attach")).toHaveCount(1);
  const picker = a.page.locator("[data-file-col]");
  await expect(picker).toContainText("scan.png");
  await picker.locator(".relation-picker__value").click();
  await expect(a.page.locator(".relation-popover .relation-option.is-selected")).toContainText("scan.png");
  if (process.env.SHOTS) await a.page.screenshot({ path: `${process.env.SHOTS}/row-file.png` });
  // A file cell holds a list: the file is taken out with its chip, and "Done" saves.
  await a.page.locator(".relation-popover .chip--picked .chip__remove").click();
  await a.page.locator(".relation-popover [data-done]").click();
  await expect(picker).toContainText("Empty");
  // Clearing the cell keeps the attachment.
  await expect(a.page.locator("[data-attachments] .attach")).toHaveCount(1);

  // The file page leads back through the table.
  await a.page.goto(`/f/${file}/page`);
  await expect(a.page.locator(".breadcrumb")).toContainText("Invoices");
  await expect(a.page.locator(".page-actions")).toContainText("Attached to Invoice 7");
  if (process.env.SHOTS) await a.page.screenshot({ path: `${process.env.SHOTS}/file-page.png` });
  void headers;
  await closeAll(a.ctx);
});
