import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test, type Locator, type Page } from "@playwright/test";
import { startProject, toggleTerminal, type Service } from "./service";

/**
 * G17's hidden-value mark on terminal command blocks and composer chips, against a real orbynd
 * and a real PTY. The fixture shell prints the OSC 633/133 marks an integrated shell would (as
 * in terminal-block-actions.spec.ts); a marked command prints fake keys, and the service's real
 * redactor hides them before storing the block and counts them in `hidden_count`. The fake keys
 * are assembled at runtime, so this file carries no complete secret literal.
 *
 * Covered, serially, on one real thread and its one `main` terminal:
 * - one `sk-` key: the service keeps hidden_count 1 and its output read has no key text; the
 *   finished expanded card draws exactly "1 value hidden" and the card holds no key text.
 * - two keys: hidden_count 2 and "2 values hidden"; collapsing the block leaves a header mark
 *   with aria-label "2 values hidden" and visible text "2 hidden".
 * - plain output: no hidden mark in the card and no hidden_count field on the service's block.
 * - Send to agent chip (`redact-chip`): clicking Send to agent on a two-key block adds a
 *   terminal chip with "2 hidden", aria-label "2 values hidden", and the hover sentence, and
 *   neither the chip text/label nor the composer input contains the raw key text.
 * - running block: while `ended_at` is still null, the running card header `.cb-hidden-meta`
 *   shows "1 hidden" with aria-label "1 value hidden" and no key text, then settles to
 *   "1 value hidden" under the output once the command finishes.
 *
 * Not covered here, honestly:
 * - No engine runs. This spec never sends a message, starts a crew or starts a run.
 * - Live in-place count growth (1 -> 2) while a block stays running is only covered by
 *   CommandBlocks.hidden.test.tsx (jsdom). Only the api_key and aws_access_key formats are
 *   exercised, not every rule and not the Settings › Secrets switches.
 */

test.describe.configure({ mode: "serial" });

let service: Service;
let projectId = "";
let threadId = "";

/** The one terminal these serial tests share: the thread's own main shell. */
const TERMINAL = "main";
/** Built here, not as literals a secret scanner would flag. */
const SK_KEY = "sk-" + "abcdefghijklmnopqrstuvwxyz0123";
const AWS_KEY = "AKIA" + "ABCDEFGHIJKLMNOP";

interface KeptBlock {
  id: string;
  command: string | null;
  ended_at: string | null;
  hidden_count?: number;
}

const terminalsPath = (threadId: string) => `/api/threads/${encodeURIComponent(threadId)}/terminals`;

const listBlocks = (service: Service, threadId: string) =>
  service.api<{ blocks: KeptBlock[] }>("GET", `${terminalsPath(threadId)}/${TERMINAL}/blocks`);

const blockOutput = (service: Service, threadId: string, blockId: string) =>
  service.api<{ text: string }>(
    "GET",
    `${terminalsPath(threadId)}/${TERMINAL}/blocks/${encodeURIComponent(blockId)}/output`,
  ).then((read) => read.text);

const sendThread = (title: string) =>
  service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title,
    model: null,
    worktree: null,
    skill_profile: null,
  });

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ crewPreview: true }));
});
test.afterAll(async () => {
  await service?.stop();
});
test.beforeEach(({ page }) => page.setViewportSize({ width: 1400, height: 900 }));

/** Opens the thread's terminal drawer and waits for its shell's own input. */
async function openTerminal(page: Page) {
  await toggleTerminal(page);
  await expect(page.locator(".terminal-drawer-body .xterm-helper-textarea").first()).toBeVisible();
}

/** Types until the shell answers, since a shell still starting can lose what is typed. */
async function readyShell(page: Page) {
  const input = page.locator(".terminal-drawer-body .xterm-helper-textarea").first();
  const line = page.locator(".terminal-drawer-body .xterm-rows > div").filter({ hasText: /^G17_SHELL_READY\s*$/ }).first();
  await expect(async () => {
    await input.focus();
    await page.keyboard.type("echo G17_SHELL_READY\n");
    await expect(line).toBeVisible({ timeout: 4000 });
  }).toPass({ timeout: 25_000 });
}

const WINDOWS = process.platform === "win32";

const startMark = (command: string) => WINDOWS
  ? `$e=[char]27; $b=[char]7; [Console]::Write("$e]633;E;${command}$b$e]133;C$b")`
  : `printf '\\033]633;E;${command}\\a\\033]133;C\\a'`;

const endMark = (code: number) => WINDOWS
  ? `[Console]::Write("$e]133;D;${code}$b")`
  : `printf '\\033]133;D;${code}\\a'`;

/** Blocks the shell until the test writes `gate` or removes `dir`, so a running block stops cleanly. */
const waitForGate = (gate: string, dir: string) => WINDOWS
  ? `while ((Test-Path '${dir}') -and -not (Test-Path '${gate}')) { Start-Sleep -Milliseconds 200 }`
  : `while [ ! -e '${gate}' ] && [ -d '${dir}' ]; do sleep 0.2; done`;

/**
 * The one line an integrated shell prints around a command: OSC 633 `E` names the command,
 * OSC 133 `C` starts its output, and OSC 133 `D;<code>` ends it. On Windows both shells write
 * ESC and BEL as `[char]27` and `[char]7`; a POSIX shell keeps the printf form.
 */
function markedLine(command: string, output: string, code: number): string {
  if (process.platform === "win32") {
    return `$e=[char]27; $b=[char]7; [Console]::Write("$e]633;E;${command}$b$e]133;C$b"); Write-Output "${output}"; [Console]::Write("$e]133;D;${code}$b")\n`;
  }
  return `printf '\\033]633;E;${command}\\a\\033]133;C\\a'; echo ${output}; printf '\\033]133;D;${code}\\a'\n`;
}

const escaped = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** Prints the marks a shell integration would, once the shell is known to be reading. */
async function runMarked(page: Page, command: string, output: string, code: number) {
  await readyShell(page);
  const input = page.locator(".terminal-drawer-body .xterm-helper-textarea").first();
  const line = page.locator(".terminal-drawer-body .xterm-rows > div").filter({ hasText: new RegExp(`^${escaped(output.split(" ")[0] ?? output)}`) }).first();
  await input.focus();
  await page.keyboard.type(markedLine(command, output, code));
  await expect(line).toBeVisible({ timeout: 10_000 });
}

/** The finished block and its kept text, polled through both of the service's own reads. */
async function finishedBlock(command: string): Promise<{ block: KeptBlock; text: string }> {
  await expect.poll(async () => {
    const block = (await listBlocks(service, threadId)).blocks.find((one) => one.command === command);
    if (block === undefined || block.ended_at === null) return null;
    return blockOutput(service, threadId, block.id);
  }, { timeout: 20_000 }).not.toBeNull();
  const block = (await listBlocks(service, threadId)).blocks.find((one) => one.command === command);
  if (block === undefined || block.ended_at === null) throw new Error(`the service did not finish the ${command} block`);
  return { block, text: await blockOutput(service, threadId, block.id) };
}

/** The block the web draws, once the service's list has reached it. */
async function blockCard(page: Page, command: string): Promise<Locator> {
  await expect.poll(async () => (await listBlocks(service, threadId)).blocks.map((one) => one.command), { timeout: 20_000 }).toContain(command);
  const block = page.getByRole("group", { name: `Command ${command}`, exact: true });
  await expect(block).toBeVisible({ timeout: 30_000 });
  return block;
}

/** A fresh thread, so each test gets a shell of its own. */
async function openThread(page: Page, title: string) {
  threadId = (await sendThread(title)).id;
  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(page.getByRole("heading", { name: title, exact: true })).toBeVisible({ timeout: 30_000 });
  await openTerminal(page);
}

test("one key: hidden_count 1, no key text, and the expanded card says 1 value hidden", async ({ page }) => {
  test.setTimeout(90_000);
  await openThread(page, "G17 hidden one");
  const command = "echo G17_HIDDEN_ONE";
  const output = `G17_ONE ${SK_KEY}`;
  await runMarked(page, command, output, 0);

  const { block, text } = await finishedBlock(command);
  expect(block.hidden_count).toBe(1);
  expect(text).toContain("G17_ONE");
  expect(text).not.toContain(SK_KEY);

  const card = await blockCard(page, command);
  await expect(card.locator(".cb-hidden")).toHaveText("1 value hidden", { timeout: 20_000 });
  await expect(card.locator(".cb-out")).toContainText("G17_ONE");
  await expect(card).not.toContainText(SK_KEY);
});

test("two keys: hidden_count 2, then the collapsed header says 2 hidden", async ({ page }) => {
  test.setTimeout(90_000);
  await openThread(page, "G17 hidden two");
  const command = "echo G17_HIDDEN_TWO";
  const output = `G17_TWO ${SK_KEY} ${AWS_KEY}`;
  await runMarked(page, command, output, 0);

  const { block, text } = await finishedBlock(command);
  expect(block.hidden_count).toBe(2);
  expect(text).not.toContain(SK_KEY);
  expect(text).not.toContain(AWS_KEY);

  const card = await blockCard(page, command);
  await expect(card.locator(".cb-hidden")).toHaveText("2 values hidden", { timeout: 20_000 });
  // The side panel keeps Collapse in More at narrow widths.
  await card.getByRole("button", { name: "More", exact: true }).click();
  await page.getByRole("menuitem", { name: "Collapse", exact: true }).click();
  await expect(card.locator(".cb-hidden")).toHaveCount(0);
  const mark = card.locator(".cb-hidden-meta");
  await expect(mark).toHaveAttribute("aria-label", "2 values hidden");
  await expect(mark).toHaveText("2 hidden");
});

test("plain output: no count on the service block and no mark in the card", async ({ page }) => {
  test.setTimeout(90_000);
  await openThread(page, "G17 hidden plain");
  const command = "echo G17_PLAIN_THREE";
  const output = "G17_PLAIN_OUTPUT";
  await runMarked(page, command, output, 0);

  const { block, text } = await finishedBlock(command);
  expect(text).toContain(output);
  expect(block.hidden_count).toBeUndefined();
  expect(Object.hasOwn(block, "hidden_count")).toBe(false);

  const card = await blockCard(page, command);
  await expect(card.locator(".cb-hidden")).toHaveCount(0);
  await expect(card.locator(".cb-hidden-meta")).toHaveCount(0);
  await expect(card.getByText(/\d+ values? hidden/)).toHaveCount(0);
});

test("Send to agent chip shows 2 hidden with full aria-label and hover sentence and no raw key text", async ({ page }) => {
  test.setTimeout(90_000);
  const title = "G17 hidden chip";
  await openThread(page, title);
  const command = "echo G17_CHIP_TWO";
  const output = `G17_CHIP ${SK_KEY} ${AWS_KEY}`;
  await runMarked(page, command, output, 0);

  const { block, text } = await finishedBlock(command);
  expect(block.hidden_count).toBe(2);
  expect(text).not.toContain(SK_KEY);
  expect(text).not.toContain(AWS_KEY);

  const card = await blockCard(page, command);
  await expect(card.locator(".cb-hidden")).toHaveText("2 values hidden", { timeout: 20_000 });
  await card.getByRole("button", { name: "Send to agent", exact: true }).click();

  const chip = page.getByRole("list", { name: "Context chips", exact: true }).locator("li[data-kind=terminal]");
  await expect(chip).toHaveCount(1, { timeout: 20_000 });
  await expect(chip).toContainText(command);

  const mark = chip.locator(".context-chip-hidden");
  await expect(mark).toHaveText("2 hidden");
  await expect(mark).toHaveAttribute("aria-label", "2 values hidden");
  await expect(mark).toHaveAttribute(
    "title",
    "They were hidden as dots in the block, so the agent reads the same dots.",
  );

  const chipText = await chip.innerText();
  const labelTitle = (await chip.locator("span").first().getAttribute("title")) ?? "";
  expect(chipText).not.toContain(SK_KEY);
  expect(chipText).not.toContain(AWS_KEY);
  expect(labelTitle).not.toContain(SK_KEY);
  expect(labelTitle).not.toContain(AWS_KEY);

  const composer = page.getByRole("textbox", { name: `Message ${title}`, exact: true });
  await expect(composer).toBeVisible();
  const draft = await composer.inputValue();
  expect(draft).not.toContain(SK_KEY);
  expect(draft).not.toContain(AWS_KEY);
});

test("running block shows 1 hidden in its header while ended_at is null and settles when finished", async ({ page }) => {
  test.setTimeout(120_000);
  await openThread(page, "G17 hidden running");
  await readyShell(page);
  const command = "G17_RUNNING_HIDDEN";
  const dir = mkdtempSync(join(tmpdir(), "g17-hidden-gate-"));
  const gate = join(dir, "release");
  const emit = WINDOWS ? `Write-Output "G17_RUNNING_ONE ${SK_KEY}"` : `echo G17_RUNNING_ONE ${SK_KEY}`;
  try {
    const input = page.locator(".terminal-drawer-body .xterm-helper-textarea").first();
    await input.focus();
    await page.keyboard.type(`${startMark(command)}; ${emit}; ${waitForGate(gate, dir)}; ${endMark(0)}\n`);

    await expect.poll(async () => {
      const kept = (await listBlocks(service, threadId)).blocks.find((one) => one.command === command);
      return kept ? { ended_at: kept.ended_at, hidden_count: kept.hidden_count } : null;
    }, { timeout: 20_000 }).toEqual({ ended_at: null, hidden_count: 1 });

    const runningBlock = (await listBlocks(service, threadId)).blocks.find((one) => one.command === command);
    if (!runningBlock) throw new Error(`missing running block for ${command}`);
    const liveText = await blockOutput(service, threadId, runningBlock.id);
    expect(liveText).toContain("G17_RUNNING_ONE");
    expect(liveText).not.toContain(SK_KEY);

    const card = await blockCard(page, command);
    await expect(card).toHaveAttribute("data-running", "true");
    await expect(card.getByLabel("Running")).toBeAttached();
    const mark = card.locator(".cb-hidden-meta");
    await expect(mark).toHaveText("1 hidden", { timeout: 20_000 });
    await expect(mark).toHaveAttribute("aria-label", "1 value hidden");
    await expect(card.locator(".cb-hidden")).toHaveCount(0);
    await expect(card.locator(".cb-out")).toContainText("G17_RUNNING_ONE", { timeout: 20_000 });
    await expect(card).not.toContainText(SK_KEY);

    const stillRunning = (await listBlocks(service, threadId)).blocks.find((one) => one.command === command);
    expect(stillRunning?.ended_at).toBeNull();

    writeFileSync(gate, "");
    await expect(card.locator(".cb-meta")).toContainText("exit 0", { timeout: 40_000 });
    await expect(card).not.toHaveAttribute("data-running", "true");
    await expect(card.locator(".cb-hidden-meta")).toHaveCount(0);
    await expect(card.locator(".cb-hidden")).toHaveText("1 value hidden", { timeout: 20_000 });
    await expect(card).not.toContainText(SK_KEY);
  } finally {
    try {
      writeFileSync(gate, "");
    } catch {
      // Directory already gone or gate unwritable during cleanup.
    }
    rmSync(dir, { recursive: true, force: true });
  }
});
