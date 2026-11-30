import { expect, test, type Locator, type Page } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * Parity row G17's command block actions against a real orbynd and real PTYs:
 * "Run again in a new tab" on a finished block, and "Start a crew with this brief"
 * on a failed block. No client or service is mocked; every block, read, terminal and
 * crew refusal below comes from the real service.
 *
 * The service installs no shell integration and the fixture shell emits none, so each
 * terminal prints the OSC 633/133 marks an integrated shell would. The service's own
 * parser turns those into the block the web then reads and acts on.
 *
 * The service starts with no engine (startProject's default, with both engine programs
 * pointed at files that do not exist). That is the real refusal a fresh project meets
 * from `POST /api/crew/tasks`: `background_lead_engine` answers `engine_unavailable`
 * because no engine is ready. A project with no profile is not refused (No profile is
 * a supported choice), so the no-engine refusal is the one reachable here.
 */

let service: Service;
let projectId = "";

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ crewPreview: true }));
});
test.afterAll(async () => {
  await service?.stop();
});
test.beforeEach(({ page }) => page.setViewportSize({ width: 1400, height: 900 }));

/** The fixed sentence `background_lead_engine` gives when no engine can run a crew. */
const NO_ENGINE = "No engine is ready to run a background crew. Install one or sign in.";

interface CreatedTerminal {
  id: string;
  group: string;
  title: string;
  alive: boolean;
}

interface KeptBlock {
  id: string;
  command: string | null;
  ended_at: string | null;
  exit_code: number | null;
}

interface StartBody {
  project: string;
  goal: string;
  brief: string;
  evidence?: { kind: string; thread: string; terminal: string; block: string };
}

const terminalsPath = (threadId: string) => `/api/threads/${encodeURIComponent(threadId)}/terminals`;

const scrollback = (service: Service, threadId: string, terminalId: string) =>
  service.api<{ text: string }>("GET", `${terminalsPath(threadId)}/${encodeURIComponent(terminalId)}/scrollback`).then((read) => read.text);

const listBlocks = (service: Service, threadId: string, terminalId = "main") =>
  service.api<{ blocks: KeptBlock[] }>("GET", `${terminalsPath(threadId)}/${encodeURIComponent(terminalId)}/blocks`);

const blockOutput = (service: Service, threadId: string, terminalId: string, blockId: string) =>
  service.api<{ text: string }>(
    "GET",
    `${terminalsPath(threadId)}/${encodeURIComponent(terminalId)}/blocks/${encodeURIComponent(blockId)}/output`,
  ).then((read) => read.text);

/** Opens the thread's terminal drawer and waits for its shell's own input. */
async function openTerminal(page: Page) {
  await page.getByRole("button", { name: "Terminal", exact: true }).click();
  await expect(page.locator(".terminal-drawer-body .xterm-helper-textarea").first()).toBeVisible();
}

/**
 * Opens a second terminal from the drawer's "New terminal" button. The drawer draws command blocks for the terminals the service
 * lists as tabs; a fresh thread's implicit first terminal is not listed until a terminal is opened here (found on the box, 1 Dec).
 */
async function openSecondTerminal(page: Page, threadId: string): Promise<CreatedTerminal> {
  const created = page.waitForResponse(
    (response) => response.request().method() === "POST" && new URL(response.url()).pathname === terminalsPath(threadId),
    { timeout: 20_000 },
  );
  await page.getByRole("button", { name: "New terminal", exact: true }).click();
  const made = (await (await created).json()) as CreatedTerminal;
  await expect(page.locator(`.terminal-tabs .ptab[data-group="${made.group}"]`)).toHaveAttribute("data-selected", "true");
  await expect(page.locator(".terminal-drawer-body .xterm-helper-textarea").first()).toBeVisible();
  return made;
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
  const line = page.locator(".terminal-drawer-body .xterm-rows > div").filter({ hasText: new RegExp(`^${escaped(output)}\\s*$`) }).first();
  await input.focus();
  await page.keyboard.type(markedLine(command, output, code));
  await expect(line).toBeVisible({ timeout: 10_000 });
}

/** The block the web draws, once the service's list has reached it and the card is finished. */
async function blockCard(page: Page, command: string, threadId: string, terminalId: string): Promise<Locator> {
  if (threadId) {
    // The service's own list first, so a failure says whether the marks reached it or only the web is missing the card.
    await expect.poll(async () => (await listBlocks(service, threadId, terminalId)).blocks.map((one) => one.command), { timeout: 20_000 }).toContain(command);
  }
  const block = page.getByRole("group", { name: `Command ${command}`, exact: true });
  await expect(block).toBeVisible({ timeout: 30_000 });
  return block;
}

const sendThread = (title: string) =>
  service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title,
    model: null,
    worktree: null,
    skill_profile: null,
  });

test("Run again in a new tab opens one terminal, selects and focuses it, and types the command without Enter", async ({ page }) => {
  test.setTimeout(90_000);
  const thread = await sendThread("Run again in a new tab");
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await expect(page.getByRole("heading", { name: "Run again in a new tab", exact: true })).toBeVisible({ timeout: 30_000 });
  await openTerminal(page);
  const first = await openSecondTerminal(page, thread.id);

  const command = "echo RERUN_G17_TEXT";
  const output = "RERUN_G17_TEXT";
  await runMarked(page, command, output, 0);
  const block = await blockCard(page, command, thread.id, first.id);
  const runAgain = block.getByRole("button", { name: "Run again in a new tab", exact: true });
  await expect(runAgain).toBeEnabled();

  const posts: string[] = [];
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (request.method() === "POST" && path === terminalsPath(thread.id)) posts.push(request.url());
  });
  const answered = page.waitForResponse(
    (response) => response.request().method() === "POST" && new URL(response.url()).pathname === terminalsPath(thread.id),
    { timeout: 20_000 },
  );
  await runAgain.click();
  const response = await answered;
  expect(response.status()).toBe(201);
  const made = (await response.json()) as CreatedTerminal;
  expect(made.alive).toBe(true);

  // The new tab is the selected one, and its shell has the keyboard.
  const tab = page.locator(`.terminal-tabs .ptab[data-group="${made.group}"]`);
  await expect(tab).toHaveAttribute("data-selected", "true");
  await expect(tab.getByRole("tab")).toHaveAttribute("aria-selected", "true");
  await expect(page.locator(".terminal-splits .xterm-helper-textarea").first()).toBeFocused();

  // The service's scrollback shows the line typed into the new shell, and shows no Enter after it:
  // there is no command/newline in the raw output, and the command's own output never ran.
  await expect.poll(() => scrollback(service, thread.id, made.id), { timeout: 20_000 }).toContain(command);
  const text = await scrollback(service, thread.id, made.id);
  expect(text).not.toContain(`${command}\r\n`);
  expect(text).not.toContain(`${command}\n`);
  expect(text.split(/\r?\n/).map((line) => line.trim())).not.toContain(output);

  expect(posts).toHaveLength(1);
});

test("Start a crew sends the failed block's ids and never its output, and shows the service's no-engine refusal", async ({ page }) => {
  test.setTimeout(90_000);
  const thread = await sendThread("Crew brief block");
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await expect(page.getByRole("heading", { name: "Crew brief block", exact: true })).toBeVisible({ timeout: 30_000 });
  await openTerminal(page);
  const first = await openSecondTerminal(page, thread.id);

  const command = "false";
  const marker = "CREW_G17_OUTPUT_MARKER";
  await runMarked(page, command, marker, 1);
  const block = await blockCard(page, command, thread.id, first.id);
  // With no crews row for the project, the real crews read settles on this label.
  const start = block.getByRole("button", { name: "Start a crew with this brief", exact: true });
  await expect(start).toBeVisible({ timeout: 20_000 });

  const kept = (await listBlocks(service, thread.id, first.id)).blocks.find((one) => one.command === command);
  if (!kept) throw new Error("the service did not keep the marked terminal block");
  expect(kept.exit_code).toBe(1);
  expect(kept.ended_at).not.toBeNull();
  // The block really holds the marker; the request body below must not.
  const keptOutput = await blockOutput(service, thread.id, first.id, kept.id);
  expect(keptOutput).toContain(marker);

  await start.click();
  const dialog = page.getByRole("dialog", { name: "Start a crew" });
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText(/Terminal output .*false.*exit 1/);
  await expect(dialog.getByRole("button", { name: "Start crew", exact: true })).toBeEnabled();

  const posts: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname === "/api/crew/tasks") posts.push(request.url());
  });
  const sent = page.waitForRequest(
    (request) => request.method() === "POST" && new URL(request.url()).pathname === "/api/crew/tasks",
    { timeout: 20_000 },
  );
  const replied = page.waitForResponse(
    (response) => response.request().method() === "POST" && new URL(response.url()).pathname === "/api/crew/tasks",
    { timeout: 20_000 },
  );
  await dialog.getByRole("button", { name: "Start crew", exact: true }).click();

  const body = (await sent).postDataJSON() as StartBody;
  expect(body.project).toBe(projectId);
  expect(body.evidence).toEqual({ kind: "terminal_block", thread: thread.id, terminal: first.id, block: kept.id });
  expect(JSON.stringify(body)).not.toContain(marker);

  const response = await replied;
  expect(response.status()).toBe(502);
  const refusal = (await response.json()) as { code: string; message: string };
  expect(refusal.code).toBe("engine_unavailable");
  expect(refusal.message).toBe(NO_ENGINE);
  await expect(dialog.getByRole("alert")).toHaveText(NO_ENGINE);
  expect(posts).toHaveLength(1);
});
