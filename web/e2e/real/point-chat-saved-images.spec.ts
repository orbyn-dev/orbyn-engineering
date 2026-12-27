import { expect, test, type Browser, type Page, type TestInfo } from "@playwright/test";
import type { Attachment } from "../../src/generated/Attachment";
import type { Thread } from "../../src/generated/Thread";
import type { ThreadMessage } from "../../src/generated/ThreadMessage";
import { settled, startProject, type Service } from "./service";

// Real persistence and browser rendering only. No picker, capture or native desktop is involved.
const modes = ["solo", "team"] as const;

// Generate a recognizable opaque chart in a blank page, without capturing a screen.
async function chart(page: Page, mode: typeof modes[number]) {
  const data = await page.evaluate((team) => {
    const canvas = document.createElement("canvas");
    canvas.width = 132;
    canvas.height = 96;
    const ctx = canvas.getContext("2d")!;
    ctx.fillStyle = "#f1f5f9";
    ctx.fillRect(0, 0, 132, 96);
    ctx.fillStyle = team ? "#0f766e" : "#4338ca";
    const heights = team ? [44, 65, 30, 50] : [24, 50, 37, 68];
    heights.forEach((h, i) => ctx.fillRect(16 + i * 27, 82 - h, 19, h));
    return canvas.toDataURL().split(",")[1]!;
  }, mode === "team");
  return Buffer.from(data, "base64");
}

async function saveMessage(service: Service, projectId: string, mode: typeof modes[number], png: Buffer<ArrayBuffer>) {
  const { id } = await service.api<Thread>("POST", "/api/threads", {
    project_id: projectId, engine: "codex", model: "fake-big", title: `Saved ${mode} image`,
  });
  const question = `Check the ${mode} totals.`;
  const decision = await service.api<{ state: string }>("POST", `/api/crew/threads/${id}/channel/post`, {
    project_id: projectId, text: question, mode,
  });
  expect(decision.state).not.toBe("setup_gate");
  const name = `Saved-${mode}.png`;
  const source = {
    kind: "snap_shot", captured_at: "2026-01-02T12:00:00Z", app_name: "Notes", window_title: `${mode} totals`,
  };
  const auth = { Authorization: `Bearer ${new URL(service.page).searchParams.get("token")}` };
  const upload = await fetch(`${service.url}/api/threads/${id}/attachments?name=${name}`, {
    method: "POST", body: png,
    headers: { ...auth, "Content-Type": "image/png" },
  });
  expect(upload.status).toBe(201);
  const file = await upload.json() as Attachment;
  await service.api("PUT", `/api/attachments/${file.id}/source`, source);
  // Require the saved destination at admission, before the fake engine ever sees the image.
  const send = await fetch(`${service.url}/api/threads/${id}/runs`, {
    method: "POST", body: JSON.stringify({ prompt: question, attachment_ids: [file.id] }),
    headers: { ...auth, "Content-Type": "application/json", "Idempotency-Key": crypto.randomUUID(), "X-Orbyn-Expected-Mode": mode },
  });
  expect(send.ok).toBe(true);
  await settled(service, id);
  expect((await service.api<Thread>("GET", `/api/threads/${id}`)).last_run_state).toBe("completed");
  return { id, mode, question, name, source, fileId: file.id, png };
}

async function verify(browser: Browser, service: Service, projectId: string, saved: Awaited<ReturnType<typeof saveMessage>>, info: TestInfo, phase: string) {
  const { id, mode, question, name, source, fileId, png } = saved;
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
  const writes: string[] = [];
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (request.method() === "POST" && /\/(attachments|runs|queue|steer|channel\/post)$/.test(path)) writes.push(path);
  });
  try {
    await page.goto(`${service.page}#/threads/${id}`);
    await expect(page.getByText(question, { exact: true })).toBeVisible();
    const gallery = page.getByRole("list", { name: "Sent with this message" });
    await expect(gallery).toContainText("Point and Chat");
    await gallery.getByText(`Notes · ${source.window_title}`, { exact: true }).click();
    await expect(gallery.getByText(source.window_title, { exact: true })).toBeVisible();
    const thumbnail = gallery.getByRole("img", { name });
    await expect(thumbnail).toBeVisible();
    await expect(thumbnail).toHaveJSProperty("complete", true);
    await page.screenshot({ animations: "disabled", path: info.outputPath(`${mode}-thumbnail-${phase}.png`) });
    await gallery.getByRole("button", { name: `Open ${name}` }).click();
    await expect(page.getByRole("tab", { name, exact: true })).toBeVisible();
    const preview = page.locator(".file-media").getByRole("img", { name });
    await expect(preview).toHaveJSProperty("complete", true);
    await page.screenshot({ animations: "disabled", path: info.outputPath(`${mode}-preview-${phase}.png`) });
    await expect(preview).toBeVisible();
    for (const image of [thumbnail, preview]) {
      await image.evaluate((node: HTMLImageElement) => node.decode());
      await expect(image).toHaveJSProperty("naturalWidth", 132);
      await expect(image).toHaveJSProperty("naturalHeight", 96);
    }
    expect(await service.api("GET", `/api/projects/${projectId}/thread-modes?ids=${id}`)).toEqual({ [id]: mode });
    const messages = await service.api<ThreadMessage[]>("GET", `/api/threads/${id}/messages?limit=100`);
    expect(messages.filter((row) => row.role === "user").map((row) => row.text)).toEqual([question]);
    const files = await service.api<Attachment[]>("GET", `/api/threads/${id}/attachments`);
    expect(files).toMatchObject([{ id: fileId, name, source }]);
    const content = await fetch(`${service.url}/api/attachments/${fileId}/content`, {
      headers: { Authorization: `Bearer ${new URL(service.page).searchParams.get("token")}` },
    });
    expect(content.ok).toBe(true);
    expect(Buffer.from(await content.arrayBuffer())).toEqual(png);
    expect(writes).toEqual([]);
  } finally {
    await page.close();
  }
}

for (const mode of modes) {
  test.describe(`Saved Point and Chat image in ${mode} mode`, () => {
    let service: Service;
    let projectId: string;
    test.beforeAll(async () => {
      ({ service, projectId } = await startProject({ fakeEngines: true, crewPreview: true, builtUi: true, parentStdin: true }));
      await service.api("GET", "/api/engines/codex/models");
      const bot = {
        face_shape: "squircle", face_color: "#4F8EF7", enabled: true, worktree_isolated: false,
        provider: "codex", model: "fake-big", effort: "medium",
      };
      await service.api("PUT", `/api/crew/projects/${projectId}/profile`, {
        project_id: projectId, state: "ready", stale_reasons: [], default_thread_mode: "team",
        roster: [
          { ...bot, id: "chief", name: "Chief of Staff", role: "architect" },
          { ...bot, id: "builder", name: "Builder", role: "builder" },
        ],
        max_parallel_bots: 4, turn_budget: 20, cleanup_worktrees: true, max_depth: 1, checks: [], detected_stack: [],
      });
    });
    test.afterAll(async () => { await service?.stop(); });

    test("reopens the same question and image after service restart without resending", async ({ browser, page }, info) => {
      const saved = await saveMessage(service, projectId, mode, await chart(page, mode));
      await verify(browser, service, projectId, saved, info, "before");
      await service.restart();
      await verify(browser, service, projectId, saved, info, "after");
    });
  });
}
