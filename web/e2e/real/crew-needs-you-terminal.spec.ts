import { expect, test, type Page } from "@playwright/test";
import { send, settled, startProject, toggleTerminal, type Service } from "./service";

/**
 * Crew inbox kind for a terminal attention item (orbyn-engineering#2737; frames `attention-inbox`, `attention-inbox-secret`), against
 * a real orbynd and a real browser. The engine console runs the fake engine binary (`orbyn-fake-engine`), not a real Claude Code or
 * Codex, so this observes the Inbox wiring, not a real engine's prompt. A real-engine run needs the owner's engine sign-in and is not
 * part of this spec.
 *
 * Covered: a console that prints a yes-or-no question and goes quiet becomes one Inbox row ("Claude Code is waiting for yes or no",
 * "<thread> · terminal “Claude console”", the console's own line with its silence, Open terminal and Dismiss, no Answer, Yes or No,
 * no chip of its own) and the sidebar's Crew number says 1. Open terminal goes to the thread, brings the terminal forward and writes
 * nothing to it (no answer or input request, the service's item is unchanged). Dismiss hides the row and the number on this device only:
 * the service still lists the item, and nothing was sent.
 *
 * Not covered: the secret row. The secret kind comes from the pty's no-echo mode, which the fake console never sets, so it stays a
 * component test (`terminalAttention.test.tsx`) and the mock frames.
 */

const WINDOW = { width: 1400, height: 900 };

async function goTo(page: Page, hash: string) {
  await page.evaluate((next) => { location.hash = next; }, hash);
}

async function waitingConsole(service: Service, page: Page, threadId: string, line: string) {
  const { title } = await service.api<{ title: string }>("GET", `/api/threads/${threadId}`);
  await goTo(page, `#/threads/${threadId}`);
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
  await page.keyboard.type(`${line}\n`);
  await expect(drawer.locator(".xterm-rows > div").filter({ hasText: `console heard ${line}` }).first()).toBeVisible();
}

test("a waiting terminal is one Inbox row that opens its thread, writes nothing and dismisses on this device only", async ({ page }) => {
  test.setTimeout(240_000);
  const { service, projectId } = await startProject({ crewPreview: true, fakeEngines: true });
  try {
    await service.api("PUT", "/api/preferences", { values: { terminal_attention_quiet_seconds: 10 } });
    await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ terminalOpen: false })));
    await page.setViewportSize(WINDOW);
    await page.goto(service.page);
    const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "claude", title: "Terminal source" });
    const elsewhere = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "claude", title: "Elsewhere" });

    // The console prints a yes-or-no question; the window leaves before the quiet time ends, so the wait is news.
    await waitingConsole(service, page, thread.id, "Overwrite auth/redirect.ts? [y/N]");
    await goTo(page, `#/threads/${elsewhere.id}`);
    await expect(page).toHaveURL(new RegExp(elsewhere.id));
    await expect.poll(async () => (await service.api<{ items: unknown[] }>("GET", `/api/threads/${thread.id}/terminal-attention`)).items.length, { timeout: 40_000 }).toBe(1);

    // One row in the Inbox, by the frame, and the sidebar's Crew number agrees.
    await goTo(page, "#/crew/inbox");
    const list = page.getByRole("list", { name: "Needs you" });
    const row = list.getByRole("listitem").filter({ hasText: "Claude Code is waiting for yes or no" });
    await expect(row).toHaveCount(1, { timeout: 40_000 });
    await expect(row).toContainText("Terminal source · terminal “Claude console”");
    await expect(row).toContainText("Overwrite auth/redirect.ts");
    await expect(row).toContainText(/It stopped printing \d+ (s|min) ago/);
    await expect(row.getByRole("button")).toHaveText(["Open terminal", "Dismiss"]);
    await expect(row.getByRole("button", { name: /^(Answer|Yes|No)\b/ })).toHaveCount(0);
    await expect(page.getByRole("group", { name: "Filter the inbox" }).getByRole("button")).toHaveText(["Needs you 1"]);
    const inbox = page.getByRole("navigation", { name: "Workspace" }).getByRole("link", { name: /^Inbox\b/ });
    await expect(inbox.getByLabel("1 thing waits for you")).toBeVisible();

    // Open terminal goes to the thread and writes nothing: no answer or input request leaves the window, and the item is unchanged.
    const writes: string[] = [];
    page.on("request", (request) => {
      if (request.method() !== "GET" && /\/(answer|input)\b|terminals\//.test(new URL(request.url()).pathname)) writes.push(request.url());
    });
    const before = await service.api<{ items: Array<{ id: string }> }>("GET", `/api/threads/${thread.id}/terminal-attention`);
    await row.getByRole("button", { name: /^Open terminal/ }).click();
    await expect(page).toHaveURL(new RegExp(thread.id));
    await expect(page.getByRole("tab", { name: /Claude console/ })).toBeVisible({ timeout: 30_000 });
    expect(writes).toEqual([]);
    const after = await service.api<{ items: Array<{ id: string }> }>("GET", `/api/threads/${thread.id}/terminal-attention`);
    expect(after.items.map((one) => one.id)).toEqual(before.items.map((one) => one.id));

    // Dismiss hides the row and the number here, sends nothing, and the service still lists the item.
    await goTo(page, "#/crew/inbox");
    await expect(row).toHaveCount(1);
    await row.getByRole("button", { name: /^Dismiss/ }).click();
    await expect(row).toHaveCount(0);
    await expect(inbox).toHaveAccessibleName("Inbox");
    await expect(inbox.getByLabel(/^\d+ things? waits? for you$/)).toHaveCount(0);
    expect(writes).toEqual([]);
    expect((await service.api<{ items: unknown[] }>("GET", `/api/threads/${thread.id}/terminal-attention`)).items).toHaveLength(1);
  } finally {
    await service.stop();
  }
});
