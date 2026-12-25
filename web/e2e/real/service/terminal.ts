import { expect, type Locator, type Page } from "@playwright/test";
import { send, settled, toggleTerminal, type Service } from "../service";

const WINDOWS = process.platform === "win32";
const TERMINAL_DEFAULT = "main";

export interface KeptBlock {
  id: string;
  command: string | null;
  ended_at: string | null;
  exit_code?: number | null;
  hidden_count?: number;
}

export const terminalsPath = (threadId: string) => `/api/threads/${encodeURIComponent(threadId)}/terminals`;

export const listTerminalBlocks = (service: Service, threadId: string, terminal = TERMINAL_DEFAULT) =>
  service.api<{ blocks: KeptBlock[] }>("GET", `${terminalsPath(threadId)}/${terminal}/blocks`);

export const terminalBlockOutput = (
  service: Service,
  threadId: string,
  blockId: string,
  terminal = TERMINAL_DEFAULT,
) =>
  service
    .api<{ text: string }>(
      "GET",
      `${terminalsPath(threadId)}/${terminal}/blocks/${encodeURIComponent(blockId)}/output`,
    )
    .then((read) => read.text);

export const createCodexThread = (service: Service, projectId: string, title: string) =>
  service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title,
    model: null,
    worktree: null,
    skill_profile: null,
  });

export const shellInput = (page: Page) => page.locator(".terminal-drawer-body .xterm-helper-textarea").first();

/** Opens the thread's terminal drawer and waits for its shell's own input. */
export async function openTerminalDrawer(page: Page) {
  await toggleTerminal(page);
  await expect(shellInput(page)).toBeVisible();
}

/** Types until the shell answers, since a shell still starting can lose what is typed. */
export async function runInTerminal(page: Page, command: string, output: RegExp): Promise<Locator> {
  const input = shellInput(page);
  const line = page.locator(".terminal-drawer-body .xterm-rows > div").filter({ hasText: output }).first();
  await expect(async () => {
    await input.focus();
    await page.keyboard.type(command);
    await expect(line).toBeVisible({ timeout: 4000 });
  }).toPass({ timeout: 25_000 });
  return line;
}

/** Waits until the shell echoes the readiness sentinel so subsequent typed commands are not dropped. */
export async function readyTerminalShell(page: Page) {
  await runInTerminal(page, "echo G17_SHELL_READY\n", /^G17_SHELL_READY\s*$/);
}

/** Creates a Codex thread, navigates to it, opens its terminal drawer, and waits until the shell is ready. */
export async function openTerminalThread(service: Service, projectId: string, page: Page, title: string): Promise<string> {
  const { id } = await createCodexThread(service, projectId, title);
  await page.goto(`${service.page}#/threads/${id}`);
  await expect(page.getByRole("heading", { name: title, exact: true })).toBeVisible({ timeout: 30_000 });
  await openTerminalDrawer(page);
  await readyTerminalShell(page);
  return id;
}

/** Double-clicking a word is xterm's own selection gesture. */
export async function selectTerminalWord(page: Page, line: Locator) {
  const place = await line.boundingBox();
  if (!place) throw new Error("no line");
  await page.mouse.dblclick(place.x + 6, place.y + place.height / 2);
}

/** OSC 633 `E` + OSC 133 `C` start mark for a shell command (POSIX printf or Windows PowerShell). */
export const oscStartMark = (command: string) =>
  WINDOWS
    ? `$e=[char]27; $b=[char]7; [Console]::Write("$e]633;E;${command}$b$e]133;C$b")`
    : `printf '\\033]633;E;${command}\\a\\033]133;C\\a'`;

/** OSC 133 `D;<code>` end mark for a shell command (expects `oscStartMark` on the same PowerShell line on Windows). */
export const oscEndMark = (code: number) =>
  WINDOWS ? `[Console]::Write("$e]133;D;${code}$b")` : `printf '\\033]133;D;${code}\\a'`;

export const markedShellLine = (command: string, output: string, code: number): string =>
  WINDOWS
    ? `${oscStartMark(command)}; Write-Output "${output}"; ${oscEndMark(code)}\n`
    : `${oscStartMark(command)}; echo ${output}; ${oscEndMark(code)}\n`;

const escapeRegExp = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** Prints the marks a shell integration would, once the shell is known to be reading. */
export async function runMarkedCommand(page: Page, command: string, output: string, code: number) {
  await readyTerminalShell(page);
  const line = page
    .locator(".terminal-drawer-body .xterm-rows > div")
    .filter({ hasText: new RegExp(`^${escapeRegExp(output.split(" ")[0] ?? output)}`) })
    .first();
  await shellInput(page).focus();
  await page.keyboard.type(markedShellLine(command, output, code));
  await expect(line).toBeVisible({ timeout: 10_000 });
}

/** Moves the window to a thread by its hash, as the app's own routes are read. */
export async function goToHash(page: Page, hash: string) {
  await page.evaluate((next) => {
    location.hash = next;
  }, hash);
}

/** The items the service says are waiting in a thread now. */
export async function openAttentionItems(service: Service, threadId: string): Promise<Array<Record<string, unknown>>> {
  return (await service.api<{ items: Array<Record<string, unknown>> }>("GET", `/api/threads/${threadId}/terminal-attention`)).items;
}

/** Gives the thread a session, opens the engine console on it, and types `lines` into it. */
export async function waitingConsole(service: Service, page: Page, threadId: string, lines: readonly string[]) {
  const { title } = await service.api<{ title: string }>("GET", `/api/threads/${threadId}`);
  await goToHash(page, `#/threads/${threadId}`);
  await expect(page.getByRole("textbox", { name: `Message ${title}`, exact: true })).toBeVisible({ timeout: 30_000 });
  await send(page, "hello", { id: threadId, title });
  await settled(service, threadId);
  await expect(page.getByRole("button", { name: "Thread menu", exact: true })).toBeVisible({ timeout: 30_000 });
  const drawer = page.locator(".terminal-drawer-body");
  if (!(await drawer.isVisible())) await toggleTerminal(page);
  await page.getByRole("button", { name: "Open engine console", exact: true }).click();
  await expect(page.getByRole("tab", { name: "Claude console" })).toHaveAttribute("aria-selected", "true");
  await expect(drawer.locator(".xterm-rows > div").filter({ hasText: "fake console on" }).first()).toBeVisible({ timeout: 20_000 });
  await drawer.locator(".xterm-helper-textarea").first().focus();
  for (const line of lines) {
    await page.keyboard.type(`${line}\n`);
    await expect(drawer.locator(".xterm-rows > div").filter({ hasText: `console heard ${line}` }).first()).toBeVisible();
  }
}
