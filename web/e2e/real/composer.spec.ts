import { expect, test, type Page } from "@playwright/test";
import { selectNative } from "../support/nativeSelect";
import { send, settled, startProject, threadIdOf, type Service } from "./service";

/** The composer's own behaviour against the real service. */

let service: Service;
let projectId = "";

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ scenes: true, forge: true }));
});
test.afterAll(() => service.stop());

const box = (page: Page) => page.getByRole("textbox", { name: /^Message/ });

async function newThread(page: Page, prompt = "[scene:usage] hello") {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, prompt);
  await expect(page).toHaveURL(/#\/threads\//);
  const id = threadIdOf(page);
  await settled(service, id);
  await expect(page.locator(".msg-assistant").first()).toBeVisible();
  return id;
}

test("sent prompts recall with the arrows, and the context meter reads the engine's usage", async ({ page }) => {
  await newThread(page);
  await expect(page.getByLabel(/^Context 2% used, 20 of 1k tokens/)).toBeVisible();
  await box(page).press("ArrowUp");
  await expect(box(page)).toHaveValue("[scene:usage] hello");
  await box(page).press("ArrowDown");
  await expect(box(page)).toHaveValue("");
});

test("a run that ignores Stop can be force stopped", async ({ page }) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:deaf] hang here");
  await expect(page).toHaveURL(/#\/threads\//);
  const id = threadIdOf(page);
  await expect(page.getByText(/sleep 100/).first()).toBeVisible({ timeout: 15_000 });
  await page.getByRole("button", { name: "Stop", exact: true }).click();
  const force = page.getByRole("button", { name: "Force stop" });
  await expect(force).toBeVisible({ timeout: 8_000 });
  await force.click();
  await settled(service, id);
  await expect(force).toBeHidden();
});

test("# finds a pull request and @ finds another thread", async ({ page }) => {
  await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: (await service.api<{ id: string }[]>("GET", "/api/engines")).find((engine) => engine.id === "codex")?.id,
    title: "Payment retries",
    model: null,
    worktree: null,
    skill_profile: null,
  });
  await newThread(page);
  await box(page).pressSequentially("see #7");
  await expect(page.getByRole("option", { name: /#77/ })).toBeVisible();
  await box(page).press("Enter");
  await expect(box(page)).toHaveValue("see ");
  const pullChip = page.locator('ul[aria-label="Context chips"] li[data-kind="pull"]');
  await expect(pullChip).toHaveCount(1);
  await expect(pullChip.getByTitle("#77 Tidy the docs")).toBeVisible();
  await box(page).pressSequentially("and @Payment");
  await page.getByRole("option", { name: /Payment retries/ }).click();
  await expect(box(page)).toHaveValue("see and ");
  const chip = page.locator('ul[aria-label="Context chips"] li[data-kind="thread"]');
  await expect(chip).toHaveCount(1);
  await expect(chip.getByTitle("Payment retries")).toBeVisible();
  await box(page).fill("");
});

test("send shortcut modes follow the setting", async ({ page }) => {
  await newThread(page);
  await page.goto(`${service.page}#/settings/chat`);
  const shortcut = await page.evaluate(() => /mac/i.test(navigator.platform) ? "⌘ Enter" : "Ctrl Enter");
  await selectNative(page, "Send shortcut", shortcut);
  await page.getByRole("button", { name: "Send shortcut" }).evaluate((el) => (el as HTMLElement).blur());
  await page.keyboard.press("Escape");
  await expect(page.getByRole("region", { name: "Settings" })).toBeHidden();
  await expect(box(page)).toBeFocused();
  // Settings opened directly can close onto a draft (inline model picker) or a thread (its
  // model row lives in the + menu); the composer in either place has to follow the setting.
  const composerActions = page.getByRole("button", { name: "Composer actions" });
  if (await composerActions.count()) {
    await composerActions.click();
    await expect(page.getByRole("menu", { name: "Composer actions" })).toBeVisible();
    await page.keyboard.press("Escape");
  } else {
    await expect(page.locator("[data-model-trigger]")).toBeVisible();
  }
  await box(page).fill("one");
  await box(page).press("Enter");
  await expect(box(page)).toHaveValue("one\n");
  await box(page).press("ControlOrMeta+Enter");
  await expect(box(page)).toHaveValue("");
  await page.goto(`${service.page}#/settings/chat`);
  await selectNative(page, "Send shortcut", "Enter");
});

test("there is no Plan button or /plan and /default, and /usage-limits answers inline", async ({ page }) => {
  const id = await newThread(page);
  // Plan mode is removed (B66): no button, no Shift+Tab switch, and the slash menu lists neither command.
  await expect(page.getByRole("button", { name: "Plan", exact: true })).toHaveCount(0);
  await box(page).focus();
  await page.keyboard.press("Shift+Tab");
  await box(page).fill("/pla");
  await expect(page.getByRole("option", { name: /^plan/ })).toHaveCount(0);
  await box(page).fill("/defa");
  await expect(page.getByRole("option", { name: /^default/ })).toHaveCount(0);
  await box(page).fill("");
  expect((await service.api<{ lifecycle: { plan_mode?: boolean } }>("GET", `/api/threads/${id}`)).lifecycle.plan_mode).toBeUndefined();

  await send(page, "/usage-limits");
  const limits = page.getByRole("region", { name: "Usage limits" });
  await expect(limits).toContainText("% used");
  await limits.getByRole("button", { name: "Close usage limits" }).click();
  await expect(limits).toBeHidden();
});

test("/plan is sent as ordinary text, Shift+Tab patches nothing, and the service ignores a plan_mode patch", async ({ page }) => {
  const id = await newThread(page);
  const patches: string[] = [];
  page.on("request", (request) => {
    // The app itself marks a viewed thread visited; that is not a mode change.
    const body = request.postData() ?? "";
    if (request.method() === "PATCH" && request.url().includes("/api/threads/") && body !== '{"visited":true}') patches.push(body);
  });
  // No Plan entry anywhere in the composer, and Shift+Tab with focus in the box changes nothing.
  await expect(page.getByRole("button", { name: "Plan", exact: true })).toHaveCount(0);
  await expect(page.getByRole("switch", { name: "Plan mode" })).toHaveCount(0);
  await box(page).focus();
  await page.keyboard.press("Shift+Tab");
  await page.keyboard.press("Shift+Tab");
  await expect(page.getByText(/Plan mode|Plan ready/)).toHaveCount(0);
  expect(patches).toEqual([]);

  // Typed `/plan` is a prompt like any other: one run request carries it as the message text, and no patch follows.
  const before = (await service.api<unknown[]>("GET", "/api/threads")).length;
  const run = page.waitForRequest((request) => request.method() === "POST" && /\/api\/threads\/[^/]+\/(?:runs|queue|steer)$/.test(new URL(request.url()).pathname));
  await box(page).fill("/plan");
  await box(page).press("Enter");
  expect((await run).postData() ?? "").toContain("/plan");
  await settled(service, id);
  await expect(page.locator(".msg-user").last()).toContainText("/plan");
  expect(patches).toEqual([]);
  expect((await service.api<unknown[]>("GET", "/api/threads")).length).toBe(before);

  // The service has no plan_mode: a patch that names it is ignored (the field is unknown), the rest of the patch applies,
  // and the thread never carries the field.
  await service.api("PATCH", `/api/threads/${id}`, { plan_mode: true, pinned: true });
  const after = await service.api<{ lifecycle: { pinned_at: string | null } }>("GET", `/api/threads/${id}`);
  expect(after.lifecycle.pinned_at).not.toBeNull();
  expect(JSON.stringify(after)).not.toContain("plan_mode");
  await expect(page.getByRole("button", { name: "Plan", exact: true })).toHaveCount(0);
});

test("stash saves and restores a draft", async ({ page }) => {
  await newThread(page);
  await box(page).fill("keep this for later");
  await box(page).press("ControlOrMeta+s");
  await expect(box(page)).toHaveValue("");
  await box(page).fill("and this");
  await box(page).press("ControlOrMeta+s");
  await page.getByRole("button", { name: "Composer actions" }).click();
  await page.getByRole("menuitem", { name: /^Stashed prompts/ }).click();
  await page.getByRole("region", { name: "Stashed prompts" }).getByRole("button", { name: "keep this for later" }).click();
  await expect(box(page)).toHaveValue("keep this for later");
  await box(page).fill("");
  await box(page).press("ControlOrMeta+s");
  await expect(box(page)).toHaveValue("and this");
});

test("large pastes attach, images drop in, and lists continue", async ({ page }) => {
  await newThread(page);
  await box(page).focus();
  const large = "x".repeat(33 * 1024);
  await box(page).evaluate((element, text) => {
    const data = new DataTransfer();
    data.setData("text/plain", text);
    element.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
  }, large);
  const strip = page.getByRole("list", { name: "Attachments" });
  await expect(strip).toContainText("pasted-text.txt");
  await expect(box(page)).toHaveValue("");

  await page.locator(".composer-box").evaluate((element) => {
    const data = new DataTransfer();
    const bytes = Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="), (c) => c.charCodeAt(0));
    data.items.add(new File([bytes], "dot.png", { type: "image/png" }));
    element.dispatchEvent(new DragEvent("drop", { dataTransfer: data, bubbles: true, cancelable: true }));
  });
  await expect(strip.locator("img.attachment-thumb")).toBeVisible();

  await box(page).fill("- first");
  await box(page).press("End");
  await box(page).press("Shift+Enter");
  await expect(box(page)).toHaveValue("- first\n- ");
  await box(page).press("Tab");
  await expect(box(page)).toHaveValue("- first\n  - ");
});

test("a follow-up steers or queues by setting, and the opposite key flips it", async ({ page }) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[hang]");
  await expect(page).toHaveURL(/#\/threads\//);
  await expect(page.getByRole("button", { name: "Stop", exact: true })).toBeVisible({ timeout: 15_000 });
  const id = threadIdOf(page);
  await expect
    .poll(async () => (await service.api<{ active_run: { state: string } | null }>("GET", `/api/threads/${id}`)).active_run?.state)
    .toBe("running");
  await box(page).fill("queued one");
  await box(page).press("Enter");
  await page.getByRole("button", { name: "Show mission details" }).click();
  await expect(page.getByLabel("Queued messages").getByText("queued one")).toBeVisible();
  await expect(box(page)).toHaveValue("");
  await box(page).fill("steered now");
  await box(page).press("ControlOrMeta+Enter");
  await expect(page.locator(".msg-assistant").getByText("steered: steered now")).toBeVisible({ timeout: 15_000 });
});

test("keyboard rules come from the service: terminal, details, palette, next thread, pin", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 900 });
  const first = await newThread(page);
  const second = await newThread(page);
  await page.locator("body").click({ position: { x: 700, y: 300 } });
  await page.keyboard.press("ControlOrMeta+j");
  await expect(page.locator(".terminal-drawer-body")).toBeVisible();
  await page.keyboard.press("ControlOrMeta+j");
  await page.keyboard.press("ControlOrMeta+k");
  await expect(page.getByRole("dialog").getByRole("combobox").or(page.getByRole("dialog").getByRole("textbox")).first()).toBeVisible();
  await page.keyboard.press("Escape");
  await page.keyboard.press("ControlOrMeta+Shift+BracketRight");
  await expect.poll(() => page.url()).toContain(first);
  await expect(box(page)).toBeFocused();
  await page.keyboard.press("ControlOrMeta+Shift+p");
  await expect
    .poll(async () => (await service.api<{ lifecycle: { pinned_at: string | null } }>("GET", `/api/threads/${threadIdOf(page)}`)).lifecycle.pinned_at)
    .not.toBeNull();
  await page.keyboard.press("ControlOrMeta+Shift+p");
  await page.goto(`${service.page}#/threads/${second}`);
  await expect(box(page)).toBeVisible();
  await page.locator("body").click({ position: { x: 700, y: 300 } });
  await page.keyboard.press("ControlOrMeta+f");
  await expect(page.getByRole("textbox", { name: "Find in thread" })).toBeVisible();
});
