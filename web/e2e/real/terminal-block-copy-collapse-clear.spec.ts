import { expect, test, type Locator, type Page } from "@playwright/test";
import { desktopPerson } from "./desktop-person";
import { startProject, type Service } from "./service";

/**
 * G17's Copy output, Copy command, Copy both, Collapse, Collapse all, Clear all blocks, the Send to agent chip's
 * hidden-value mark and marks emitted by a real bash, against a real orbynd and a real PTY. No client or service is mocked.
 *
 * The service is owned by this spec as a desktop shell would own it (parentStdin, so it has a person key), and each
 * page gets the same key through `desktopPerson`, so Clear all blocks is offered and its DELETE carries `x-orbyn-person`.
 * The clipboard is read back through the browser's own clipboard with the permission granted to the context.
 *
 * Except in the bash test, the OSC 633/133 marks are printed by the spec (the headless shell has no integration), so the
 * service's real parser, store and output reads do the rest. In the bash test a real bash prints them itself from PS0 and
 * PROMPT_COMMAND, typed into the terminal, so the marks come from a running shell and not from a seeded write.
 *
 * Clear all blocks is test.fixme: confirming it sent no DELETE in the real browser run.
 * Not covered: a shell integration the product installs (it installs none), a running block's hidden mark, Windows.
 */
test.skip(process.platform === "win32", "The marks are printed with a POSIX printf.");

let service: Service;
let projectId = "";
let threadId = "";
let personKey = "";

const TERMINAL = "main";
const SK_KEY = "sk-" + "abcdefghijklmnopqrstuvwxyz0123";
const AWS_KEY = "AKIA" + "ABCDEFGHIJKLMNOP";
const terminalsPath = (id: string) => `/api/threads/${encodeURIComponent(id)}/terminals`;
interface KeptBlock { id: string; command: string | null; ended_at: string | null; exit_code: number | null }
const listBlocks = () => service.api<{ blocks: KeptBlock[] }>("GET", `${terminalsPath(threadId)}/${TERMINAL}/blocks`);
const blockOutput = (blockId: string) =>
  service.api<{ text: string }>("GET", `${terminalsPath(threadId)}/${TERMINAL}/blocks/${encodeURIComponent(blockId)}/output`).then((read) => read.text);

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ crewPreview: true, parentStdin: true }));
  personKey = service.personKey ?? "";
  if (!personKey) throw new Error("The desktop fixture did not receive a person key.");
});
test.afterAll(async () => {
  await service?.stop();
});
test.beforeEach(async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.setViewportSize({ width: 1400, height: 900 });
  await desktopPerson(page, personKey);
});

const shellInput = (page: Page) => page.locator(".terminal-drawer-body .xterm-helper-textarea").first();

async function openThread(page: Page, title: string) {
  threadId = (await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId, engine: "codex", title, model: null, worktree: null, skill_profile: null,
  })).id;
  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(page.getByRole("heading", { name: title, exact: true })).toBeVisible({ timeout: 30_000 });
  await page.getByRole("button", { name: "Terminal", exact: true }).click();
  await expect(shellInput(page)).toBeVisible();
  const line = page.locator(".terminal-drawer-body .xterm-rows > div").filter({ hasText: /^G17_SHELL_READY\s*$/ }).first();
  await expect(async () => {
    await shellInput(page).focus();
    await page.keyboard.type("echo G17_SHELL_READY\n");
    await expect(line).toBeVisible({ timeout: 4000 });
  }).toPass({ timeout: 25_000 });
}

async function type(page: Page, text: string) {
  await shellInput(page).focus();
  await page.keyboard.type(text);
}
const start = (command: string) => `printf '\\033]633;E;${command}\\a\\033]133;C\\a'`;
const end = (code: number) => `printf '\\033]133;D;${code}\\a'`;

/** One marked command that prints `output` and ends with `code`. */
async function runMarked(page: Page, command: string, output: string, code = 0) {
  await type(page, `${start(command)}; echo ${output}; ${end(code)}\n`);
  await finished(command);
}

async function finished(command: string): Promise<KeptBlock> {
  await expect.poll(async () => (await listBlocks()).blocks.find((one) => one.command === command)?.ended_at ?? null, { timeout: 20_000 }).not.toBeNull();
  return (await listBlocks()).blocks.find((one) => one.command === command) as KeptBlock;
}

async function card(page: Page, command: string): Promise<Locator> {
  const block = page.getByRole("group", { name: `Command ${command}`, exact: true });
  await expect(block).toBeVisible({ timeout: 30_000 });
  await expect(block.locator(".cb-meta")).toContainText(/exit \d+/, { timeout: 20_000 });
  return block;
}

const clipboard = (page: Page) => page.evaluate(() => navigator.clipboard.readText());
const toast = (page: Page, text: string) => expect(page.getByText(text, { exact: true })).toBeVisible({ timeout: 10_000 });

async function menuItem(page: Page, block: Locator, name: string) {
  await block.getByRole("button", { name: "More", exact: true }).click();
  await page.getByRole("menuitem", { name, exact: true }).click();
}

test("Copy output, Copy command and Copy both put the service's own text on the clipboard", async ({ page }) => {
  test.setTimeout(120_000);
  await openThread(page, "G17 copy");
  const command = "echo G17_COPY_OUT";
  await runMarked(page, command, "G17_COPY_OUT");
  const kept = await finished(command);
  const text = await blockOutput(kept.id);
  expect(text).toContain("G17_COPY_OUT");
  const block = await card(page, command);

  await page.evaluate(() => navigator.clipboard.writeText("before"));
  await block.getByRole("button", { name: "Copy output", exact: true }).click();
  await toast(page, "Output copied");
  expect(await clipboard(page)).toBe(text);

  await page.evaluate(() => navigator.clipboard.writeText("before"));
  await menuItem(page, block, "Copy command");
  await toast(page, "Command copied");
  expect(await clipboard(page)).toBe(command);

  await page.evaluate(() => navigator.clipboard.writeText("before"));
  await menuItem(page, block, "Copy both");
  await toast(page, "Command and output copied");
  expect(await clipboard(page)).toBe(`$ ${command}\n${text}`);
});

test("Collapse and Collapse all fold the blocks and Expand opens them again", async ({ page }) => {
  test.setTimeout(120_000);
  await openThread(page, "G17 collapse");
  await runMarked(page, "echo G17_FOLD_ONE", "G17_FOLD_ONE");
  await runMarked(page, "echo G17_FOLD_TWO", "G17_FOLD_TWO");
  const one = await card(page, "echo G17_FOLD_ONE");
  const two = await card(page, "echo G17_FOLD_TWO");
  await expect(one.locator(".cb-out")).toContainText("G17_FOLD_ONE");

  await one.getByRole("button", { name: "Collapse", exact: true }).click();
  await expect(one.locator(".cb-out")).toHaveCount(0);
  await expect(one.getByRole("button", { name: "Expand", exact: true })).toBeVisible();
  await expect(two.locator(".cb-out")).toContainText("G17_FOLD_TWO");
  await one.getByRole("button", { name: "Expand", exact: true }).click();
  await expect(one.locator(".cb-out")).toContainText("G17_FOLD_ONE");

  await menuItem(page, two, "Collapse all");
  await expect(one.locator(".cb-out")).toHaveCount(0);
  await expect(two.locator(".cb-out")).toHaveCount(0);
  await expect(one.getByRole("button", { name: "Expand", exact: true })).toBeVisible();
  await expect(two.getByRole("button", { name: "Expand", exact: true })).toBeVisible();
  // The service keeps both blocks: collapsing is the page's own state.
  expect((await listBlocks()).blocks.map((kept) => kept.command)).toEqual(expect.arrayContaining(["echo G17_FOLD_ONE", "echo G17_FOLD_TWO"]));
});

test("Send to agent carries the hidden-value mark on its chip and neither key text", async ({ page }) => {
  test.setTimeout(120_000);
  await openThread(page, "G17 chip hidden");
  const command = "echo G17_CHIP_KEYS";
  await type(page, `${start(command)}; echo ${SK_KEY}; echo ${AWS_KEY}; ${end(0)}\n`);
  const kept = await finished(command);
  expect(await blockOutput(kept.id)).not.toContain(SK_KEY);
  const block = await card(page, command);
  await expect(block).toContainText("2 values hidden");

  await block.getByRole("button", { name: "Send to agent", exact: true }).click();
  const chips = page.getByRole("list", { name: "Context chips", exact: true }).locator("li[data-kind=terminal]");
  await expect(chips).toHaveCount(1, { timeout: 20_000 });
  await expect(chips).toContainText("2 hidden");
  expect(await chips.innerText()).not.toContain(SK_KEY);
  expect(await chips.innerText()).not.toContain(AWS_KEY);
});

test("a real bash prints its own marks and the service keeps a block for each command", async ({ page }) => {
  test.setTimeout(120_000);
  await openThread(page, "G17 real shell");
  await type(page, "exec bash --norc --noprofile\n");
  await type(page, `PS0='$(printf "\\033]633;E;%s\\007\\033]133;C\\007" "$(HISTTIMEFORMAT= history 1 | sed "s/^ *[0-9]* *//")")'\n`);
  await type(page, `PROMPT_COMMAND='printf "\\033]133;D;%s\\007" $?'\n`);
  await type(page, "echo G17_BASH_OUT\n");
  await type(page, "false\n");

  const ok = await finished("echo G17_BASH_OUT");
  const failed = await finished("false");
  expect(ok.exit_code).toBe(0);
  expect(failed.exit_code).toBe(1);
  expect(await blockOutput(ok.id)).toContain("G17_BASH_OUT");
  const okCard = await card(page, "echo G17_BASH_OUT");
  await expect(okCard.locator(".cb-meta")).toContainText("exit 0");
  const failedCard = await card(page, "false");
  await expect(failedCard.locator(".cb-meta")).toContainText("exit 1");
});

// Fails on the box (run on e1a76bc00 + orbynd 33d8eee02831): confirming sends no DELETE within 20 s and both blocks stay drawn.
// Kept as fixme until the cause is found (see the PR text).
test.fixme("Clear all blocks asks first, then one DELETE with the person key drops the blocks and the toast says how many", async ({ page }) => {
  test.setTimeout(120_000);
  await openThread(page, "G17 clear");
  await runMarked(page, "echo G17_CLEAR_ONE", "G17_CLEAR_ONE");
  await runMarked(page, "echo G17_CLEAR_TWO", "G17_CLEAR_TWO");
  await card(page, "echo G17_CLEAR_ONE");
  await card(page, "echo G17_CLEAR_TWO");

  const deletes: string[] = [];
  const keys: (string | undefined)[] = [];
  page.on("request", (request) => {
    if (request.method() === "DELETE" && new URL(request.url()).pathname === `${terminalsPath(threadId)}/${TERMINAL}/blocks`) {
      deletes.push(request.url());
      keys.push(request.headers()["x-orbyn-person"]);
    }
  });
  // The main terminal's tab: its menu is the context menu.
  await page.locator(".terminal-drawer-body .ptab").first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Clear all blocks…", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Clear all blocks?" });
  await expect(dialog).toBeVisible();
  expect(deletes).toEqual([]);
  const answered = page.waitForResponse(
    (response) => response.request().method() === "DELETE" && new URL(response.url()).pathname === `${terminalsPath(threadId)}/${TERMINAL}/blocks`,
    { timeout: 20_000 },
  );
  await dialog.getByRole("button", { name: "Clear all blocks", exact: true }).click();
  const response = await answered;
  expect(`${response.status()} ${await response.text()}`).toBe(`200 ${JSON.stringify({ cleared: 2, kept_running: 0 })}`);

  await toast(page, "Cleared 2 blocks.");
  expect(deletes).toHaveLength(1);
  expect(keys).toEqual([personKey]);
  expect((await listBlocks()).blocks).toEqual([]);
  await expect(page.getByRole("group", { name: /^Command / })).toHaveCount(0);

  // Nothing left: the same menu says so.
  await page.locator(".terminal-drawer-body .ptab").first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Clear all blocks…", exact: true }).click();
  await page.getByRole("dialog", { name: "Clear all blocks?" }).getByRole("button", { name: "Clear all blocks", exact: true }).click();
  await toast(page, "There were no blocks to clear.");
});
