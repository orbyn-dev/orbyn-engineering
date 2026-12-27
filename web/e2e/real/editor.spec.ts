import { expect, test, type Page } from "@playwright/test";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { desktopPerson } from "./desktop-person";
import { startProject, type Service } from "./service";

let service: Service;
let projectId: string;
test.beforeAll(async () => { ({ service, projectId } = await startProject({ fakeEngines: true, parentStdin: true })); });
test.afterAll(async () => { await service?.stop(); });

/** A file of the thread's own checkout, opened from the command palette into the editor, through the real write route. */
async function openInEditor(page: Page, name: string, text: string, shown = text) {
  writeFileSync(join(service.repo, name), text);
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId, engine: "codex", model: null, title: "Editor", worktree: null, skill_profile: null,
  });
  await desktopPerson(page, service.personKey ?? "");
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+p");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("combobox", { name: "Search" }).fill(name);
  await palette.getByRole("option", { name: new RegExp(name.replace(".", "\\.")) }).first().click();
  await page.getByRole("button", { name: "Edit in Code", exact: true }).click();
  const workspace = page.getByRole("region", { name: "Code workspace" });
  const code = workspace.getByRole("textbox", { name, exact: true });
  const lines = code.locator(".cm-line");
  const save = workspace.getByRole("button", { name: "Save file", exact: true });
  const unsaved = workspace.getByRole("button", { name: `Close ${name}, unsaved changes` });
  const clean = async () => {
    await expect(unsaved).toHaveCount(0);
    await expect(save).toBeDisabled();
  };
  await expect(lines).toHaveText(shown.split("\n"));
  await clean();
  await code.focus();
  return { workspace, lines, save, unsaved, clean };
}

test("an edit is saved to the file on disk, and nothing is written before Save", async ({ page }) => {
  const { unsaved, clean } = await openInEditor(page, "edit-me.ts", "export const a = 1\n");
  await page.keyboard.press("ControlOrMeta+End");
  await page.keyboard.insertText("export const b = 2\n");
  await expect(unsaved).toBeVisible();
  expect(readFileSync(join(service.repo, "edit-me.ts"), "utf8")).toBe("export const a = 1\n");
  await page.keyboard.press("ControlOrMeta+s");
  await clean();
  expect(readFileSync(join(service.repo, "edit-me.ts"), "utf8")).toBe("export const a = 1\nexport const b = 2\n");
});

async function compareChanges(page: Page, name: string) {
  const { workspace, lines, save, unsaved, clean } = await openInEditor(page, name, "one\n");
  await page.keyboard.press("ControlOrMeta+Home");
  await page.keyboard.type("mine ");
  await expect(unsaved).toBeVisible();
  const file = join(service.repo, name);
  writeFileSync(file, "theirs\n");
  await save.click();
  const banner = workspace.getByRole("alert").filter({ hasText: `${name} changed on disk` });
  await expect(lines).toHaveText(["mine one", ""]);
  await banner.getByRole("button", { name: "Compare files" }).click();
  const dialog = page.getByRole("dialog", { name: `Compare ${name}` });
  await expect(dialog).toBeVisible();
  expect(readFileSync(file, "utf8")).toBe("theirs\n");
  return { dialog, file, lines, clean };
}

test("Save my version overwrites an external change only after confirmation", async ({ page }) => {
  const { dialog, file, lines, clean } = await compareChanges(page, "conflict.ts");
  await dialog.getByRole("button", { name: "Save my version" }).click();
  await expect(dialog).toBeHidden();
  await clean();
  await expect(lines).toHaveText(["mine one", ""]);
  expect(readFileSync(file, "utf8")).toBe("mine one\n");
});

test("Use disk version reloads the external change and drops the unsaved draft", async ({ page }) => {
  const { dialog, file, lines, clean } = await compareChanges(page, "reload.ts");
  await dialog.getByRole("button", { name: "Use disk version" }).click();
  await expect(dialog).toBeHidden();
  await expect(lines).toHaveText(["theirs", ""]);
  await clean();
  expect(readFileSync(file, "utf8")).toBe("theirs\n");
});

test("a CRLF file stays CRLF on disk after an edit, and opens without an unsaved mark", async ({ page }) => {
  const { workspace, unsaved, clean } = await openInEditor(page, "windows.ts", "one\r\ntwo\r\n", "one\ntwo\n");
  const status = workspace.locator(".code-status");
  await expect(status).toContainText("UTF-8");
  await expect(status).toContainText("CRLF");
  await page.keyboard.press("ControlOrMeta+Home");
  await page.keyboard.type("x");
  await expect(unsaved).toBeVisible();
  await page.keyboard.press("ControlOrMeta+s");
  await clean();
  expect(readFileSync(join(service.repo, "windows.ts"), "utf8")).toBe("xone\r\ntwo\r\n");
});
