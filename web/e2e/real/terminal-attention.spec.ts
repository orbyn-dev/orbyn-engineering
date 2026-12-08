import { expect, test, type Page } from "@playwright/test";
import { send, settled, startProject, toggleTerminal, type Service } from "./service";

/**
 * CLI-agent attention (W10, docs/cli-agent-attention.md) against a real orbynd. The shell stream's `thread_event` notice makes the
 * window follow that thread's log and raise the toast (In-app notifications) and the system notification (Thread notifications), and
 * a window that opens later reads the thread's open items once when the thread's terminal opens, drawing the same item with no notice.
 * The engine console runs the fake engine binary (`orbyn-fake-engine`), not a real Claude Code or Codex, so this observes the wiring,
 * not a real engine's prompt.
 *
 * What this host cannot drive, and why:
 * - `kind: "secret"` is decided by the pty's termios `ECHO` flag, which unix reads with `tcgetattr`. Windows ConPTY has no such mode,
 *   so a password prompt is a plain question there and the secret kind is never reported (docs/cli-agent-attention.md, Detection
 *   rules; crates/orbyn-core/src/agents/attention/tests.rs, `a_password_line_read_as_a_question_still_hides_secret_text`). The fake
 *   console also leaves echo on, so even a unix run here cannot reach it: the secret kind stays a mock case. What a real service can
 *   show on this host is the other half of the same rule, that no typed value leaves the pty, which the password case below asserts.
 * - A thread holds one engine console (`CONSOLE_TERMINAL`, `Core::open_engine_console` returns the live one), so "several terminals"
 *   is several threads with a console each, not several consoles in one thread.
 *
 * One real-service behaviour found here is reported on the pull request rather than asserted: a console that is on screen loses its
 * item. The silence strip is drawn above the pane, its height change resizes the pty, ConPTY repaints the screen on a resize, and the
 * service reads that repaint as new output and clears the item with reason `output`; the wait comes back about one quiet time later.
 */

/** The items the service says are waiting in a thread now, read from the route the window reads. */
async function openItems(service: Service, threadId: string): Promise<Array<Record<string, unknown>>> {
  return (await service.api<{ items: Array<Record<string, unknown>> }>("GET", `/api/threads/${threadId}/terminal-attention`)).items;
}

/** The service's stored preference values, by key: what a settings row must follow. */
async function preferences(service: Service): Promise<Record<string, unknown>> {
  const rows = await service.api<{ key: string; value: unknown }[]>("GET", "/api/preferences");
  return Object.fromEntries(rows.map((row) => [row.key, row.value]));
}

/** A thread on the fixture project, on the engine the fake console resumes. */
function newThread(service: Service, projectId: string, title: string) {
  return service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "claude", title });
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

/**
 * Moves the window to a thread by its hash, as the app's own routes are read. The assignment is only a request: the route
 * renders after it, so a caller waits for what it needs on the thread it moved to rather than on this call.
 */
async function goTo(page: Page, hash: string) {
  await page.evaluate((next) => {
    location.hash = next;
  }, hash);
}

test("a waiting engine console raises the notice toast, and a later window draws the item from the open-items read", async ({ page }) => {
  test.setTimeout(180_000);
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    // The toast follows In-app notifications (a saved window preference), and the shortest quiet time the service allows.
    await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ inAppNotifications: true })));
    await service.api("PUT", "/api/preferences", { values: { terminal_attention_quiet_seconds: 10 } });
    const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "claude", title: "Attention source" });
    const elsewhere = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "claude", title: "Elsewhere" });
    await page.setViewportSize({ width: 1400, height: 900 });
    await page.goto(`${service.page}#/threads/${thread.id}`);

    // A session for the engine console to resume, then the console itself on the fake engine.
    await send(page, "hello");
    await settled(service, thread.id);
    await toggleTerminal(page);
    await page.getByRole("button", { name: "Open engine console", exact: true }).click();
    const drawer = page.locator(".terminal-drawer-body");
    await expect(page.getByRole("tab", { name: "Claude console" })).toHaveAttribute("aria-selected", "true");
    await expect(drawer.locator(".xterm-rows > div").filter({ hasText: "fake console on claude-session-1" }).first()).toBeVisible({ timeout: 20_000 });

    // The console prints a question-shaped last line, then goes quiet: the service detects a wait after the quiet time.
    await drawer.locator(".xterm-helper-textarea").first().focus();
    await page.keyboard.type("Overwrite auth/redirect.ts? (y/N)\n");
    await expect(drawer.locator(".xterm-rows > div").filter({ hasText: "console heard Overwrite auth/redirect.ts" }).first()).toBeVisible();

    // The waiting thread is not on screen, so the notice is the toast the frames draw (In-app notifications).
    await page.evaluate((hash) => { location.hash = hash; }, `#/threads/${elsewhere.id}`);
    await expect(page).toHaveURL(new RegExp(elsewhere.id));
    await expect(page.getByText(/Claude Code needs you in “Claude console”/)).toBeVisible({ timeout: 40_000 });
    // The service's open-items read holds the wait it announced.
    await expect
      .poll(async () => (await service.api<{ items: unknown[] }>("GET", `/api/threads/${thread.id}/terminal-attention`)).items.length, { timeout: 40_000 })
      .toBe(1);

    // A later window has no notice to follow; opening the thread's terminal makes it read the open items once.
    const fresh = await page.context().newPage();
    await fresh.setViewportSize({ width: 1400, height: 900 });
    await fresh.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ inAppNotifications: true, terminalOpen: false })));
    await fresh.goto(`${service.page}#/threads/${thread.id}`);
    const region = fresh.getByRole("region", { name: "Terminal agents waiting for you" });
    await expect(fresh.getByRole("button", { name: "Thread menu", exact: true })).toBeVisible({ timeout: 30_000 });
    await expect(region).toHaveCount(0);
    const read = fresh.waitForResponse((response) => response.request().method() === "GET" && new URL(response.url()).pathname === `/api/threads/${thread.id}/terminal-attention`);
    await toggleTerminal(fresh);
    const response = await read;
    expect(response.status()).toBe(200);
    const body = (await response.json()) as { items: Array<Record<string, unknown>> };
    expect(body.items).toHaveLength(1);
    expect(body.items[0]).toMatchObject({ v: 1, op: "waiting", engine: "claude", kind: "yes_no", terminal_title: "Claude console" });
    expect(String(body.items[0]?.["excerpt"])).toContain("Overwrite auth/redirect.ts");
    await expect(region).toContainText("Claude Code in the terminal “Claude console” is waiting for an answer.");
    // The silence strip under the tab row draws the same read item for the console on screen, with no action.
    await fresh.getByRole("tab", { name: /Claude console/ }).click();
    await expect(fresh.locator(".term-wait")).toContainText("Waiting for you · Claude Code has been silent for");
    await expect(fresh.locator(".term-wait")).not.toContainText("Answer here");
    await fresh.close();
  } finally {
    await service.stop();
  }
});

test("two terminals waiting at once are each attributed to their own thread, row and tab", async ({ page }) => {
  test.setTimeout(240_000);
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    await service.api("PUT", "/api/preferences", { values: { terminal_attention_quiet_seconds: 10 } });
    await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ inAppNotifications: true, terminalOpen: false })));
    await page.setViewportSize({ width: 1400, height: 900 });
    await page.goto(service.page);
    const a = await newThread(service, projectId, "Attention A");
    const b = await newThread(service, projectId, "Attention B");
    const elsewhere = await newThread(service, projectId, "Elsewhere");

    // The first console prints its own question and goes quiet; the window leaves before the quiet time ends, so the wait is news.
    await waitingConsole(service, page, a.id, ["Overwrite auth/redirect.ts? (y/N)"]);
    await goTo(page, `#/threads/${elsewhere.id}`);
    await expect(page).toHaveURL(new RegExp(elsewhere.id));
    await expect(page.getByText(/Claude Code needs you in “Claude console” · Attention A/)).toBeVisible({ timeout: 40_000 });

    // The second console, in another thread, prints a different question and goes quiet the same way.
    await waitingConsole(service, page, b.id, ["Apply the cache patch? [y/N]"]);
    await goTo(page, `#/threads/${elsewhere.id}`);
    await expect(page).toHaveURL(new RegExp(elsewhere.id));
    await expect(page.getByText(/Claude Code needs you in “Claude console” · Attention B/)).toBeVisible({ timeout: 40_000 });

    // Two items are open at once, and the service attributes each to its own terminal and its own question: the window cannot mix them.
    const aItems = await openItems(service, a.id);
    const bItems = await openItems(service, b.id);
    expect(aItems).toHaveLength(1);
    expect(bItems).toHaveLength(1);
    expect(aItems[0]).toMatchObject({ v: 1, op: "waiting", engine: "claude", kind: "yes_no", terminal_title: "Claude console" });
    expect(bItems[0]).toMatchObject({ v: 1, op: "waiting", engine: "claude", kind: "yes_no", terminal_title: "Claude console" });
    // A thread's console is the fixed terminal `engine-console`, so two threads share that name: attribution is by thread and by
    // episode id, and by the question each excerpt carries.
    expect(aItems[0]?.["terminal_id"]).toBe("engine-console");
    expect(bItems[0]?.["terminal_id"]).toBe("engine-console");
    expect(aItems[0]?.["id"]).not.toBe(bItems[0]?.["id"]);
    expect(String(aItems[0]?.["excerpt"])).toContain("Overwrite auth/redirect.ts");
    expect(String(aItems[0]?.["excerpt"])).not.toContain("Apply the cache patch");
    expect(String(bItems[0]?.["excerpt"])).toContain("Apply the cache patch");
    expect(String(bItems[0]?.["excerpt"])).not.toContain("Overwrite auth/redirect.ts");

    // Both sidebar rows carry the amber Terminal mark; the thread with no console carries none.
    const rows = page.locator("li[data-thread-item]");
    await expect(rows.filter({ hasText: "Attention A" }).locator(".status-dot.tone-warn")).toBeVisible();
    await expect(rows.filter({ hasText: "Attention A" }).locator(".row-rest .sr-only")).toHaveText("Terminal");
    await expect(rows.filter({ hasText: "Attention B" }).locator(".status-dot.tone-warn")).toBeVisible();
    await expect(rows.filter({ hasText: "Attention B" }).locator(".row-rest .sr-only")).toHaveText("Terminal");
    await expect(rows.filter({ hasText: "Elsewhere" }).locator(".status-dot.tone-warn")).toHaveCount(0);

    // The tab of each waiting console carries the dot, and each thread's item draws only its own terminal's question. The console's
    // own pane is not left on screen: the silence strip is drawn for the pane on screen, and its height change resizes the pty, whose
    // repaint the service reads as new output and clears the item with (found here, reported on the pull request), so the drawer's
    // MAIN tab is selected to keep the tab row and the item still.
    await goTo(page, `#/threads/${a.id}`);
    const main = page.getByRole("tablist", { name: "Terminals" }).getByRole("tab", { name: "Terminal", exact: true });
    await expect(main).toBeVisible({ timeout: 30_000 });
    await main.click();
    await expect(page.getByRole("tab", { name: "Claude console, waiting for you" })).toBeVisible({ timeout: 40_000 });
    await expect(page.locator(".ptab-attn")).toHaveCount(1);
    const region = page.getByRole("region", { name: "Terminal agents waiting for you" });
    await expect(region).toContainText("Overwrite auth/redirect.ts", { timeout: 40_000 });
    await expect(region).not.toContainText("Apply the cache patch");
    await goTo(page, `#/threads/${b.id}`);
    await expect(page.getByRole("tab", { name: "Claude console, waiting for you" })).toBeVisible({ timeout: 40_000 });
    await expect(page.getByRole("region", { name: "Terminal agents waiting for you" })).toContainText("Apply the cache patch", { timeout: 40_000 });
  } finally {
    await service.stop();
  }
});

test("both terminal-agent settings rows follow the service, and the switch stops a console that is already open", async ({ page }) => {
  test.setTimeout(240_000);
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ terminalOpen: false })));
    await page.setViewportSize({ width: 1400, height: 900 });
    await page.goto(`${service.page}#/settings/general`);
    await page.locator(".settings-main").getByRole("button", { name: /^Advanced/ }).click();
    const on = page.getByRole("switch", { name: "Terminal agents waiting for you" });
    // The row's own field, not its Reset button, whose label carries the row's title too.
    const quiet = page.getByRole("spinbutton", { name: "Quiet time before it counts as waiting" });
    // The two rows show what the service holds, not a copy: on, and twenty seconds.
    await expect(on).toBeChecked();
    await expect(quiet).toHaveValue("20");

    // The number field keeps the service's 10 to 120 and saves the value it kept.
    await quiet.fill("5");
    await quiet.blur();
    await expect(quiet).toHaveValue("10");
    await expect.poll(async () => (await preferences(service))["terminal_attention_quiet_seconds"]).toBe(10);
    await quiet.fill("500");
    await quiet.blur();
    await expect(quiet).toHaveValue("120");
    await expect.poll(async () => (await preferences(service))["terminal_attention_quiet_seconds"]).toBe(120);
    await quiet.fill("10");
    await quiet.blur();
    await expect.poll(async () => (await preferences(service))["terminal_attention_quiet_seconds"]).toBe(10);

    // A console opened while the switch is on is watched, and the service reads the quiet time when the console opens.
    const thread = await newThread(service, projectId, "Switched");
    await waitingConsole(service, page, thread.id, ["Deploy to production? (y/N)"]);

    // With the switch off the console stays quiet past the quiet time and no item is made. The quiet-time row follows the switch.
    // A plain click, then the service's answer: the row is controlled, so it re-reads the stored value rather than flipping at once.
    await page.goto(`${service.page}#/settings/general`);
    await page.locator(".settings-main").getByRole("button", { name: /^Advanced/ }).click();
    await on.click();
    await expect.poll(async () => (await preferences(service))["terminal_attention_enabled"]).toBe(false);
    await expect(on).not.toBeChecked();
    await expect(quiet).toHaveCount(0);
    await page.waitForTimeout(12_000);
    expect(await openItems(service, thread.id)).toHaveLength(0);

    // Turning it back on reports the wait that was already there: the detector reads the switch again where it would report.
    await on.click();
    await expect.poll(async () => (await preferences(service))["terminal_attention_enabled"]).toBe(true);
    await expect(on).toBeChecked();
    await expect.poll(async () => (await openItems(service, thread.id)).length, { timeout: 20_000 }).toBe(1);
  } finally {
    await service.stop();
  }
});

test("a password prompt is a question on this host, and the service writes no secret value anywhere observable", async ({ page }) => {
  test.setTimeout(240_000);
  const { service, projectId } = await startProject({ fakeEngines: true });
  const secret = "sk-e2e-TESTONLY0123456789abcdefghij";
  try {
    await service.api("PUT", "/api/preferences", { values: { terminal_attention_quiet_seconds: 10 } });
    await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ terminalOpen: false })));
    await page.setViewportSize({ width: 1400, height: 900 });
    await page.goto(service.page);
    const thread = await newThread(service, projectId, "Password prompt");
    const elsewhere = await newThread(service, projectId, "Elsewhere");
    // A secret-shaped value, then a password prompt. The console echoes both, so the value reaches the pty's text, where the
    // service's redactor runs before the excerpt is stored (docs/cli-agent-attention.md, Security). The window leaves before the
    // quiet time ends, so the wait is made with no pane of its own on screen.
    await waitingConsole(service, page, thread.id, [secret, "Password:"]);
    await goTo(page, `#/threads/${elsewhere.id}`);
    await expect(page).toHaveURL(new RegExp(elsewhere.id));

    await expect.poll(async () => (await openItems(service, thread.id)).length, { timeout: 40_000 }).toBe(1);
    const [item] = await openItems(service, thread.id);
    // ConPTY has no no-echo mode, so a password prompt is a question here, never `secret`; the excerpt is still redacted.
    expect(item).toMatchObject({ v: 1, op: "waiting", engine: "claude", kind: "question", terminal_title: "Claude console" });
    const excerpt = (item?.["excerpt"] as string[]).join("\n");
    expect(excerpt).toContain("Password");
    expect(excerpt).toMatch(/\[hidden: [^\]]+\]/);
    expect(excerpt).not.toContain(secret);
    expect(excerpt).not.toContain("TESTONLY0123456789");

    // The thread's log is the only place the item is written, and it carries the same redacted excerpt.
    const frames = await service.events(thread.id, (frame) => (frame.event as { name?: string }).name === "orbyn.terminal_attention");
    const written = JSON.stringify(frames);
    expect(written).toContain("orbyn.terminal_attention");
    expect(written).not.toContain(secret);
    expect(written).not.toContain("TESTONLY0123456789");

    // The window drew the wait from the service: the thread's row carries the Terminal mark.
    const rows = page.locator("li[data-thread-item]");
    await expect(rows.filter({ hasText: "Password prompt" }).locator(".status-dot.tone-warn")).toBeVisible({ timeout: 40_000 });
    await expect(rows.filter({ hasText: "Password prompt" }).locator(".row-rest .sr-only")).toHaveText("Terminal");
  } finally {
    await service.stop();
  }
});

test("a waiting console in another thread raises a system notification that names the terminal and the question", async ({ page, context }) => {
  test.setTimeout(240_000);
  await context.grantPermissions(["notifications"]);
  const { service, projectId } = await startProject({ fakeEngines: true });
  try {
    await service.api("PUT", "/api/preferences", { values: { terminal_attention_quiet_seconds: 10 } });
    // A system notification needs the permission already granted and the window in the background. The permission is granted for
    // real; the background is the state a headless page cannot take on its own, so it is the one thing the page stands in for.
    await page.addInitScript(() => {
      const notes: Array<{ title: string; body: string }> = [];
      Object.assign(window, { __attentionNotes: notes });
      window.Notification = class {
        static permission = "granted";
        static requestPermission = () => Promise.resolve("granted");
        constructor(title: string, options?: { body?: string }) {
          notes.push({ title, body: options?.body ?? "" });
        }
      } as unknown as typeof Notification;
      Object.defineProperty(document, "hidden", { get: () => true });
    });
    await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ threadNotifications: true, inAppNotifications: false, terminalOpen: false })));
    await page.setViewportSize({ width: 1400, height: 900 });
    await page.goto(service.page);
    const thread = await newThread(service, projectId, "Attention note");
    const elsewhere = await newThread(service, projectId, "Elsewhere");

    await waitingConsole(service, page, thread.id, ["Overwrite auth/redirect.ts? (y/N)"]);
    await goTo(page, `#/threads/${elsewhere.id}`);
    await expect(page).toHaveURL(new RegExp(elsewhere.id));

    const notes = () => page.evaluate(() => (window as unknown as { __attentionNotes: Array<{ title: string; body: string }> }).__attentionNotes);
    await expect.poll(async () => (await notes()).length, { timeout: 40_000 }).toBe(1);
    const [note] = await notes();
    // The thread's title is the notification's title, and the body names the engine, the terminal, the thread and the question.
    expect(note?.title).toBe("Attention note");
    expect(note?.body).toContain("Claude Code in “Claude console” · Attention note");
    expect(note?.body).toContain("Overwrite auth/redirect.ts");
    // Nothing in it offers to answer.
    expect(note?.body).not.toContain("Answer here");
  } finally {
    await service.stop();
  }
});
