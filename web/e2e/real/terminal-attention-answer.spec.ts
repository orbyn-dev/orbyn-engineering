import { expect, test, type Page } from "@playwright/test";
import { send, settled, startProject, toggleTerminal, type Service } from "./service";

/**
 * Answering a CLI agent's question from the thread's own attention item (docs/cli-agent-attention.md, "Answer"), against a real
 * orbynd. The engine console runs the fake engine binary (`orbyn-fake-engine`), which echoes each typed line as `console heard <line>`,
 * so an answer that reaches the pty shows up as that echo. This observes the wiring (the page's `POST /api/threads/{id}/terminals/{terminal}/answer`,
 * the service's write to the pty, the item clearing as input), not a real Claude Code or Codex prompt.
 *
 * Covered: Yes on a (y/N) prompt sends one `yes_no` answer and the console hears `y`; Answer here on a plain question sends the typed
 * text as typed and the console hears it, and the service keeps it nowhere on the thread; a second answer to the same item is refused with the
 * service's sentence. Not covered: the secret kind (no echo mode on the fake console), a refusal for control characters or length
 * (checked in the page before it sends; jsdom owns it), a real engine's prompt.
 */

/** The items the service says are waiting in a thread now. */
async function openItems(service: Service, threadId: string): Promise<Array<Record<string, unknown>>> {
  return (await service.api<{ items: Array<Record<string, unknown>> }>("GET", `/api/threads/${threadId}/terminal-attention`)).items;
}

/**
 * Gives the thread a session, opens the engine console on it and types `lines` into it. The fake console echoes each line as
 * `console heard <line>`, which is the last line the service's detector reads. The app is already loaded and moves by hash, as the
 * app's own routes do: a fresh document would start a new attention store and forget the items the other threads announced.
 *
 * The hash is only a request. The window keeps the thread it was showing, or says "Loading thread", until the route renders, and
 * typing into whichever composer is mounted then would give the session to the thread before it. So the composer's field is read
 * by the name it carries for its own thread (`Message <title>`, ComposerField), which waits for this thread's composer to be
 * mounted, and the send types into that field and waits for this thread's own write.
 */
async function waitingConsole(service: Service, page: Page, threadId: string, lines: readonly string[]) {
  const { title } = await service.api<{ title: string }>("GET", `/api/threads/${threadId}`);
  await goTo(page, `#/threads/${threadId}`);
  await expect(page.getByRole("textbox", { name: `Message ${title}`, exact: true })).toBeVisible({ timeout: 30_000 });
  await send(page, "hello", { id: threadId, title });
  await settled(service, threadId);
  // The Thread menu's Terminal item is a toggle, so open the drawer only when it is closed.
  await expect(page.getByRole("button", { name: "Thread menu", exact: true })).toBeVisible({ timeout: 30_000 });
  if (!(await page.getByRole("region", { name: "Terminal" }).isVisible())) await toggleTerminal(page);
  await page.getByRole("button", { name: "Open engine console", exact: true }).click();
  const drawer = page.locator(".terminal-drawer-body");
  await expect(page.getByRole("tab", { name: "Claude console" })).toHaveAttribute("aria-selected", "true");
  await expect(drawer.locator(".xterm-rows > div").filter({ hasText: "fake console on" }).first()).toBeVisible({ timeout: 20_000 });
  await drawer.locator(".xterm-helper-textarea").first().focus();
  for (const line of lines) {
    await page.keyboard.type(`${line}\n`);
    await expect(drawer.locator(".xterm-rows > div").filter({ hasText: `console heard ${line}` }).first()).toBeVisible();
  }
}

/**
 * Moves the window to a thread by its hash, as the app's own routes are read. The assignment is only a request: the route
 * renders after it, so a caller waits for what it needs on the thread it moved to rather than on this call.
 */
async function goTo(page: Page, hash: string) {
  await page.evaluate((next) => {
    location.hash = next;
  }, hash);
}


const ANSWER = (threadId: string) => (response: { request(): { method(): string }; url(): string }) =>
  response.request().method() === "POST" && new URL(response.url()).pathname.startsWith(`/api/threads/${threadId}/terminals/`) && new URL(response.url()).pathname.endsWith("/answer");

/** A thread whose console is waiting on `prompt`, with the item read from the service and the thread's attention region on screen. */
async function waiting(page: Page, prompt: string) {
  const { service, projectId } = await startProject({ fakeEngines: true });
  await service.api("PUT", "/api/preferences", { values: { terminal_attention_quiet_seconds: 10 } });
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "claude", title: "Answer source" });
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await waitingConsole(service, page, thread.id, [prompt]);
  await expect.poll(async () => (await openItems(service, thread.id)).length, { timeout: 40_000 }).toBe(1);
  const item = (await openItems(service, thread.id))[0]!;
  const region = page.getByRole("region", { name: "Terminal agents waiting for you" });
  await expect(region).toBeVisible({ timeout: 30_000 });
  return { service, threadId: thread.id, item, region, drawer: page.locator(".terminal-drawer-body") };
}

test("Yes on a (y/N) prompt sends one yes answer, the console hears y, and the item clears", async ({ page }) => {
  test.setTimeout(180_000);
  const { service, threadId, item, region, drawer } = await waiting(page, "Overwrite auth/redirect.ts? (y/N)");
  try {
    expect(item).toMatchObject({ kind: "yes_no", engine: "claude" });
    await expect(region.getByRole("button", { name: "Yes", exact: true })).toBeVisible();
    await expect(region.getByRole("button", { name: "No", exact: true })).toBeVisible();
    const answered = page.waitForResponse(ANSWER(threadId));
    await region.getByRole("button", { name: "Yes", exact: true }).click();
    const response = await answered;
    expect(response.status()).toBe(204);
    expect(response.request().postDataJSON()).toEqual({ item_id: item["id"], yes_no: "yes" });
    // The service wrote y and one Enter to the pty: the fake console echoes it.
    await expect(drawer.locator(".xterm-rows > div").filter({ hasText: "console heard y" }).first()).toBeVisible({ timeout: 20_000 });
    await expect.poll(async () => (await openItems(service, threadId)).length, { timeout: 20_000 }).toBe(0);
    await expect(page.getByRole("button", { name: "Yes", exact: true })).toHaveCount(0);
    // The item is gone, so a second answer to it is refused with the service's sentence.
    await expect(service.api("POST", `/api/threads/${threadId}/terminals/${String(item["terminal_id"])}/answer`, { item_id: item["id"], yes_no: "yes" }))
      .rejects.toThrow(/That question is not waiting any more\./);
  } finally {
    await service.stop();
  }
});

test("Answer here on a plain question sends the typed text as typed and the thread keeps none of it", async ({ page }) => {
  test.setTimeout(180_000);
  const { service, threadId, item, region, drawer } = await waiting(page, "Which branch should I use?");
  try {
    expect(item).toMatchObject({ kind: "question", engine: "claude" });
    await expect(region.getByRole("button", { name: "Yes", exact: true })).toHaveCount(0);
    await region.getByRole("button", { name: "Answer here", exact: true }).click();
    const field = region.getByLabel("Type what you would type in the terminal");
    const text = "feature/retry-queue";
    await field.fill(text);
    const answered = page.waitForResponse(ANSWER(threadId));
    await region.getByRole("button", { name: "Send to the terminal", exact: true }).click();
    const response = await answered;
    expect(response.status()).toBe(204);
    expect(response.request().postDataJSON()).toEqual({ item_id: item["id"], text });
    await expect(drawer.locator(".xterm-rows > div").filter({ hasText: `console heard ${text}` }).first()).toBeVisible({ timeout: 20_000 });
    await expect.poll(async () => (await openItems(service, threadId)).length, { timeout: 20_000 }).toBe(0);
    await expect(region.getByLabel("Type what you would type in the terminal")).toHaveCount(0);
    // Sent to the terminal, not to the engine as a message: the thread holds no copy.
    expect(JSON.stringify(await service.api("GET", `/api/threads/${threadId}`))).not.toContain(text);
  } finally {
    await service.stop();
  }
});
