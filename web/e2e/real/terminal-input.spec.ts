import { expect, test, type Page } from "@playwright/test";
import { send, settled, startProject, threadIdOf, type Service } from "./service";

/**
 * G15: the smart terminal input (the editor under the terminal) in a real browser against the real service and a real shell.
 * Cases: Enter runs the line once; Ctrl+R lists it, a secret-looking line is masked and never kept; Tab completes a file name
 * from the real listing; a long paste is held until a second Enter; saved history survives a reload; and, when the shell marks
 * its commands (OSC 133 `D;<code>`, as terminal-command-chip.spec.ts prints them), a row shows how the command ended.
 * Not reached: the native window, a real engine's proposal event, PowerShell and cmd.
 */

let service: Service;
let projectId = "";

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ scenes: true }));
});
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1400, height: 900 }));

const STORE = "orbyn.terminal.history.v1";
const field = (page: Page) => page.getByPlaceholder("Type a command, or ask a question");
const rows = (page: Page) => page.locator(".terminal-drawer-body .xterm-rows > div");

async function openTerminal(page: Page) {
  await page.goto(`${service.page}#/new/${projectId}`);
  await page.getByRole("textbox", { name: /^Message/ }).fill("[scene:usage] terminal input");
  await expect(page.getByRole("button", { name: "Send", exact: true })).toBeEnabled();
  await send(page, "[scene:usage] terminal input");
  await expect(page).toHaveURL(/#\/threads\//);
  const id = threadIdOf(page);
  await settled(service, id);
  await page.getByRole("button", { name: "Terminal", exact: true }).click();
  await expect(field(page)).toBeVisible({ timeout: 30_000 });
}

/** Enters a line until the shell answers, since a shell still starting can lose what is typed. */
async function runLine(page: Page, line: string, output: RegExp) {
  await expect(async () => {
    await field(page).fill(line);
    await field(page).press("Enter");
    await expect(rows(page).filter({ hasText: output }).first()).toBeVisible({ timeout: 4000 });
  }).toPass({ timeout: 25_000 });
}

test("the editor runs a line once, remembers it, masks a secret, completes a file and holds a long paste", async ({ page }) => {
  test.setTimeout(150_000);
  await openTerminal(page);

  // Enter writes the line to the shell once: the sum is printed once, though the line itself is echoed.
  await runLine(page, "echo $((40+2))", /^42\s*$/);
  await expect(rows(page).filter({ hasText: /^42\s*$/ })).toHaveCount(1);

  // A secret-looking line is sent but never kept.
  await field(page).fill("export ORBYN_TOKEN=sk-live-0123456789abcdef");
  await field(page).press("Enter");

  // Ctrl+R lists the saved line and not the secret.
  await field(page).focus();
  await page.keyboard.press("Control+r");
  const search = page.getByRole("dialog", { name: "Search history" });
  await expect(search).toBeVisible();
  await expect(search.getByRole("option", { name: /echo \$\(\(40\+2\)\)/ })).toBeVisible();
  await expect(search.getByText("sk-live-0123456789abcdef")).toHaveCount(0);
  await page.keyboard.press("Escape");
  expect(await page.evaluate((key) => window.localStorage.getItem(key) ?? "", STORE)).not.toContain("sk-live");

  // Tab completes a file name from the worktree's real listing.
  await field(page).fill("cat READ");
  await field(page).press("Tab");
  await expect(field(page)).toHaveValue(/^cat README\.md/);
  await field(page).fill("");

  // A long paste is held, and runs on a second Enter.
  const long = Array.from({ length: 8 }, (_, i) => `echo HELD_${i}`).join("\n");
  await field(page).evaluate((el, text) => {
    const data = new DataTransfer();
    data.setData("text/plain", text);
    el.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
  }, long);
  await expect(page.getByRole("button", { name: "Remove the pasted text" })).toBeVisible();
  await expect(rows(page).filter({ hasText: /HELD_7\s*$/ })).toHaveCount(0);
  // The first Enter shows all of it; the second runs it.
  await field(page).press("Enter");
  await expect(page.getByText("Press Enter again to run all of it.")).toBeVisible();
  await expect(rows(page).filter({ hasText: /HELD_7\s*$/ })).toHaveCount(0);
  await field(page).press("Enter");
  await expect(rows(page).filter({ hasText: /HELD_7\s*$/ }).first()).toBeVisible({ timeout: 15_000 });

  // The saved line survives a reload.
  await page.reload();
  await expect(field(page)).toBeVisible({ timeout: 30_000 });
  expect(await page.evaluate((key) => window.localStorage.getItem(key) ?? "", STORE)).toContain("echo $((40+2))");
});

test("a row shows how a command ended when the shell marks it", async ({ page }) => {
  test.setTimeout(120_000);
  await openTerminal(page);
  // The editor settles a row by the command the shell's mark names, so each function marks itself with its own name.
  const define = (name: string, code: number) =>
    `${name}() { printf '\\033]633;E;${name}\\a\\033]133;C\\a'; echo ENDED_${name}; printf '\\033]133;D;${code}\\a'; }`;
  for (const line of [define("okcmd", 0), define("badcmd", 3)]) {
    await field(page).fill(line);
    await field(page).press("Enter");
  }
  await runLine(page, "okcmd", /^ENDED_okcmd\s*$/);
  await runLine(page, "badcmd", /^ENDED_badcmd\s*$/);
  await field(page).focus();
  await page.keyboard.press("Control+r");
  const search = page.getByRole("dialog", { name: "Search history" });
  await expect(search.getByRole("option", { name: /okcmd/ }).getByLabel("Succeeded")).toBeVisible({ timeout: 15_000 });
  await expect(search.getByRole("option", { name: /badcmd/ }).getByLabel("Failed")).toBeVisible();
});
