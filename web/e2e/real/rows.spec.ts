import { expect, test, type Page } from "@playwright/test";
import type { EngineModels } from "../../src/api/types";
import { send, settled, startProject, threadIdOf, type Service } from "./service";

/** Composer rows through the real service: limits, uploads, the queue and commands. */

let service: Service;
let projectId = "";

const box = (page: Page) => page.getByRole("textbox", { name: /^Message/ });
const started = async (page: Page, prompt: string) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, prompt);
  await expect(page).toHaveURL(/#\/threads\//);
  return threadIdOf(page);
};

/** A 1×1 lossless WebP, embedded so the spec generates its fixture without a binary or an encoder. */
const WEBP = Buffer.from("UklGRhoAAABXRUJQVlA4TA0AAAAvAAAAEAcQERGIiP4HAA==", "base64");

/**
 * The same WebP plus an ignored RIFF chunk, so the file is over the row's 10 MiB image limit while
 * a decoder still sees a valid 1×1 image. The service's shrink branch is chosen from the file size.
 */
function overLimitWebP(webp: Buffer): Buffer {
  const payload = 10 * 1024 * 1024;
  const chunk = Buffer.alloc(8 + payload);
  chunk.write("JUNK", 0, "ascii");
  chunk.writeUInt32LE(payload, 4);
  const file = Buffer.concat([webp, chunk]);
  file.writeUInt32LE(file.length - 8, 4);
  return file;
}

/** The bytes the service stored for an attachment, read back with the page's token. */
async function storedPhoto(id: string): Promise<Buffer> {
  const token = new URL(service.page).searchParams.get("token");
  const response = await fetch(`${service.url}/api/attachments/${id}/content`, { headers: { Authorization: `Bearer ${token}` } });
  expect(response.status).toBe(200);
  expect(response.headers.get("content-type")).toBe("image/webp");
  return Buffer.from(await response.arrayBuffer());
}

interface ConvertedPhoto {
  id: string;
  name: string;
  size: number;
  original_name: string;
  original_size: number;
  action: string;
}

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ scenes: true }));
});
test.afterAll(() => service.stop());

test("an oversize message stays in the composer and cannot be sent", async ({ page }) => {
  const id = await started(page, "[scene:usage] hello");
  await settled(service, id);
  await box(page).fill("x".repeat(120_003));
  await expect(page.getByRole("alert")).toContainText("3 characters over the 120,000 limit");
  await expect(page.getByRole("button", { name: "Send", exact: true })).toBeDisabled();
  await box(page).press("Enter");
  await expect(box(page)).not.toHaveValue("");
  await box(page).fill("x".repeat(120_000));
  await expect(page.getByRole("button", { name: "Send", exact: true })).toBeEnabled();
  await box(page).fill("");
});

test("an upload starts on add, a refused one can be removed, and a good one goes with the run", async ({ page }) => {
  const id = await started(page, "[scene:usage] hello");
  await settled(service, id);
  const input = page.getByLabel("Attach files").first();
  // A PNG over the 10 MiB image limit goes to the real conversion route (B8), not the upload route. These bytes are not a
  // PNG, so the route refuses the photo and the chip says so; the refusal can be retried and removed.
  const converted = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname.endsWith(`/threads/${id}/attachments/convert`));
  const tooBig = Buffer.alloc(10 * 1024 * 1024 + 1);
  await input.setInputFiles({ name: "huge.png", mimeType: "image/png", buffer: tooBig });
  expect((await converted).status()).toBe(422);
  const refusal = "Couldn’t convert this photo. It may be damaged.";
  await expect(page.getByRole("alert").filter({ hasText: refusal })).toBeVisible();
  await box(page).fill("look at this");
  await expect(page.getByRole("button", { name: "Send", exact: true })).toBeDisabled();
  await page.getByRole("button", { name: "Retry huge.png" }).click();
  await expect(page.getByRole("alert").filter({ hasText: refusal })).toBeVisible();
  await page.getByRole("button", { name: "Remove huge.png" }).click();
  await input.setInputFiles({ name: "note.txt", mimeType: "text/plain", buffer: Buffer.from("hello") });
  await expect(page.getByRole("list", { name: "Attachments" })).toContainText("note.txt");
  await expect(page.getByRole("button", { name: "Send", exact: true })).toBeEnabled();
  await box(page).press("Enter");
  await expect(page.getByRole("list", { name: "Attachments" })).toBeHidden();
  await settled(service, id);
});

test("a WebP is decoded and written again, and an oversized WebP is shrunk, through the real convert route", async ({ page }) => {
  const id = await started(page, "[scene:usage] hello");
  await settled(service, id);
  const input = page.getByLabel("Attach files").first();
  const strip = page.getByRole("list", { name: "Attachments" });
  const convert = () =>
    page.waitForResponse(
      (response) =>
        response.request().method() === "POST" && new URL(response.url()).pathname === `/api/threads/${id}/attachments/convert`,
    );

  // A small WebP goes to convert even under the limit, so the service writes it again from pixels.
  let converted = convert();
  await input.setInputFiles({ name: "picked.webp", mimeType: "image/webp", buffer: WEBP });
  let response = await converted;
  expect(response.status()).toBe(200);
  const rewritten = (await response.json()) as ConvertedPhoto;
  expect(rewritten).toMatchObject({ name: "picked.webp", original_name: "picked.webp", original_size: WEBP.length, action: "none" });
  expect(typeof rewritten.size).toBe("number");
  await expect(strip).toContainText("Ready · ");
  const stored = await storedPhoto(rewritten.id);
  expect(stored.length).toBe(rewritten.size);
  expect(stored.subarray(0, 4).toString("ascii")).toBe("RIFF");
  expect(stored.subarray(8, 12).toString("ascii")).toBe("WEBP");

  // A WebP over 10 MiB is shrunk until it fits, and the stored answer is the smaller WebP.
  const oversized = overLimitWebP(WEBP);
  converted = convert();
  await input.setInputFiles({ name: "huge.webp", mimeType: "image/webp", buffer: oversized });
  response = await converted;
  expect(response.status()).toBe(200);
  const shrunk = (await response.json()) as ConvertedPhoto;
  expect(shrunk).toMatchObject({ name: "huge.webp", original_name: "huge.webp", original_size: oversized.length, action: "shrunk" });
  expect(shrunk.size).toBeLessThan(shrunk.original_size);
  expect(shrunk.size).toBeLessThanOrEqual(10 * 1024 * 1024);
  await expect(strip.getByText(/^Shrunk from /)).toBeVisible();
  const storedShrunk = await storedPhoto(shrunk.id);
  expect(storedShrunk.length).toBe(shrunk.size);
  expect(storedShrunk.subarray(0, 4).toString("ascii")).toBe("RIFF");
  expect(storedShrunk.subarray(8, 12).toString("ascii")).toBe("WEBP");
});

test("a damaged WebP is refused through the real convert route with the damaged-photo sentence", async ({ page }) => {
  const id = await started(page, "[scene:usage] hello");
  await settled(service, id);
  const converted = page.waitForResponse(
    (response) =>
      response.request().method() === "POST" && new URL(response.url()).pathname === `/api/threads/${id}/attachments/convert`,
  );
  await page.getByLabel("Attach files").first().setInputFiles({
    name: "broken.webp",
    mimeType: "image/webp",
    buffer: WEBP.subarray(0, WEBP.length / 2),
  });
  const response = await converted;
  expect(response.status()).toBe(422);
  expect(await response.json()).toMatchObject({ code: "unreadable_image" });
  const refusal = "Couldn’t convert this photo. It may be damaged.";
  await expect(page.getByRole("alert").filter({ hasText: refusal })).toBeVisible();
  expect(await service.api<unknown[]>("GET", `/api/threads/${id}/attachments`)).toEqual([]);
});

test("a queued message edits in place, is removed, or waits held after a stop", async ({ page }) => {
  const id = await started(page, "[hang]");
  await expect(page.getByRole("button", { name: "Stop", exact: true })).toBeVisible({ timeout: 15_000 });
  await expect.poll(async () => (await service.api<{ active_run: { state: string } | null }>("GET", `/api/threads/${id}`)).active_run?.state).toBe("running");
  await box(page).fill("edit me");
  await box(page).press("Enter");
  await page.getByRole("button", { name: "Show mission details" }).click();
  await expect(page.getByRole("button", { name: "Edit: edit me" })).toBeVisible();
  await box(page).fill("separate draft");
  await page.getByRole("button", { name: "Edit: edit me" }).click();
  const editor = page.getByLabel("Edit queued message", { exact: true });
  await expect(editor).toHaveValue("edit me");
  await editor.fill("revised");
  await page.getByLabel("Queued messages").getByRole("button", { name: "Save" }).click();
  await page.getByRole("button", { name: "Remove: revised" }).click();
  await expect(box(page)).toHaveValue("separate draft");
  await expect(page.getByLabel("Queued messages")).toBeHidden();

  await box(page).fill("remove me");
  await box(page).press("Enter");
  await expect(box(page)).toHaveValue("");
  await page.getByRole("button", { name: "Show mission details" }).click();
  await page.getByRole("button", { name: "Remove: remove me" }).click();
  await expect(page.getByLabel("Queued messages")).toBeHidden();

  await box(page).fill("wait for me");
  await box(page).press("Enter");
  await page.getByRole("button", { name: "Show mission details" }).click();
  await expect(page.getByLabel("Queued messages").getByText("wait for me")).toBeVisible();
  await expect(box(page)).toHaveValue("");
  await page.getByRole("button", { name: "Stop", exact: true }).click();
  await expect(page.getByText("Held after the last run stopped.")).toBeVisible({ timeout: 15_000 });
  await page.reload();
  await expect(page.getByText("Held after the last run stopped.")).toBeVisible();
  await page.getByRole("button", { name: "Resume" }).click();
  await expect(page.getByLabel("Queued messages")).toBeHidden({ timeout: 15_000 });
  await expect(page.locator(".msg-user").getByText("wait for me")).toBeVisible();
});

test("/compact comes from the menu and the context meter", async ({ page }) => {
  const id = await started(page, "[scene:usage] counted");
  await settled(service, id);
  await box(page).pressSequentially("/com");
  await expect(page.getByRole("option", { name: /compact/ })).toBeVisible();
  await box(page).fill("");
  await page.getByRole("button", { name: "Context 2% used, 20 of 1k tokens", exact: true }).click();
  const usage = page.getByRole("dialog", { name: "Context and session usage" });
  await expect(usage.getByText("20 / 1,000 tokens", { exact: true })).toBeVisible();
  const request = page.waitForRequest((sent) => sent.method() === "POST" && sent.url().endsWith(`/api/threads/${id}/runs`));
  await usage.getByRole("button", { name: "Compact conversation", exact: true }).click();
  expect(((await request).postDataJSON() as { prompt: string }).prompt).toBe("/compact");
  await settled(service, id);
  await expect(page.getByRole("separator", { name: /^Conversation compacted/ })).toBeVisible();
  await expect(page.locator(".msg-user").getByText("/compact")).toHaveCount(0);
});

test("$ lists the library's skills, and they join the / menu by setting", async ({ page }) => {
  const id = await started(page, "[scene:usage] hello");
  await settled(service, id);
  await box(page).pressSequentially("$ho");
  await expect(page.getByRole("option", { name: /how/ })).toBeVisible();
  await page.getByRole("option", { name: /how/ }).click();
  await expect(box(page)).toHaveValue("$how ");
  await box(page).fill("");
  await box(page).pressSequentially("/ho");
  await expect(page.getByRole("listbox", { name: "Suggestions" })).toBeHidden();
  await box(page).fill("");
  await page.goto(`${service.page}#/settings/chat`);
  await page.getByRole("button", { name: "More chat & links", exact: true }).click();
  await page.getByRole("switch", { name: "Show skills in the slash menu" }).check();
  await page.goto(`${service.page}#/threads/${id}`);
  await box(page).pressSequentially("/ho");
  await expect(page.getByRole("option", { name: /how/ })).toBeVisible();
  await box(page).fill("");
});

test("Markdown styles as you type, keeps its markers and sends what was typed", async ({ page }) => {
  const id = await started(page, "[scene:usage] hello");
  await settled(service, id);
  const draft = "# Plan\n\n**bold** and `code` and [link](https://example.com)\n\n- item";
  await box(page).fill(draft);
  const mirror = page.locator(".composer-mirror");
  await expect(mirror.locator("[data-md=bold]")).toHaveText("bold");
  await expect(mirror.locator("[data-md=code]")).toHaveText("code");
  await expect(mirror.locator("[data-md=heading]")).toHaveText("Plan");
  await expect(mirror.locator("[data-md=link]")).toHaveText("[link]");
  await expect(box(page)).toHaveValue(draft);
  expect((await mirror.textContent())?.trimEnd()).toBe(draft);

  const boxes = await box(page).evaluate((element) => {
    const area = getComputedStyle(element);
    const mirrored = getComputedStyle(element.parentElement?.querySelector(".composer-mirror") as Element);
    return [area.paddingLeft === mirrored.paddingLeft, area.lineHeight === mirrored.lineHeight, area.fontSize === mirrored.fontSize, area.fontFamily === mirrored.fontFamily];
  });
  expect(boxes).toEqual([true, true, true, true]);

  await box(page).fill("line\n".repeat(60));
  await box(page).evaluate((element) => {
    element.scrollTop = 200;
    element.dispatchEvent(new Event("scroll"));
  });
  const offset = await page.evaluate(() => document.querySelector(".composer-mirror")?.scrollTop);
  expect(offset).toBeGreaterThan(0);
  await box(page).fill("");
  await expect(mirror).toBeHidden();
});

test("adding and removing a custom model updates the Codex catalog", async ({ page }) => {
  await page.goto(`${service.page}#/settings/providers`);
  await page.getByRole("table", { name: "Providers", exact: true }).getByRole("button", { name: "Open Codex", exact: true }).click();
  await page.getByRole("tab", { name: "Models", exact: true }).click();
  const panel = page.getByRole("tabpanel", { name: "Models", exact: true });
  await panel.getByLabel("Model ID", { exact: true }).fill("house-model");
  await panel.getByRole("button", { name: "Add custom model ID", exact: true }).click();
  const remove = panel.getByRole("button", { name: "Remove house-model", exact: true });
  await expect(remove).toBeVisible();
  const catalog = () => service.api<EngineModels>("GET", "/api/engines/codex/models");
  const models = await catalog();
  expect(models.engine).toBe("codex");
  expect(models.models.find((model) => model.id === "house-model")).toMatchObject({ label: "house-model", custom: true });
  await remove.click();
  await expect(remove).toBeHidden();
  expect((await catalog()).models.some((model) => model.id === "house-model")).toBe(false);
});

test("another thread's finish reaches you as a toast, a sound and a system alert", async ({ page, context }) => {
  await context.grantPermissions(["notifications"]);
  await page.addInitScript(() => {
    const seen = { sounds: 0, alerts: [] as string[] };
    Object.assign(window, { seen });
    const Tone = window.AudioContext;
    window.AudioContext = class extends Tone {
      constructor() {
        super();
        seen.sounds += 1;
      }
    };
    window.Notification = class {
      static permission = "granted";
      static requestPermission = () => Promise.resolve("granted");
      constructor(title: string) {
        seen.alerts.push(title);
      }
    } as unknown as typeof Notification;
    // The window counts as hidden, except while it is told to come back for one read (below).
    Object.assign(window, { shown: false });
    Object.defineProperty(document, "hidden", { get: () => !(window as unknown as { shown: boolean }).shown });
  });
  await page.goto(`${service.page}#/settings/general`);
  await page.getByRole("radiogroup", { name: "Thread notifications" }).getByRole("radio", { name: "Both" }).click();
  await page.getByRole("switch", { name: "In-app notifications" }).check();
  const other = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title: "Busy elsewhere",
    model: null,
    worktree: null,
    skill_profile: null,
  });
  await page.goto(`${service.page}#/new/${projectId}`);
  await expect(page.locator("li[data-thread-item]").filter({ hasText: "Busy elsewhere" })).toBeVisible();
  await service.api("POST", `/api/threads/${other.id}/runs`, { prompt: "[scene:usage] elsewhere" });
  await settled(service, other.id);
  // A hidden window reads nothing for a run another client started, and this one is over before it could be seen (the
  // shell's poll, see polling.ts). Coming back to the window makes one read; it is hidden again before the answer lands,
  // so the system alert still goes out.
  await page.evaluate(() => {
    const flag = window as unknown as { shown: boolean };
    flag.shown = true;
    document.dispatchEvent(new Event("visibilitychange"));
    flag.shown = false;
  });
  await expect(page.getByText(/Busy elsewhere (finished|failed)/).first()).toBeVisible({ timeout: 25_000 });
  await expect.poll(() => page.evaluate(() => (window as unknown as { seen: { sounds: number } }).seen.sounds)).toBeGreaterThan(0);
  const alerts = await page.evaluate(() => (window as unknown as { seen: { alerts: string[] } }).seen.alerts);
  expect(alerts).toContain("Busy elsewhere");
});
