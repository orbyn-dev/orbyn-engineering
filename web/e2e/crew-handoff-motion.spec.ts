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

async function openDelegation(page: Page, initial = thread, width = 1440) {
  await page.setViewportSize({ width, height: 900 });
  await page.addInitScript((initial) => {
    localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ welcomeDone: true, foldersNotice: false, projectFolders: true }));
    const host = window as unknown as StreamWindow;
    host.current = initial;
    const original = window.fetch;
    window.fetch = async (input, init) => {
      const path = new URL(input instanceof Request ? input.url : String(input), location.href).pathname;
      // The dev server shares its scenario across workers. Keep the capability
      // coupled to this page's thread fixture even if another worker resets it.
      if (path === "/api/info") {
        const response = await original(input, init);
        if (!response.ok) return response;
        return Response.json({ ...await response.json(), crew_preview: true });
      }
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
    if (!bot || reaction !== "handoff") continue;
    const head = getComputedStyle(face.querySelector(".bf-head")!);
    const eyes = getComputedStyle(face.querySelector(".bf-eyes")!);
    host.reactions.push([
      bot.dataset.botStripId, reaction, face.dataset.reactionSide, face.dataset.reactionDirection,
      head.animationName, head.animationDuration, eyes.animationName,
    ].join(" "));
      }
    }).observe(document, { subtree: true, attributes: true, attributeFilter: ["data-reaction"] });
  }, initial);
  await page.goto("/__mock/scenario/crew-goals?to=/%23/threads/t-done");
  const card = page.getByRole("region", { name: "Delegated bots" });
  const disclosure = card.getByRole("button", { name: /^Ada · Building/ });
  await expect(disclosure).toHaveAttribute("aria-expanded", "false");
  await expect(card.getByRole("button", { name: /^Open Lee session/ })).toHaveCount(0);
  await disclosure.click();
  await expect(disclosure).toHaveAttribute("aria-expanded", "true");
  await expect(card.getByRole("button", { name: "Open Lee session · " + initial.bots[1]!.status_label, exact: true })).toBeVisible();
  await page.waitForFunction(() => !!(window as unknown as StreamWindow).channel);
  return card;
}

async function emit(page: Page, kind: "snapshot" | "update", seq: number, task: string, paused = false, initial = thread) {
  const bots = structuredClone(initial.bots);
  bots[0]!.status_label = "Building · " + seq;
  if (paused) Object.assign(bots[1]!, { state: "paused", status_label: "Waiting on you" });
  const event = {
    ...initial, bots, timestamp: new Date(Date.now() + seq * 1000).toISOString(),
    handoff: { task_id: task, sender_bot_id: "build-a", recipient_bot_id: "review-b" },
  };
  await page.evaluate(({ kind, event }) => {
    const host = window as unknown as StreamWindow;
    host.current = { thread_id: event.thread_id, bots: event.bots, state: event.state };
    const frame = "event: " + kind + "\ndata: " + JSON.stringify(event) + "\n\n";
    host.channel!.enqueue(new TextEncoder().encode(frame));
  }, { kind, event });
  await expect(page.locator('[data-bot-strip-id="build-a"]')).toHaveAccessibleName("Open Ada session · Building · " + seq);
  await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
}

const reactions = (page: Page) => page.evaluate(() => (window as unknown as StreamWindow).reactions.slice().sort());

test("one live queue dispatch pairs a glance and perk-up without changing the recipient status", async ({ page }, info) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const card = await openDelegation(page);
  await emit(page, "snapshot", 1, "historical");
  expect(await reactions(page)).toEqual([]);
  const builder = card.getByRole("button", { name: /^Open Ada session/ }).locator(".bb-head");
  await expect(builder).toHaveCSS("animation-name", "bb-hop");
  await expect(builder).not.toHaveCSS("animation-duration", "0s");
  await expect(builder).toHaveCSS("animation-delay", "0.4s");
  await expect(card.locator("[data-bot-strip-id] .bf-root")).toHaveCount(2);
  const layout = () => card.evaluate((node) => ({
    rows: Array.from(node.querySelectorAll("[data-bot-strip-id]"), (row) => {
      const rect = row.getBoundingClientRect();
      return [row.getAttribute("data-bot-strip-id"), Math.round(rect.x), Math.round(rect.y), Math.round(rect.width), Math.round(rect.height)];
    }),
    scrollX: window.scrollX,
    scrollY: window.scrollY,
    scrollWidth: document.documentElement.scrollWidth,
    cardScroll: node.scrollTop,
  }));
  const before = await layout();
  await card.screenshot({ path: info.outputPath("crew-handoff.png") });
  await emit(page, "update", 2, "fresh");
  const pair = [
    "build-a handoff sender down bf-rx-handoff-send-down 0.42s bf-rx-handoff-send-down-eyes",
    "review-b handoff recipient down bf-rx-handoff-receive 0.42s bf-rx-handoff-receive-eyes",
  ];
  await expect.poll(() => reactions(page)).toEqual(pair);
  expect(await layout()).toEqual(before);
  await expect(card.locator('[data-reaction="handoff"], [data-reaction-side], [data-reaction-direction]')).toHaveCount(0);
  await emit(page, "update", 3, "fresh");
  await emit(page, "snapshot", 4, "reconnected");
  expect(await reactions(page)).toEqual(pair);
  await expect(card.getByRole("button", { name: "Open Lee session · Queued" })).toBeVisible();
});

for (const reason of ["hidden", "reduced motion", "blocked"] as const) {
  test("no partial handoff when recipient is unavailable or motion is suppressed · " + reason, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: reason === "reduced motion" ? "reduce" : "no-preference" });
    const card = await openDelegation(page);
    await emit(page, "snapshot", 1, "historical");
    const recipient = card.locator('[data-bot-strip-id="review-b"]');
    if (reason === "hidden") await recipient.evaluate((el) => { el.style.display = "none"; });
    await emit(page, "update", 2, "fresh", reason === "blocked");
    if (reason === "hidden") await recipient.evaluate((el) => { el.style.display = ""; });
    await expect(recipient).toHaveAccessibleName(reason === "blocked" ? "Open Lee session · Waiting on you" : "Open Lee session · Queued");
    expect(await reactions(page)).toEqual([]);
  });
}

const busyCrew: ThreadBotsResponse = {
  ...thread,
  bots: [
    thread.bots[0]!,
    { ...thread.bots[1]!, state: "executing", status_label: "Reviewing", queue_depth: 0 },
    ...([
      ["design-c", "Sasha", "designer", "Checking layout"],
      ["test-d", "Min", "tester", "Testing"],
      ["research-e", "Robin", "researcher", "Reading"],
      ["arch-f", "Noor", "architect", "Planning"],
      ["build-g", "Eli", "builder", "Editing"],
      ["review-h", "Sam", "reviewer", "Checking accessibility"],
    ] as const).map(([bot_id, bot_name, role, status_label]) => ({
      ...thread.bots[0]!, bot_id, bot_name, role, status_label,
    })),
  ],
};

for (const width of [390, 1440]) {
  test(`eight workers keep their faces and accessible states at ${width}px when motion changes`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "no-preference" });
    const card = await openDelegation(page, busyCrew, width);
    const faces = card.locator("[data-bot-strip-id] .bf-root");
    const disclosure = card.getByRole("button", { name: /^Ada · Building/ });
    await expect(disclosure).toHaveAccessibleName("Ada · Building · 8 working");
    await expect(faces).toHaveCount(8);
    for (const bot of busyCrew.bots) {
      const row = card.getByRole("button", { name: `Open ${bot.bot_name} session · ${bot.status_label}`, exact: true });
      await expect(row.locator(".bf-root")).toBeVisible();
      await expect(row.locator(".bf-root")).toHaveAttribute("data-state", "working");
    }
    const checkWidth = async () => {
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
      expect(await card.evaluate(node => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
    };
    await checkWidth();
    // Opening the worker list can move the transcript after the first scroll.
    // An offscreen face correctly pauses, so measure motion with Ada in view.
    const primary = card.locator('[data-bot-strip-id="build-a"] .bf-root');
    const expectMotion = (expected: string[]) => expect(async () => {
      await primary.scrollIntoViewIfNeeded();
      await expect(primary).toBeInViewport({ ratio: 0.9, timeout: 500 });
      const motion = await faces.evaluateAll(nodes => ({
        offscreen: nodes.some(node => node.closest("[data-bot-strip-id]")?.getAttribute("data-bot-strip-id") === "build-a" && node.hasAttribute("data-offscreen")),
        moving: nodes.filter(node => node.getAnimations({ subtree: true }).some(animation => animation.playState === "running"))
          .map(node => node.closest("[data-bot-strip-id]")?.getAttribute("data-bot-strip-id")),
      }));
      expect(motion).toEqual({ offscreen: false, moving: expected });
    }).toPass({ timeout: 10_000 });
    await expectMotion(["build-a"]);
    await emit(page, "snapshot", 1, "historical", false, busyCrew);
    await emit(page, "update", 2, "paused", true, busyCrew);
    await expect(disclosure).toHaveAccessibleName("Ada · Building · 2 · 7 working · 1 needs you");
    const waiting = card.getByRole("button", { name: "Open Lee session · Waiting on you", exact: true });
    await expect(waiting.locator(".bf-root")).toHaveAttribute("data-state", "waiting");
    await expect(faces).toHaveCount(8);
    await checkWidth();

    await page.emulateMedia({ reducedMotion: "reduce" });
    await emit(page, "update", 3, "resumed", false, busyCrew);
    await expect(disclosure).toHaveAccessibleName("Ada · Building · 3 · 8 working");
    await expect(card.getByRole("button", { name: "Open Lee session · Reviewing", exact: true }).locator(".bf-root"))
      .toHaveAttribute("data-state", "working");
    await expect(faces).toHaveCount(8);
    await expectMotion([]);
    expect(await reactions(page)).toEqual([]);
    await checkWidth();
  });
}
