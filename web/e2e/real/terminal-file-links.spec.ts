import { expect, test, type Locator, type Page } from "@playwright/test";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { send, settled, startProject, threadIdOf, toggleTerminal, type Service } from "./service";

/** A workspace path in the terminal opens as a file preview, whatever the Chat setting says. */

let service: Service;
let projectId = "";

const fresh = async (page: Page, prompt = "[scene:usage] hello") => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, prompt);
  await expect(page).toHaveURL(/#\/threads\//);
};

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ scenes: true }));
});
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1400, height: 900 }));

/**
 * One line of terminal text for the file links to see. The terminal runs the platform's own shell
 * (host/terminal.rs `windows_shell`): Windows PowerShell has no printf, so its Write-Output takes a
 * single-quoted string; a POSIX shell keeps printf with a double-quoted path.
 */
function printLine(text: string): string {
  if (process.platform === "win32") return `Write-Output '${text.replace(/'/g, "''")}'\n`;
  return `printf '%s\\n' "${text.replace(/(["\\$`])/g, "\\$1")}"\n`;
}

/** Types until the shell answers, since a shell still starting can lose what is typed. */
async function run(page: Page, command: string, output: RegExp): Promise<Locator> {
  const input = page.locator(".terminal-drawer-body .xterm-helper-textarea").first();
  const line = page.locator(".terminal-drawer-body .xterm-rows > div").filter({ hasText: output }).first();
  await expect(async () => {
    await input.focus();
    await page.keyboard.type(command);
    await expect(line).toBeVisible({ timeout: 4000 });
  }).toPass({ timeout: 25_000 });
  return line;
}

async function clickLine(page: Page, line: Locator, offset: number) {
  const place = await line.boundingBox();
  if (!place) throw new Error("no line");
  const y = place.y + place.height / 2;
  await page.mouse.move(place.x + offset, y);
  await page.mouse.move(place.x + offset + 2, y);
  await expect(page.locator(".terminal-drawer-body .xterm-screen")).toHaveClass(/xterm-cursor-pointer/);
  await page.mouse.click(place.x + offset, y);
}

async function openTerminal(page: Page) {
  await toggleTerminal(page);
  await expect(page.locator(".terminal-drawer-body .xterm-helper-textarea").first()).toBeVisible();
}

test("an absolute file path in the terminal opens a preview tab from a wrapped row", async ({ page }) => {
  await page.setViewportSize({ width: 2200, height: 900 });
  // A file link is always in-app, even when addresses go to the system browser.
  await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ linkTarget: "external" })));
  await fresh(page);
  const id = threadIdOf(page);
  await settled(service, id);
  const thread = await service.api<{ cwd: string }>("GET", `/api/threads/${id}`);
  // Keep the link wider than the terminal pane even under a short temp root.
  const folder = join(thread.cwd, "terminal-wrap-".repeat(4));
  mkdirSync(folder);
  const file = join(folder, "terminal-preview.html");
  writeFileSync(file, "<!doctype html><title>Terminal preview</title><p>from the terminal</p>\n");
  await openTerminal(page);
  // The marker distinguishes actual output from the shell echo of the command.
  const output = `FILE: ${file}`;
  const line = await run(page, printLine(output), /^FILE: /);
  await expect.poll(() => line.evaluate((row, length) => {
    let text = "";
    for (let part: Element | null = row; part && text.length < length; part = part.nextElementSibling) {
      text += part.textContent ?? "";
    }
    return text.replace(/\u00a0/g, " ").trimEnd();
  }, output.length)).toBe(output);
  expect((await line.innerText()).length).toBeLessThan(output.length);
  await clickLine(page, line.locator("xpath=following-sibling::div[1]"), 4);
  await expect
    .poll(async () => (await service.api<{ url: string }[]>("GET", `/api/threads/${id}/previews`)).map((tab) => tab.url))
    .toContainEqual(expect.stringMatching(/^file:\/\/.*\/terminal-preview\.html$/));
  await expect(page.getByRole("combobox", { name: "Search or enter URL" })).toHaveValue(/terminal-preview\.html$/);
});

test("a relative file path in the terminal opens a preview tab", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ linkTarget: "external" })));
  await fresh(page);
  const id = threadIdOf(page);
  await settled(service, id);
  const thread = await service.api<{ cwd: string }>("GET", `/api/threads/${id}`);
  writeFileSync(join(thread.cwd, "index.html"), "<!doctype html><title>Relative preview</title><p>relative</p>\n");
  await openTerminal(page);
  const line = await run(page, printLine("./index.html"), /^\.\/index\.html/);
  await clickLine(page, line, 4);
  await expect
    .poll(async () => (await service.api<{ url: string }[]>("GET", `/api/threads/${id}/previews`)).map((tab) => tab.url))
    .toContainEqual(expect.stringMatching(/^file:\/\/.*\/index\.html$/));
  await expect(page.getByRole("combobox", { name: "Search or enter URL" })).toHaveValue(/\/index\.html$/);
});

test("a missing file path in the terminal says it could not open", async ({ page }) => {
  await fresh(page);
  const id = threadIdOf(page);
  await settled(service, id);
  await openTerminal(page);
  const line = await run(page, printLine("./missing.html"), /^\.\/missing\.html/);
  await clickLine(page, line, 4);
  await expect(page.getByText(/^Couldn't open it\./)).toBeVisible();
  expect(await service.api("GET", `/api/threads/${id}/previews`)).toEqual([]);
});
