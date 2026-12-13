import { expect, test, type Page } from "@playwright/test";
import type { ThreadBotsResponse } from "../src/generated/ThreadBotsResponse";

const thread: ThreadBotsResponse = {
  thread_id: "t-done",
  state: "dispatched",
  bots: [
    {
      thread_id: "t-done", bot_id: "build-a", bot_name: "Ada", role: "builder",
      face_shape: "circle", face_color: "#567abc", state: "executing", status_label: "Building", queue_depth: 0,
    },
    {
      thread_id: "t-done", bot_id: "review-b", bot_name: "Lee", role: "reviewer",
      face_shape: "hex", face_color: "#765abc", state: "queued", status_label: "Queued", queue_depth: 1,
    },
  ],
};

type StreamWindow = Window & {
  channel?: ReadableStreamDefaultController<Uint8Array>;
  reactions: string[];
  current: ThreadBotsResponse;
};

async function openStrip(page: Page) {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.addInitScript((initial) => {
    localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ welcomeDone: true, foldersNotice: false, projectFolders: true }));
    const host = window as unknown as StreamWindow;
    host.current = initial;
    const original = window.fetch;
    window.fetch = async (input, init) => {
      const path = new URL(input instanceof Request ? input.url : String(input), location.href).pathname;
      // Force the supported per-thread SSE fallback and control individual frames.
      if (path === "/api/stream") return new Response(null, { status: 404 });
      if (path === "/api/crew/threads/t-done/bots") return Response.json(host.current);
      if (path !== "/api/crew/threads/t-done/channel/stream") return original(input, init);
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) { host.channel = controller; },
      }), { headers: { "Content-Type": "text/event-stream" } });
    };
    host.reactions = [];
    new MutationObserver((records) => {
      for (const { target } of records) {
        const face = target as HTMLElement;
        const bot = face.closest<HTMLElement>("[data-bot-strip-id]");
        const reaction = face.dataset.reaction;
        if (!bot || (reaction !== "send" && reaction !== "receive")) continue;
        const style = getComputedStyle(face.querySelector(reaction === "send" ? ".bf-eyes" : ".bf-svg")!);
        host.reactions.push([bot.dataset.botStripId, reaction, style.animationName, style.animationDuration, style.animationDelay].join(" "));
      }
    }).observe(document, { subtree: true, attributes: true, attributeFilter: ["data-reaction"] });
  }, thread);
  await page.goto("/__mock/scenario/crew-goals?to=/%23/threads/t-done");
  const strip = page.getByRole("group", { name: "Active bots" });
  await expect(strip.getByRole("button", { name: "Lee · Queued" })).toBeVisible();
  await page.waitForFunction(() => !!(window as unknown as StreamWindow).channel);
  return strip;
}

async function emit(page: Page, kind: "snapshot" | "update", seq: number, task: string, paused = false) {
  const bots = structuredClone(thread.bots);
  bots[0]!.status_label = "Building · " + seq;
  if (paused) Object.assign(bots[1]!, { state: "paused", status_label: "Waiting on you" });
  const event = {
    ...thread, bots, timestamp: new Date(Date.now() + seq * 1000).toISOString(),
    handoff: { task_id: task, sender_bot_id: "build-a", recipient_bot_id: "review-b" },
  };
  await page.evaluate(({ kind, event }) => {
    const host = window as unknown as StreamWindow;
    host.current = { thread_id: event.thread_id, bots: event.bots, state: event.state };
    const frame = "event: " + kind + "\ndata: " + JSON.stringify(event) + "\n\n";
    host.channel!.enqueue(new TextEncoder().encode(frame));
  }, { kind, event });
  await expect(page.locator('[data-bot-strip-id="build-a"]')).toHaveAccessibleName("Ada · Building · " + seq);
  await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
}

const reactions = (page: Page) => page.evaluate(() => (window as unknown as StreamWindow).reactions.slice().sort());

test("one live queue dispatch pairs a glance and delayed nod without changing the recipient status", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const strip = await openStrip(page);
  await emit(page, "snapshot", 1, "historical");
  expect(await reactions(page)).toEqual([]);
  await emit(page, "update", 2, "fresh");
  const pair = ["build-a send bf-send 0.36s 0s", "review-b receive bf-nod 0.36s 0.28s"];
  await expect.poll(() => reactions(page)).toEqual(pair);
  await expect(strip.locator('[data-reaction="send"], [data-reaction="receive"]')).toHaveCount(0);
  await emit(page, "update", 3, "fresh");
  await emit(page, "snapshot", 4, "reconnected");
  expect(await reactions(page)).toEqual(pair);
  await expect(strip.getByRole("button", { name: "Lee · Queued" })).toBeVisible();
});

for (const reason of ["hidden", "reduced motion", "blocked"] as const) {
  test("no partial handoff when recipient is unavailable or motion is suppressed · " + reason, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: reason === "reduced motion" ? "reduce" : "no-preference" });
    const strip = await openStrip(page);
    await emit(page, "snapshot", 1, "historical");
    const recipient = strip.locator('[data-bot-strip-id="review-b"]');
    if (reason === "hidden") await recipient.evaluate((el) => { el.style.display = "none"; });
    await emit(page, "update", 2, "fresh", reason === "blocked");
    if (reason === "hidden") await recipient.evaluate((el) => { el.style.display = ""; });
    await expect(recipient).toHaveAccessibleName(reason === "blocked" ? "Lee · Waiting on you" : "Lee · Queued");
    expect(await reactions(page)).toEqual([]);
  });
}
