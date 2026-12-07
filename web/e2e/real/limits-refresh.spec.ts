import { expect, test, type Page } from "@playwright/test";
import { openDetails, startProject, type Service } from "./service";

/**
 * J19's refresh half against the real service, in a real browser: the thread details Limits row.
 *
 * No live engine is used. The Codex engine is the protocol double from startProject({ fakeEngines: true }), so the
 * windows it reports ("5 hours 88% left") are the double's fixture, not an account's.
 *
 * Covered: the card's automatic first read has no force=true query; the row says "Checked just now" and offers
 * Refresh limits; that button sends exactly one more read with force=true and the figures stay. Reopening the same
 * thread's card inside the shared five-minute window sends no further automatic read; a person's refresh then still
 * forces one.
 *
 * Not covered: the window expiring. Watching the automatic re-read after five minutes, or the label aging past
 * "just now", would need a fake clock or a real five-minute wait; this spec uses no page.clock, so it leaves both
 * out. The 30-second failure backoff and a live engine's own report are also not covered.
 */

let service: Service;
let threadId = "";

/** The app's slow reads (web/src/api/lanes.ts): two run at once, and the rest queue behind them. */
const SLOW_READ =
  /^\/api\/(?:limits|usage|pulls|health\/dependencies)(?:\/|$)|^\/api\/(?:engines|projects|threads)\/[^/]+\/(?:models|tools|commands|limits|pulls)(?:\/|$)/;

/**
 * Watches the page's slow reads and resolves once none is left and none has changed for 300 ms.
 * The details card's Limits row shares their two slots: opened while the thread page's own reads
 * (models, or commands once triggered) still hold them, its first read is aborted before it starts
 * and the shared limits store keeps that abort as a failed check, so no Limits row draws. Wait for
 * the page to finish reading what it opened with first, as a person reading the thread does.
 */
function slowReadsSettled(page: Page): () => Promise<void> {
  const inFlight = new Set<unknown>();
  let changedAt = Date.now();
  const isSlow = (request: { url(): string }) => {
    try {
      return SLOW_READ.test(new URL(request.url()).pathname);
    } catch {
      return false;
    }
  };
  page.on("request", (request) => {
    if (!isSlow(request)) return;
    inFlight.add(request);
    changedAt = Date.now();
  });
  const done = (request: unknown) => {
    if (inFlight.delete(request)) changedAt = Date.now();
  };
  page.on("requestfinished", done);
  page.on("requestfailed", done);
  return async () => {
    await expect
      .poll(() => inFlight.size === 0 && Date.now() - changedAt > 300, {
        message: "the page's slow reads settle before the details card reads",
        timeout: 20_000,
      })
      .toBe(true);
  };
}

test.beforeAll(async () => {
  const started = await startProject({ fakeEngines: true });
  service = started.service;
  const engine = started.engines.find((entry) => entry.id === "codex")?.id;
  if (!engine) throw new Error("the protocol double did not register Codex");
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: started.projectId, engine, title: "Limits", model: null, worktree: null, skill_profile: null,
  });
  threadId = thread.id;
});
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1400, height: 900 }));

const isLimits = (url: string) => new URL(url).pathname === `/api/threads/${threadId}/limits`;
const isForced = (url: string) => isLimits(url) && new URL(url).searchParams.get("force") === "true";

/** Every read this page makes for the thread's limits, in order. */
function recordLimits(page: Page): string[] {
  const requests: string[] = [];
  page.on("request", (request) => {
    if (isLimits(request.url())) requests.push(request.url());
  });
  return requests;
}

/**
 * Opens the thread and waits for the engine's models slow read it opens with (#2922 defers
 * `/commands` until `/` is typed or Compact/meter need it), then for the lane to fall quiet before
 * the details card opens and reads limits. Returns the settle check, so a test can wait again after
 * the card's own read and after a refresh.
 */
async function openThread(page: Page): Promise<() => Promise<void>> {
  const settled = slowReadsSettled(page);
  const modelsRead = page.waitForResponse((response) =>
    /\/api\/engines\/[^/]+\/models$/.test(new URL(response.url()).pathname),
  );
  await page.goto(`${service.page}#/threads/${threadId}`);
  await modelsRead;
  await settled();
  return settled;
}

test("the Limits row says when it checked, and Refresh limits forces one read", async ({ page }) => {
  const requests = recordLimits(page);
  const settle = await openThread(page);
  expect(requests, "opening the thread itself reads no limits").toHaveLength(0);

  const first = page.waitForRequest((request) => isLimits(request.url()));
  const details = await openDetails(page);
  const automatic = await first;
  const row = details.locator(".drow").filter({ hasText: "Limits" });
  await expect(row.getByText("5 hours 88% left")).toBeVisible();
  await expect(row.getByText("Checked just now")).toBeVisible();
  await expect(row.getByRole("button", { name: "Refresh limits" })).toBeEnabled();
  expect(new URL(automatic.url()).searchParams.get("force"), "the automatic read is not forced").toBeNull();
  await settle();
  const automaticReads = requests.length;

  const forced = page.waitForResponse((response) => isForced(response.url()));
  await row.getByRole("button", { name: "Refresh limits" }).click();
  await forced;
  await expect(row.getByText("5 hours 88% left")).toBeVisible();
  await expect(row.getByText("Checked just now")).toBeVisible();
  await settle();
  expect(requests, "a person's refresh sends exactly one more read").toHaveLength(automaticReads + 1);
  expect(isForced(requests.at(-1)!), "the new read is forced").toBe(true);
});

test("a card reopened inside five minutes reads nothing more until a person refreshes", async ({ page }) => {
  const requests = recordLimits(page);
  const settle = await openThread(page);
  const details = await openDetails(page);
  const row = details.locator(".drow").filter({ hasText: "Limits" });
  await expect(row.getByText("5 hours 88% left")).toBeVisible();
  await expect(row.getByText("Checked just now")).toBeVisible();
  await settle();
  const automaticReads = requests.length;
  expect(automaticReads, "the first card open reads limits").toBeGreaterThan(0);

  await page.getByRole("button", { name: "Thread menu", exact: true }).click();
  await page.getByRole("menuitem", { name: "Details", exact: true }).click();
  await expect(page.getByRole("dialog", { name: "Thread details" })).toBeHidden();
  await openDetails(page);
  await expect(row.getByText("5 hours 88% left")).toBeVisible();
  await expect(row.getByText("Checked just now")).toBeVisible();
  await settle();
  expect(requests, "the five-minute window answers the reopened card").toHaveLength(automaticReads);

  const forced = page.waitForResponse((response) => isForced(response.url()));
  await row.getByRole("button", { name: "Refresh limits" }).click();
  await forced;
  await settle();
  await expect(row.getByText("5 hours 88% left")).toBeVisible();
  expect(requests, "a person's refresh goes out even inside the window").toHaveLength(automaticReads + 1);
  expect(isForced(requests.at(-1)!), "the person's read is forced").toBe(true);
});
