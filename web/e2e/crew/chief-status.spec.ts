import { expect, test } from "@playwright/test";

const message = "Internal error: Free usage limit reached. Connect a provider or subscribe to OpenCode Go to keep going, or switch models.";

// A cold dev server loads Crew and the thread workspace in separate chunks.
test.setTimeout(90_000);

test.beforeEach(async ({ page }) => {
  await page.addInitScript((message) => {
    localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ welcomeDone: true, foldersNotice: false, panelOpen: false }));
    const original = window.fetch;
    window.fetch = async (input, init) => {
      const path = new URL(input instanceof Request ? input.url : String(input), location.href).pathname;
      if (path === "/api/info") return Response.json({ ...await (await original(input, init)).json(), crew_preview: true });
      if (path === "/api/stream") return new Response(null, { status: 404 });
      if (path === "/api/crew/threads/t-done/channel/stream") return new Response(new ReadableStream(), { headers: { "Content-Type": "text/event-stream" } });
      if (path === "/api/crew/threads/t-done/bots") return Response.json({
        thread_id: "t-done", state: "idle", bots: [{
          thread_id: "t-done", bot_id: "researcher", bot_name: "Researcher", role: "researcher",
          face_shape: "circle", face_color: "#7859ae", state: "dormant", status_label: "Failed",
          queue_depth: 0, last_error: message, worker_thread_id: "worker",
        }],
      });
      const response = await original(input, init);
      if (!response.ok || !["/api/threads", "/api/threads/t-done"].includes(path)) return response;
      const value = await response.json();
      for (const thread of Array.isArray(value) ? value : [value]) {
        if (thread?.id === "t-done") { thread.updated_at = "2099-01-01T00:00:00Z"; thread.lifecycle = { ...thread.lifecycle,
          limit: { message, stopped_at: thread.updated_at, resets_at: null, resume_at: null },
        }; }
      }
      return Response.json(value, { status: response.status });
    };
  }, message);
});

test("one failed worker has one fixed face, one reason and a path to its evidence", async ({ page }) => {
  await page.goto("/__mock/scenario/crew-goals?to=/%23/crew/activity?project=p-app");
  const row = page.getByRole("listitem").filter({ has: page.getByRole("button", { name: "Open evidence for Researcher" }) });
  await expect(row).toHaveCount(1, { timeout: 60_000 });
  await expect(row.getByText("Failed", { exact: true })).toHaveCount(1);
  await expect(row.getByText(/Free usage limit reached/)).toHaveCount(1);
  await expect(row).not.toContainText("Internal error");
  await expect(row.getByRole("link", { name: "Change model" })).toBeVisible();
  const face = row.locator(".bf-root");
  await expect(face).toHaveCount(1);
  for (const width of [1280, 800, 390]) {
    await page.setViewportSize({ width, height: 800 });
    await expect(face).toBeVisible();
    await expect.poll(() => face.evaluate((el) => [el.clientWidth, el.clientHeight])).toEqual([34, 34]);
    await expect(face.locator("svg")).toHaveAttribute("width", "28");
    expect(await row.evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true);
  }
});

test("a usage notice stays aligned with the composer at desktop and phone widths", async ({ page }) => {
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  const banner = page.getByRole("group", { name: "Limited" });
  await expect(banner.getByRole("button", { name: "Resume" })).toBeVisible({ timeout: 60_000 });
  await expect(banner).toContainText("Free usage limit reached. Switch models or connect a provider.");
  await expect(banner).not.toContainText("Internal error");
  const log = page.getByRole("log", { name: "Thread messages" });
  await expect(log.locator(".msg-assistant").first()).toBeVisible();
  await page.evaluate(async () => { await document.fonts.ready; });
  for (const width of [1280, 800, 600, 599, 390, 320]) {
    await page.setViewportSize({ width, height: 800 });
    await expect.poll(() => banner.evaluate((el) => {
      const panel = el.getBoundingClientRect();
      const box = document.querySelector(".composer-box")!.getBoundingClientRect();
      return Math.max(Math.abs(panel.left - box.left), Math.abs(panel.right - box.right));
    })).toBeLessThan(2);
    if (width < 600) {
      const box = await banner.boundingBox();
      expect(box?.x).toBeCloseTo(8, 0);
      expect(box?.width).toBeCloseTo(width - 16, 0);
    }
    expect(await banner.evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true);
    await expect.poll(() => log.evaluate((el) => el.scrollHeight - el.clientHeight)).toBeGreaterThan(80);
    await log.evaluate((node) => { node.scrollTop = 0; });
    const jump = page.getByRole("button", { name: "Jump to latest" });
    await expect(jump).toBeVisible();
    expect(await jump.evaluate((el) => {
      const button = el.getBoundingClientRect();
      const notice = document.querySelector(".thread-limit")!.getBoundingClientRect();
      return button.bottom <= notice.top && el.scrollWidth <= el.clientWidth && el.scrollHeight <= el.clientHeight;
    })).toBe(true);
    await jump.click();
    await expect(jump).toBeHidden();
  }
});
