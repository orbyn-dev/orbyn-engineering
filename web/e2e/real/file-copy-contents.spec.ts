import { expect, test } from "@playwright/test";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { startProject, type Service } from "./service";

/**
 * Copy contents in the file viewer's panel bar, through the real service and Chromium's real clipboard: the text that
 * reaches the clipboard is the file's text as the service reads it, with the platform clipboard's own line ending, not
 * what the viewer happens to render.
 */

/**
 * The text the clipboard holds for a file of these contents. The Windows clipboard's text format separates lines with
 * CRLF, so Chromium writes the file's LF line breaks as CRLF and reads them back that way; every other platform hands
 * back the file's own text. Every other character is the file's, so the copy still proves it is the file's contents.
 */
const clipboardText = (contents: string) => (process.platform === "win32" ? contents.replace(/\n/g, "\r\n") : contents);

let service: Service;
let projectId: string;
test.beforeAll(async () => { ({ service, projectId } = await startProject({ fakeEngines: true })); });
test.afterAll(async () => { await service?.stop(); });

test("Copy contents puts the file's complete text on the clipboard and says so", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: new URL(service.page).origin });
  // Markdown opens as its rendered preview, so the clipboard text differs from anything visible: *only* the bytes match.
  const contents = "# Copy me\n\n- first *item*\n- second <b>item</b>\n\n```ts\nconst answer = 42;\n```\nlast line without a break";
  writeFileSync(join(service.repo, "copy-source.md"), contents);
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId, engine: "codex", model: null, title: "Copy contents", worktree: null, skill_profile: null,
  });
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+p");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("combobox", { name: "Search" }).fill("copy-source.md");
  await palette.getByRole("button", { name: /copy-source\.md/ }).first().click();

  const viewer = page.locator(".files-viewer");
  const copy = viewer.getByRole("button", { name: "Copy contents" });
  await expect(copy).toBeEnabled();
  // The controls the row already had sit beside it.
  await expect(viewer.getByRole("link", { name: "Save file" })).toBeVisible();
  await expect(viewer.getByRole("radio", { name: "Source" })).toBeVisible();

  await page.evaluate(() => navigator.clipboard.writeText("stale clipboard"));
  await copy.click();
  await expect(page.getByText("Contents copied")).toBeVisible();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(clipboardText(contents));

  // A file changed on disk and reopened copies its new text, never a cached older one.
  const changed = "# Copy me\n\nchanged on disk\n";
  writeFileSync(join(service.repo, "copy-source.md"), changed);
  await page.reload();
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+p");
  await palette.getByRole("combobox", { name: "Search" }).fill("copy-source.md");
  await palette.getByRole("button", { name: /copy-source\.md/ }).first().click();
  await expect(copy).toBeEnabled();
  await copy.click();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(clipboardText(changed));
});

async function openFile(page: import("@playwright/test").Page, name: string) {
  await page.keyboard.press("ControlOrMeta+p");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("combobox", { name: "Search" }).fill(name);
  await palette.getByRole("button", { name: new RegExp(name.replace(".", "\\.")) }).first().click();
}

test("Save file raises the Download started toast, and a file too big to read in full is not opened, so there is nothing to copy", async ({ page, context }) => {
  test.setTimeout(90_000);
  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: new URL(service.page).origin });
  writeFileSync(join(service.repo, "save-me.md"), "# Save me\n");
  // Over the service's 4 MiB read limit, so the service answers it truncated.
  writeFileSync(join(service.repo, "too-big.txt"), "x".repeat(5 * 1024 * 1024));
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId, engine: "codex", model: null, title: "Save and big", worktree: null, skill_profile: null,
  });
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();

  await openFile(page, "save-me.md");
  const viewer = page.locator(".files-viewer");
  const download = page.waitForEvent("download");
  await viewer.getByRole("link", { name: "Save file" }).click();
  expect((await download).suggestedFilename()).toBe("save-me.md");
  await expect(page.getByText("Download started")).toBeVisible();

  await openFile(page, "too-big.txt");
  // editor-large: over the cap nothing is read and the editor's own frame draws no panel bar, so neither Copy contents nor
  // Save file is offered until the person asks for the whole file.
  const big = page.locator(".files-viewer");
  await expect(big.getByText("Not opened · 5 MiB.")).toBeVisible({ timeout: 30_000 });
  await expect(big.getByRole("button", { name: "Open anyway" })).toBeVisible();
  await expect(big.getByRole("button", { name: "Copy contents" })).toHaveCount(0);
  await expect(big.getByRole("link", { name: "Save file" })).toHaveCount(0);
});
