import { expect, test, type Locator, type Page } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * G17's hidden-value mark on terminal command blocks, against a real orbynd and a real PTY.
 * The fixture shell prints the OSC 633/133 marks an integrated shell would (as in
 * terminal-block-actions.spec.ts); a marked command prints fake keys, and the service's real
 * redactor hides them before storing the block and counts them in `hidden_count`. The fake keys
 * are assembled at runtime, so this file carries no complete secret literal.
 *
 * Covered, serially, on one real thread and its one `main` terminal:
 * - one `sk-` key: the service keeps hidden_count 1 and its output read has no key text; the
 *   finished expanded card draws exactly "1 value hidden" and the card holds no key text.
 * - two keys: hidden_count 2 and "2 values hidden"; collapsing the block leaves a header mark
 *   with aria-label "2 values hidden" and visible text "2 hidden".
 * - plain output: no hidden mark in the card and no hidden_count field on the service's block.
 *
 * Not covered here, honestly:
 * - No engine runs. This spec never sends a message, starts a crew or starts a run.
 * - No composer chip case: Send to agent is never clicked, so the terminal chip's "2 hidden"
 *   mark, its full aria-label and its hover sentence are only covered by
 *   CommandBlocks.hidden.test.tsx (jsdom).
 * - No running-block mark or live count update: every block below has already ended before its
 *   mark is read. Only the api_key and aws_access_key formats are exercised, not every rule and
 *   not the Settings › Secrets switches.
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
  await page.getByRole("button", { name: "Terminal", exact: true }).click();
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
  await card.getByRole("button", { name: "Collapse", exact: true }).click();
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
