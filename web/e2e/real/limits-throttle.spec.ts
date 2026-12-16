import { expect, test, type Page } from "@playwright/test";
import { openDetails, startProject, type Service } from "./service";

/**
 * J19's clock half against the real service, in a real browser, with Playwright's page.clock: the thread details
 * Limits row. Requests are counted as the page sends them to the real service's limits route.
 *
 * No live engine is used: the Codex engine is the protocol double (startProject({ fakeEngines: true })).
 * Where a check must fail, the browser's own request to the real route is aborted (as usage-freshness.spec.ts does);
 * no response body is invented.
 *
 * Covered: the five-minute window expiring (a reopened card reads inside 4 min: no; after 5 min: one automatic read,
 * no force); the app coming back into focus reads only once the answer is older than the window; the label counting
 * up on the shared 30 s clock and not moving while the page is hidden, catching up on return; the 30 s backoff after
 * a failed automatic read, then the next read going out; waking after the window expires with a failing automatic read
 * keeping the old figures and showing no alert, then a manual refresh recovering; a failed manual refresh (force=true)
 * keeping the figures, naming the button Try again, and a retry recovering.
 *
 * Not covered: the Usage page and /usage-limits panel (same store and clock, only this row is driven), and a live
 * engine's own report.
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
test.beforeEach(async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.clock.install({ time: new Date() });
});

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

const MIN = 60_000;
const LIMITS_ROUTE = "**/api/threads/*/limits**";

/** Opens the thread, then the details card; returns the Limits row once its figures show. */
async function openRow(page: Page, settle: () => Promise<void>) {
  const details = await openDetails(page);
  const row = details.locator(".drow").filter({ hasText: "Limits" });
  await expect(row.getByText("5 hours 88% left")).toBeVisible();
  await settle();
  return row;
}

/** Closes and reopens the details card, as a person does; the row remounts and asks the store. */
async function reopen(page: Page, settle: () => Promise<void>) {
  // The thread menu always opens Details. Leaving its Activity section unmounts the row.
  const sections = page.getByRole("group", { name: "Activity section" });
  await sections.getByRole("button", { name: "Events", exact: true }).click();
  await expect(page.getByRole("group", { name: "Thread details" })).toHaveCount(0);
  const row = await openRow(page, settle);
  await settle();
  return row;
}

/** The app coming back into focus: what the shared refresh hears as AWAKE, held 200 ms before it runs. */
async function focusApp(page: Page) {
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await page.clock.runFor(300);
}

/** Switches the page's visibility state so both the age clock and wake refresh observe hide/show transitions. */
async function setVisibility(page: Page, hidden: boolean) {
  await page.evaluate((nextHidden) => {
    Object.defineProperty(document, "hidden", { configurable: true, get: () => nextHidden });
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      get: () => (nextHidden ? "hidden" : "visible"),
    });
    document.dispatchEvent(new Event("visibilitychange"));
  }, hidden);
}

test("a reopened card reads nothing inside five minutes and one automatic read after", async ({ page }) => {
  const requests = recordLimits(page);
  const settle = await openThread(page);
  await openRow(page, settle);
  expect(requests, "the first card open reads once").toHaveLength(1);
  expect(new URL(requests[0]!).searchParams.get("force"), "automatic").toBeNull();

  await page.clock.runFor(4 * MIN);
  await reopen(page, settle);
  expect(requests, "4 minutes in, the shared answer is still fresh").toHaveLength(1);

  await page.clock.runFor(MIN + 10_000);
  const row = await reopen(page, settle);
  await expect(row.getByText("Checked just now")).toBeVisible();
  expect(requests, "past five minutes the reopened card reads once").toHaveLength(2);
  expect(isForced(requests[1]!), "that read is automatic, not forced").toBe(false);
});

test("coming back into focus reads only once the answer is older than five minutes", async ({ page }) => {
  const requests = recordLimits(page);
  const settle = await openThread(page);
  const row = await openRow(page, settle);
  expect(requests).toHaveLength(1);

  await page.clock.runFor(2 * MIN);
  await focusApp(page);
  await settle();
  expect(requests, "a focus at 2 minutes asks for nothing").toHaveLength(1);

  await page.clock.runFor(3 * MIN + 10_000);
  await focusApp(page);
  await expect.poll(() => requests.length).toBe(2);
  await settle();
  expect(isForced(requests[1]!), "the focus read is automatic").toBe(false);
  await expect(row.getByText("Checked just now")).toBeVisible();
});

test("the label counts on the 30 s clock, stands still while hidden and catches up on return", async ({ page }) => {
  const requests = recordLimits(page);
  const settle = await openThread(page);
  const row = await openRow(page, settle);
  await expect(row.getByText("Checked just now")).toBeVisible();

  await page.clock.runFor(30_000);
  await expect(row.getByText("Checked just now"), "30 s is still under a minute").toBeVisible();
  await page.clock.runFor(2 * MIN);
  await expect(row.getByText("Checked 2 min ago")).toBeVisible();

  await page.evaluate(() => {
    Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await page.clock.runFor(100_000);
  await expect(row.getByText("Checked 2 min ago"), "the clock does not tick while hidden").toBeVisible();

  await page.evaluate(() => {
    Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "visible" });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await expect(row.getByText("Checked 4 min ago")).toBeVisible();
  await settle();
  expect(requests, "about 4 minutes in, still no second read").toHaveLength(1);
});

test("a failed automatic read waits 30 s, then asks again; the figures stay", async ({ page }) => {
  const requests = recordLimits(page);
  const settle = await openThread(page);
  const row = await openRow(page, settle);
  expect(requests).toHaveLength(1);

  await page.clock.runFor(5 * MIN + 10_000);
  await page.route(LIMITS_ROUTE, (route) => route.abort("failed"));
  await focusApp(page);
  await expect.poll(() => requests.length).toBe(2);
  await expect(row.getByText("5 hours 88% left"), "a failed automatic check keeps the last figures").toBeVisible();

  await page.clock.runFor(10_000);
  await focusApp(page);
  await settle();
  expect(requests, "10 s after the failure nothing is asked").toHaveLength(2);

  await page.clock.runFor(21_000);
  await focusApp(page);
  await expect.poll(() => requests.length, { message: "past 30 s the next automatic read goes out" }).toBe(3);
  expect(isForced(requests[2]!), "still automatic").toBe(false);

  await page.unroute(LIMITS_ROUTE);
  await page.clock.runFor(31_000);
  await focusApp(page);
  await expect.poll(() => requests.length).toBe(4);
  await settle();
  await expect(row.getByText("Checked just now")).toBeVisible();
});

test("a failed manual refresh keeps the figures, reads Try again, and a retry recovers", async ({ page }) => {
  const requests = recordLimits(page);
  const settle = await openThread(page);
  const row = await openRow(page, settle);
  await page.route(LIMITS_ROUTE, (route) => route.abort("failed"));
  await row.getByRole("button", { name: "Refresh limits" }).click();
  await expect.poll(() => requests.length).toBe(2);
  expect(isForced(requests[1]!), "the person's read is forced").toBe(true);
  await expect(row.getByRole("alert")).toContainText("Couldn\u2019t check limits");
  await expect(row.getByText("5 hours 88% left")).toBeVisible();

  await page.unroute(LIMITS_ROUTE);
  await row.getByRole("button", { name: "Try again" }).click();
  await expect.poll(() => requests.length, { message: "a forced retry skips the backoff" }).toBe(3);
  expect(isForced(requests[2]!)).toBe(true);
  await expect(row.getByRole("alert")).toHaveCount(0);
  await expect(row.getByRole("button", { name: "Refresh limits" })).toBeEnabled();
  await expect(row.getByText("Checked just now")).toBeVisible();
});

test("waking after five minutes with a failing read keeps the old figures and shows no alert", async ({ page }) => {
  const requests = recordLimits(page);
  const settle = await openThread(page);
  const row = await openRow(page, settle);
  expect(requests).toHaveLength(1);
  await expect(row.getByText("Checked just now")).toBeVisible();

  await setVisibility(page, true);
  await page.clock.runFor(5 * MIN + 10_000);
  expect(requests, "staying hidden across the five-minute boundary sends nothing").toHaveLength(1);
  await expect(row.getByText("Checked just now"), "the label stays paused while hidden").toBeVisible();

  await page.route(LIMITS_ROUTE, (route) => route.abort("failed"));
  await setVisibility(page, false);
  await focusApp(page);
  await expect.poll(() => requests.length).toBe(2);
  expect(isForced(requests[1]!), "the wake read is automatic, not forced").toBe(false);
  await settle();

  await expect(row.getByText("5 hours 88% left"), "the store hands back the old figures").toBeVisible();
  await expect(row.getByRole("alert"), "a failing automatic wake read shows no alert").toHaveCount(0);
  await expect(row.getByRole("button", { name: "Refresh limits" })).toBeEnabled();
  await expect(row.getByRole("button", { name: "Try again" })).toHaveCount(0);
  await expect(row.getByText("Checked 5 min ago"), "the label catches up to the last good answer").toBeVisible();

  await page.unroute(LIMITS_ROUTE);
  await row.getByRole("button", { name: "Refresh limits" }).click();
  await expect.poll(() => requests.length, { message: "a manual refresh skips the backoff" }).toBe(3);
  expect(isForced(requests[2]!)).toBe(true);
  await settle();
  await expect(row.getByText("5 hours 88% left")).toBeVisible();
  await expect(row.getByRole("alert")).toHaveCount(0);
  await expect(row.getByText("Checked just now")).toBeVisible();
});
