import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test, type Locator, type Page } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * G17's running block, Send to agent chip, Filter output and Find in output, against a real orbynd and a real PTY.
 * As in terminal-block-actions.spec.ts the shell's OSC 633/133 marks are printed by the spec (the headless shell has no
 * integration), so the service's real parser, store and output reads do the rest. On Windows the marks are written with
 * `[char]27` and `[char]7` in PowerShell, as terminal-block-actions.spec.ts does; a POSIX shell keeps the printf form.
 *
 * Covered, each on a fresh thread and its `main` terminal:
 * - a running block: after the start marks only, the service lists the block with `ended_at` null, the card shows the
 *   Running spinner and Stop, has no Send to agent, and reads its live text; when the end mark arrives the card shows
 *   `exit 0` and Send to agent appears.
 * - Send to agent: one click adds one terminal chip naming the command to the composer, says "Output added to your message"
 *   and sends no run.
 * - Filter output over a 12-line block: `4 of 12 lines`, only the matching lines are drawn (so a match above the six-line
 *   tail is kept), Show all restores the six-line tail.
 * - Find in output: every match is a `<mark>`, the count is `1 of 4`, Enter steps to `2 of 4`, Shift+Enter back, and a
 *   word that is not there says `No matches`.
 *
 * Not covered here: the hidden-value chip mark and Clear all blocks (it needs the person key), and no engine runs.
 */
test.describe.configure({ mode: "serial" });
const WINDOWS = process.platform === "win32";

let service: Service;
let projectId = "";
let threadId = "";

const TERMINAL = "main";
const terminalsPath = (id: string) => `/api/threads/${encodeURIComponent(id)}/terminals`;
interface KeptBlock { id: string; command: string | null; ended_at: string | null; exit_code: number | null }
const listBlocks = () => service.api<{ blocks: KeptBlock[] }>("GET", `${terminalsPath(threadId)}/${TERMINAL}/blocks`);

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ crewPreview: true }));
});
test.afterAll(async () => {
  await service?.stop();
});
test.beforeEach(({ page }) => page.setViewportSize({ width: 1400, height: 900 }));

async function openThread(page: Page, title: string) {
  threadId = (await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId, engine: "codex", title, model: null, worktree: null, skill_profile: null,
  })).id;
  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(page.getByRole("heading", { name: title, exact: true })).toBeVisible({ timeout: 30_000 });
  await page.getByRole("button", { name: "Terminal", exact: true }).click();
  const input = page.locator(".terminal-drawer-body .xterm-helper-textarea").first();
  await expect(input).toBeVisible();
  const line = page.locator(".terminal-drawer-body .xterm-rows > div").filter({ hasText: /^G17_SHELL_READY\s*$/ }).first();
  await expect(async () => {
    await input.focus();
    await page.keyboard.type("echo G17_SHELL_READY\n");
    await expect(line).toBeVisible({ timeout: 4000 });
  }).toPass({ timeout: 25_000 });
}

/** Types one line into the shell. */
async function type(page: Page, text: string) {
  await page.locator(".terminal-drawer-body .xterm-helper-textarea").first().focus();
  await page.keyboard.type(text);
}
/** The marks on one line: `start` defines the escapes on Windows, so `end` must follow it on the same line. */
const start = (command: string) => WINDOWS
  ? `$e=[char]27; $b=[char]7; [Console]::Write("$e]633;E;${command}$b$e]133;C$b")`
  : `printf '\\033]633;E;${command}\\a\\033]133;C\\a'`;
const end = (code: number) => WINDOWS
  ? `[Console]::Write("$e]133;D;${code}$b")`
  : `printf '\\033]133;D;${code}\\a'`;
/** Blocks the shell until the test creates `gate`, so a block stays running exactly as long as the test needs. */
const waitFor = (gate: string) => WINDOWS
  ? `while (-not (Test-Path '${gate}')) { Start-Sleep -Milliseconds 200 }`
  : `while [ ! -e '${gate}' ]; do sleep 0.2; done`;
const printRows = (rows: string[]) => WINDOWS ? `Write-Output ${rows.join(",")}` : `printf '%s\\n' ${rows.join(" ")}`;

async function card(page: Page, command: string): Promise<Locator> {
  await expect.poll(async () => (await listBlocks()).blocks.map((one) => one.command), { timeout: 20_000 }).toContain(command);
  const block = page.getByRole("group", { name: `Command ${command}`, exact: true });
  await expect(block).toBeVisible({ timeout: 30_000 });
  return block;
}

test("a running block shows its spinner and Stop, then finishes with its exit and Send to agent", async ({ page }) => {
  test.setTimeout(120_000);
  await openThread(page, "G17 running");
  const command = "G17_HOLD";
  const dir = mkdtempSync(join(tmpdir(), "g17-gate-"));
  const gate = join(dir, "release");
  try {
    await type(page, `${start(command)}; echo G17_RUNNING_OUT; ${waitFor(gate)}; ${end(0)}\n`);

    const block = await card(page, command);
    const listed = (await listBlocks()).blocks.find((one) => one.command === command);
    expect(listed?.ended_at).toBeNull();
    expect(listed?.exit_code).toBeNull();
    await expect(block.getByLabel("Running")).toBeAttached();
    await expect(block.getByRole("button", { name: "Stop", exact: true })).toBeVisible();
    await expect(block.getByRole("button", { name: "Send to agent", exact: true })).toHaveCount(0);
    await expect(block.locator(".cb-out")).toContainText("G17_RUNNING_OUT", { timeout: 20_000 });

    // The running-state checks are done: let the command finish.
    writeFileSync(gate, "");
    await expect(block.locator(".cb-meta")).toContainText("exit 0", { timeout: 40_000 });
    await expect(block.getByLabel("Running")).toHaveCount(0);
    await expect(block.getByRole("button", { name: "Send to agent", exact: true })).toBeVisible();
    expect((await listBlocks()).blocks.find((one) => one.command === command)?.exit_code).toBe(0);
  } finally {
    writeFileSync(gate, "");
    rmSync(dir, { recursive: true, force: true });
  }
});

const ROWS = Array.from({ length: 12 }, (_, index) => (index % 3 === 2 ? `needle${String(index + 1).padStart(2, "0")}` : `row${String(index + 1).padStart(2, "0")}`));

async function manyLines(page: Page, title: string, command: string): Promise<Locator> {
  await openThread(page, title);
  await type(page, `${start(command)}; ${printRows(ROWS)}; ${end(0)}\n`);
  const block = await card(page, command);
  await expect(block.locator(".cb-meta")).toContainText("exit 0", { timeout: 20_000 });
  return block;
}

test("Send to agent adds one terminal chip naming the command and sends no run", async ({ page }) => {
  test.setTimeout(120_000);
  const block = await manyLines(page, "G17 send chip", "echo G17_SEND_CHIP");
  const runs: string[] = [];
  page.on("request", (sent) => { if (sent.method() === "POST" && sent.url().endsWith("/runs")) runs.push(sent.url()); });
  await block.getByRole("button", { name: "Send to agent", exact: true }).click();
  const chips = page.getByRole("list", { name: "Context chips", exact: true }).locator("li[data-kind=terminal]");
  await expect(chips).toHaveCount(1, { timeout: 20_000 });
  await expect(chips).toContainText("echo G17_SEND_CHIP");
  await expect(page.getByText("Output added to your message")).toBeVisible();
  expect(runs).toEqual([]);
});

test("Filter output keeps the matching lines of the whole block and Show all restores the tail", async ({ page }) => {
  test.setTimeout(120_000);
  const block = await manyLines(page, "G17 filter", "echo G17_FILTER");
  await expect(block.locator(".cb-out")).not.toContainText("row01");
  await expect(block.getByText("Showing the last 6 of 12 lines")).toBeVisible();

  await block.getByRole("button", { name: "Filter output", exact: true }).click();
  const field = block.getByRole("textbox", { name: "Filter output" });
  await field.fill("NEEDLE");
  await expect(block.locator(".cb-count")).toHaveText("4 of 12 lines");
  const text = (await block.locator(".cb-out").innerText()).split("\n").filter((line) => line.trim() !== "");
  expect(text).toEqual(["needle03", "needle06", "needle09", "needle12"]);

  await block.getByRole("button", { name: "Show all", exact: true }).click();
  await expect(block.getByRole("textbox", { name: "Filter output" })).toHaveCount(0);
  await expect(block.getByText("Showing the last 6 of 12 lines")).toBeVisible();
});

test("Find in output marks every match, steps with Enter and Shift+Enter, and says No matches", async ({ page }) => {
  test.setTimeout(120_000);
  const block = await manyLines(page, "G17 find", "echo G17_FIND");
  await block.getByRole("button", { name: "Find in output", exact: true }).click();
  const field = block.getByRole("textbox", { name: "Find in output" });
  await field.fill("needle");
  await expect(block.locator(".cb-count")).toHaveText("1 of 4");
  await expect(block.locator("mark.cb-find")).toHaveCount(4);
  await expect(block.locator("mark.cb-find[data-current]")).toHaveCount(1);
  await field.press("Enter");
  await expect(block.locator(".cb-count")).toHaveText("2 of 4");
  await field.press("Shift+Enter");
  await expect(block.locator(".cb-count")).toHaveText("1 of 4");
  await field.fill("absent-word");
  await expect(block.locator(".cb-count")).toHaveText("No matches");
  await expect(block.locator("mark.cb-find")).toHaveCount(0);
});
