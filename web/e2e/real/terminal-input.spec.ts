import { chmodSync, copyFileSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { FAKE_ENGINE, send, settled, startProject, threadIdOf, toggleTerminal, type Service } from "./service";

/**
 * G15 and G16: the smart terminal input (the editor under the terminal) in a real browser against the real service and a real shell.
 * Cases: Enter runs the line once; Ctrl+R lists it, a secret-looking line is masked and never kept; Tab completes a file name
 * from the real listing; a long paste is held until a second Enter; a multi-line command survives a reload while a secret on
 * any line is never kept; when the shell marks its commands (OSC 133 `D;<code>`, as terminal-command-chip.spec.ts prints
 * them), a row shows how the command ended with its mark and `· 1 failed`; Plain English Undo within 10 seconds cancels a
 * started run and removes a queued prompt, restoring the text to the line; an unreachable engine shows Try again and sends
 * only on retry once reachable; and a signed-out engine shows Sign in and copies the sign-in command.
 * Not reached: the native window, a real engine's proposal event, PowerShell and cmd, and an in-place service restart.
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

async function openCommandBar(page: Page) {
  await page.getByRole("button", { name: "Toggle command bar", exact: true }).click();
  await expect(field(page)).toBeVisible({ timeout: 30_000 });
}

async function openTerminal(page: Page) {
  await page.goto(`${service.page}#/new/${projectId}`);
  await page.getByRole("textbox", { name: /^Message/ }).fill("[scene:usage] terminal input");
  await expect(page.getByRole("button", { name: "Send", exact: true })).toBeEnabled();
  await send(page, "[scene:usage] terminal input");
  await expect(page).toHaveURL(/#\/threads\//);
  const id = threadIdOf(page);
  await settled(service, id);
  await toggleTerminal(page);
  await openCommandBar(page);
}

/** Enters a line until the shell answers, since a shell still starting can lose what is typed. */
async function runLine(page: Page, line: string, output: RegExp) {
  await expect(async () => {
    await field(page).fill(line);
    await field(page).press("Enter");
    await expect(rows(page).filter({ hasText: output }).first()).toBeVisible({ timeout: 4000 });
  }).toPass({ timeout: 25_000 });
}

/** Every command the browser kept on this device, from the store's table of terminals. */
const storedCommands = (page: Page) =>
  page.evaluate((key) => {
    const raw = window.localStorage.getItem(key);
    if (raw === null) return [];
    const data = JSON.parse(raw) as { h?: Record<string, { command: string }[]> };
    const table = data.h ?? {};
    return Object.values(table).flatMap((list) => list.map((entry) => entry.command));
  }, STORE);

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
  await openCommandBar(page);
  expect(await page.evaluate((key) => window.localStorage.getItem(key) ?? "", STORE)).toContain("echo $((40+2))");
});

test("a multi-line command is kept across a reload, and a secret anywhere in a command is never kept", async ({ page }) => {
  test.setTimeout(120_000);
  await openTerminal(page);

  // A command over more than one line runs as one entry and is kept with its line breaks.
  const kept = "echo KEPT_ONE\necho KEPT_TWO";
  // The shell prints its prompt before the second command's output, using "$ " or "# " depending on the user.
  await runLine(page, kept, /^([$#] )?KEPT_TWO\s*$/);
  await expect(rows(page).filter({ hasText: /^KEPT_ONE\s*$/ })).toBeVisible();
  expect(await storedCommands(page)).toContain(kept);

  // A secret-looking line anywhere in a command drops the whole entry, while the shell still runs it.
  const secret = "echo SECRET_RAN\nexport ORBYN_TOKEN=sk-live-0123456789abcdef";
  await runLine(page, secret, /^([$#] )?SECRET_RAN\s*$/);
  expect(await storedCommands(page)).not.toContain(secret);
  expect(await storedCommands(page)).not.toContain("sk-live-0123456789abcdef");

  // The kept command is one row with a visible separator; the dropped command has no row at all.
  await field(page).focus();
  await page.keyboard.press("Control+r");
  const search = page.getByRole("dialog", { name: "Search history" });
  await expect(search).toBeVisible();
  await expect(search.getByRole("option", { name: /echo KEPT_ONE ⏎ echo KEPT_TWO/ })).toBeVisible();
  await expect(search.getByText("SECRET_RAN", { exact: false })).toHaveCount(0);
  await page.keyboard.press("Escape");

  // Service has stop() but no restart, and startService always takes a fresh data dir and Vite port, so a reload is the restart this harness reaches.
  await page.reload();
  await openCommandBar(page);
  const afterReloadCommands = await storedCommands(page);
  expect(afterReloadCommands).toContain(kept);
  expect(afterReloadCommands).not.toContain(secret);
  await field(page).focus();
  await page.keyboard.press("Control+r");
  const afterReload = page.getByRole("dialog", { name: "Search history" });
  await expect(afterReload).toBeVisible();
  await expect(afterReload.getByRole("option", { name: /echo KEPT_ONE ⏎ echo KEPT_TWO/ })).toBeVisible();
  await expect(afterReload.getByText("SECRET_RAN", { exact: false })).toHaveCount(0);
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
  const ok = search.getByRole("option").filter({ hasText: "okcmd" }).filter({ has: page.locator(".term-input-ok") });
  const bad = search.getByRole("option").filter({ hasText: "badcmd" }).filter({ has: page.locator(".term-input-bad") });
  await expect(ok).toHaveCount(1, { timeout: 15_000 });
  await expect(bad).toHaveCount(1);
  await expect(ok.getByLabel("Succeeded")).toBeVisible();
  await expect(ok.locator(".term-input-when")).not.toContainText("failed");
  await expect(bad.getByLabel("Failed")).toBeVisible();
  await expect(bad.locator(".term-input-when")).toHaveText(/ · 1 failed$/);
});

/** Writes a Codex stand-in that reports `Not logged in` on `login status` and delegates everything else to `FAKE_ENGINE`. */
function writeSignedOutCodex(dir: string): string {
  const script = join(dir, "codex-signed-out.mjs");
  writeFileSync(
    script,
    `import { spawnSync } from "node:child_process";
const args = process.argv.slice(2);
if (args[0] === "login" && args[1] === "status") {
  console.log("Not logged in");
  process.exit(1);
}
const result = spawnSync(${JSON.stringify(FAKE_ENGINE)}, args, { stdio: "inherit" });
process.exit(result.status ?? 1);
`,
  );
  if (process.platform === "win32") {
    const cmd = join(dir, "codex.cmd");
    writeFileSync(cmd, `@echo off\r\n"${process.execPath}" "${script}" %*\r\n`);
    return cmd;
  }
  const wrapper = join(dir, "codex");
  writeFileSync(wrapper, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`);
  chmodSync(wrapper, 0o755);
  return wrapper;
}

test("Plain English Undo within 10 seconds stops a started run and removes a queued prompt, restoring the input line", async ({ page }) => {
  test.setTimeout(120_000);
  const { service: hangService, projectId: hangProjectId } = await startProject({
    fakeEngines: true,
    env: { ORBYN_FAKE_HANG_ALL: "1" },
  });
  try {
    const title = "G16 Undo";
    const thread = await hangService.api<{ id: string }>("POST", "/api/threads", {
      project_id: hangProjectId,
      engine: "claude",
      title,
      model: null,
      worktree: null,
      skill_profile: null,
    });
    await page.goto(`${hangService.page}#/threads/${thread.id}`);
    await toggleTerminal(page);
    await openCommandBar(page);

    const firstPrompt = "why does the build fail?";
    await field(page).fill(firstPrompt);
    await expect(page.locator(".term-input-chip")).toHaveText("Prompt to Claude Code");
    await expect(page.locator(".term-input-note")).toContainText("Reads like a question. Enter sends it as a prompt to Claude Code");

    const runStarted = page.waitForResponse(
      (response) => response.request().method() === "POST" && new URL(response.url()).pathname === `/api/threads/${thread.id}/runs`,
    );
    await field(page).press("Enter");
    const runResponse = await runStarted;
    expect(runResponse.ok()).toBe(true);
    expect(runResponse.request().postDataJSON()).toEqual({ prompt: firstPrompt, purpose: "terminal_proposal" });
    await expect(field(page)).toHaveValue("");

    const undoBar = page.locator(".term-input-undo");
    await expect(undoBar).toContainText("Sent to Claude Code as a prompt. Undo stops the run that started.");
    const cancelled = page.waitForResponse(
      (response) => response.request().method() === "POST" && /^\/api\/runs\/[^/]+\/cancel$/.test(new URL(response.url()).pathname),
    );
    await undoBar.getByRole("button", { name: "Undo", exact: true }).click();
    expect((await cancelled).ok()).toBe(true);
    const stopped = page.locator(".toasts .toast").filter({ hasText: "Stopped the run that started. Your text is back in the line." });
    await expect(stopped).toBeVisible();
    await expect(field(page)).toHaveValue(firstPrompt);
    await expect(field(page)).toBeFocused();
    await expect(undoBar).toHaveCount(0);
    // Hovering the toast pauses dismissal and can obscure the next ten-second Undo offer.
    await stopped.getByRole("button", { name: /Dismiss/ }).click();
    await expect(stopped).toHaveCount(0);
    await settled(hangService, thread.id);

    // A prompt sent while another run is active is queued, and Undo withdraws it from the queue.
    await field(page).fill("");
    await send(page, "keep busy", { id: thread.id, title });
    await expect(page.getByRole("button", { name: "Stop", exact: true })).toBeVisible({ timeout: 15_000 });

    const queuedPrompt = "why did the test fail?";
    await field(page).fill(queuedPrompt);
    const queued = page.waitForResponse(
      (response) => response.request().method() === "POST" && new URL(response.url()).pathname === `/api/threads/${thread.id}/queue`,
    );
    await field(page).press("Enter");
    expect((await queued).ok()).toBe(true);
    await expect(undoBar).toContainText("Queued behind the current run. Undo takes it out of the queue.");
    await expect
      .poll(async () => (await hangService.api<{ prompt: string }[]>("GET", `/api/threads/${thread.id}/queue`)).map((item) => item.prompt))
      .toEqual([queuedPrompt]);

    const removed = page.waitForResponse(
      (response) => response.request().method() === "DELETE" && new URL(response.url()).pathname.startsWith("/api/queue/"),
    );
    await undoBar.getByRole("button", { name: "Undo", exact: true }).click();
    expect((await removed).ok()).toBe(true);
    await expect(page.locator(".toasts .toast").filter({ hasText: "Took it out of the queue. Your text is back in the line." })).toBeVisible();
    await expect(field(page)).toHaveValue(queuedPrompt);
    await expect(field(page)).toBeFocused();
    await expect(undoBar).toHaveCount(0);
    expect(await hangService.api<unknown[]>("GET", `/api/threads/${thread.id}/queue`)).toEqual([]);

    await expect(rows(page).filter({ hasText: firstPrompt })).toHaveCount(0);
    await expect(rows(page).filter({ hasText: queuedPrompt })).toHaveCount(0);
    const terminals = await hangService.api<{ id: string }[]>("GET", `/api/threads/${thread.id}/terminals`);
    if (terminals.some((entry) => entry.id === "main")) {
      const scrollback = await hangService.api<{ text: string }>("GET", `/api/threads/${thread.id}/terminals/main/scrollback`);
      expect(scrollback.text).not.toContain(firstPrompt);
      expect(scrollback.text).not.toContain(queuedPrompt);
    }

    await page.getByRole("button", { name: "Stop", exact: true }).click();
    await settled(hangService, thread.id);
  } finally {
    await hangService.stop();
  }
});

test("an unreachable engine shows Try again and sends only on retry once reachable, and a signed-out engine shows Sign in", async ({ page, context }) => {
  test.setTimeout(120_000);
  const scratch = mkdtempSync(join(tmpdir(), "orbyn-g16-edge-"));
  const claudePath = join(scratch, process.platform === "win32" ? "claude.exe" : "claude");
  const codexPath = writeSignedOutCodex(scratch);
  const { service: edgeService, projectId: edgeProjectId } = await startProject({
    env: { ORBYN_CLAUDE_BIN: claudePath, ORBYN_CODEX_BIN: codexPath },
  });
  try {
    // Offline / unreachable engine: claude binary is missing initially, so Enter is blocked and Try again checks once.
    const claudeThread = await edgeService.api<{ id: string }>("POST", "/api/threads", {
      project_id: edgeProjectId,
      engine: "claude",
      title: "G16 Unreachable",
      model: null,
      worktree: null,
      skill_profile: null,
    });
    await page.goto(`${edgeService.page}#/threads/${claudeThread.id}`);
    await toggleTerminal(page);
    await openCommandBar(page);

    const offlinePrompt = "why does the login test fail?";
    await field(page).fill(offlinePrompt);
    const note = page.locator(".term-input-note");
    await expect(page.locator(".term-input-chip")).toHaveText("Not sent");
    await expect(note).toContainText("Claude Code can't be reached, so this was not sent. It is not run in the shell either.");
    const tryAgain = note.getByRole("button", { name: "Try again", exact: true });
    await expect(tryAgain).toBeVisible();

    await field(page).press("Enter");
    await expect(field(page)).toHaveValue(offlinePrompt);
    expect((await edgeService.api<{ active_run: unknown }>("GET", `/api/threads/${claudeThread.id}`)).active_run).toBeNull();

    const stillDown = page.waitForResponse(
      (response) => response.request().method() === "POST" && new URL(response.url()).pathname === "/api/engines/refresh",
    );
    await tryAgain.click();
    expect((await stillDown).status()).toBe(200);
    await expect(page.locator(".toasts .toast").filter({ hasText: "Claude Code still can't be reached." })).toBeVisible();
    await expect(field(page)).toHaveValue(offlinePrompt);
    expect((await edgeService.api<{ active_run: unknown }>("GET", `/api/threads/${claudeThread.id}`)).active_run).toBeNull();

    // Once the engine binary exists, Try again refreshes engines and sends the waiting prompt.
    if (process.platform === "win32") copyFileSync(FAKE_ENGINE, claudePath);
    else symlinkSync(FAKE_ENGINE, claudePath);

    const refreshed = page.waitForResponse(
      (response) => response.request().method() === "POST" && new URL(response.url()).pathname === "/api/engines/refresh",
    );
    const sentRun = page.waitForResponse(
      (response) => response.request().method() === "POST" && new URL(response.url()).pathname === `/api/threads/${claudeThread.id}/runs`,
    );
    await tryAgain.click();
    expect((await refreshed).status()).toBe(200);
    const runResponse = await sentRun;
    expect(runResponse.ok()).toBe(true);
    expect(runResponse.request().postDataJSON()).toEqual({ prompt: offlinePrompt, purpose: "terminal_proposal" });
    await expect(field(page)).toHaveValue("");
    await expect(page.locator(".term-input-undo")).toContainText("Sent to Claude Code as a prompt.");
    await settled(edgeService, claudeThread.id);

    // Signed-out engine: codex reports Not logged in, blocks Enter, and Sign in copies `codex login`.
    await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: new URL(edgeService.page).origin });
    const codexThread = await edgeService.api<{ id: string }>("POST", "/api/threads", {
      project_id: edgeProjectId,
      engine: "codex",
      title: "G16 Signed out",
      model: null,
      worktree: null,
      skill_profile: null,
    });
    await page.goto(`${edgeService.page}#/threads/${codexThread.id}`);
    await toggleTerminal(page);
    await openCommandBar(page);

    await page.evaluate(() => navigator.clipboard.writeText("before"));
    await field(page).fill(offlinePrompt);
    await expect(page.locator(".term-input-chip")).toHaveText("Not sent");
    await expect(note).toContainText("Codex is not signed in, so this was not sent. It is not run in the shell either.");
    const signIn = note.getByRole("button", { name: "Sign in", exact: true });
    await expect(signIn).toBeVisible();

    await field(page).press("Enter");
    await expect(field(page)).toHaveValue(offlinePrompt);
    expect((await edgeService.api<{ active_run: unknown }>("GET", `/api/threads/${codexThread.id}`)).active_run).toBeNull();

    await signIn.click();
    await expect(page.locator(".toasts .toast").filter({ hasText: "Copied the Codex sign-in command. Run it in a terminal." })).toBeVisible();
    await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe("codex login");
    await expect(field(page)).toHaveValue(offlinePrompt);
    expect((await edgeService.api<{ active_run: unknown }>("GET", `/api/threads/${codexThread.id}`)).active_run).toBeNull();
  } finally {
    await edgeService.stop();
    rmSync(scratch, { recursive: true, force: true });
  }
});
