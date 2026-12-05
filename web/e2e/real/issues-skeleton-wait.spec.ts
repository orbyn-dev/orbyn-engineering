import { expect, test, type Page } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * F68: the wait before the Issues loading skeleton, in a real browser against a real `orbynd` with `ORBYN_ISSUES=1` and a stand-in
 * `gh`. The list and the detail draw their skeleton only once a read has been loading for 400 ms (`useWaited`, `MOTION.wait`), so
 * a fast read never flashes one.
 *
 * Only coarse behaviour is asserted, none of it can fail because the box is slow:
 * - a read held for 3 s draws no skeleton at the start and does draw one while it is still held, and the skeleton then goes and
 *   the real rows take its place; the page itself timestamps the request and the first skeleton, and the gap must be at least
 *   300 ms (a load can only lengthen it). No upper bound and no exact 400 is asserted;
 * - a read the service answers quickly never draws a skeleton: if the answer took 300 ms or less (measured in the page) no
 *   skeleton may have appeared; an attempt that happened to be slow is repeated and decides nothing.
 *
 * The held read is the browser delaying the request and then continuing it unchanged to the real service; no answer is invented.
 */

test.setTimeout(120_000);

const WINDOW = { width: 1500, height: 1000 };
const HOLD_MS = 3_000;

declare global {
  interface Window {
    __wait?: { firstSkeleton: number | null; firstContent: number | null };
  }
}

let service: Service;

test.beforeAll(async () => {
  ({ service } = await startProject({ forge: true, issues: true }));
  await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
});
test.afterAll(() => service.stop());
test.beforeEach(async ({ page }) => {
  await page.setViewportSize(WINDOW);
  // The page timestamps the first skeleton and the first real content on its own clock.
  await page.addInitScript(() => {
    const seen = { firstSkeleton: null as number | null, firstContent: null as number | null };
    window.__wait = seen;
    new MutationObserver(() => {
      const now = performance.now();
      if (seen.firstSkeleton === null && document.querySelector(".iss-skel, .iss-detail-skel")) seen.firstSkeleton = now;
      if (seen.firstContent === null && document.querySelector(".iss-rows > li, .iss-detail .iss-body")) seen.firstContent = now;
    }).observe(document, { subtree: true, childList: true });
  });
});

/** When the page started the first read of this path, on the page's clock. */
const requestStart = (page: Page, path: string) =>
  page.evaluate((target) => {
    const entry = performance.getEntriesByType("resource").find((one) => new URL(one.name).pathname === target);
    return entry ? entry.startTime : null;
  }, path);

const held = (page: Page, path: string) =>
  page.route(/\/api\/issues(\/item)?\?/, async (route) => {
    if (new URL(route.request().url()).pathname === path) await new Promise((done) => setTimeout(done, HOLD_MS));
    await route.continue();
  });

test("a list read held for 3 s draws no skeleton at the start, draws one while still held, and the rows then replace it", async ({ page }) => {
  await held(page, "/api/issues");
  await page.goto(`${service.page}#/issues`);
  await expect(page.getByRole("heading", { name: "Issues", exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(page.locator(".iss-table")).toHaveAttribute("aria-busy", "true");
  // Still held: the skeleton is there, and there are no rows yet.
  await expect(page.locator(".iss-skel > li").first()).toBeVisible({ timeout: 2_500 });
  await expect(page.locator(".iss-rows > li")).toHaveCount(0);
  await expect(page.locator(".iss-rows > li")).toHaveCount(2, { timeout: 30_000 });
  await expect(page.locator(".iss-skel")).toHaveCount(0);

  const seen = await page.evaluate(() => window.__wait!);
  const started = await requestStart(page, "/api/issues");
  expect(started, "the page's own list request was timed").not.toBeNull();
  expect(seen.firstSkeleton, "a skeleton was drawn").not.toBeNull();
  // The skeleton came after the wait, not with the request.
  expect(seen.firstSkeleton! - started!).toBeGreaterThanOrEqual(300);
  // And it was replaced by content once the held answer came.
  expect(seen.firstContent!).toBeGreaterThan(seen.firstSkeleton!);
});

test("an issue read held for 3 s waits before its skeleton, draws one while still held, and the issue then replaces it", async ({ page }) => {
  await held(page, "/api/issues/item");
  await page.goto(`${service.page}#/issues/github/o%2Fr/7`);
  await expect(page.locator(".iss-detail-skel")).toBeVisible({ timeout: 2_500 });
  await expect(page.getByRole("heading", { name: "Retry the queue", exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(page.locator(".iss-detail-skel")).toHaveCount(0);

  const seen = await page.evaluate(() => window.__wait!);
  const started = await requestStart(page, "/api/issues/item");
  expect(started, "the page's own issue request was timed").not.toBeNull();
  expect(seen.firstSkeleton).not.toBeNull();
  expect(seen.firstSkeleton! - started!).toBeGreaterThanOrEqual(300);
});

test("a quick answer never draws a skeleton", async ({ page }) => {
  // Repeat until one attempt was quick enough to decide anything; a slow one (a loaded box) proves nothing either way.
  let decided = 0;
  for (let attempt = 0; attempt < 6 && decided < 2; attempt += 1) {
    const fresh = await page.context().newPage();
    await fresh.setViewportSize(WINDOW);
    await fresh.addInitScript(() => {
      const seen = { firstSkeleton: null as number | null, firstContent: null as number | null };
      window.__wait = seen;
      new MutationObserver(() => {
        const now = performance.now();
        if (seen.firstSkeleton === null && document.querySelector(".iss-skel, .iss-detail-skel")) seen.firstSkeleton = now;
        if (seen.firstContent === null && document.querySelector(".iss-rows > li, .iss-detail .iss-body")) seen.firstContent = now;
      }).observe(document, { subtree: true, childList: true });
    });
    const target = attempt % 2 === 0 ? { hash: "#/issues", path: "/api/issues", ready: ".iss-rows > li" } : { hash: "#/issues/github/o%2Fr/7", path: "/api/issues/item", ready: ".iss-detail .iss-body" };
    await fresh.goto(`${service.page}${target.hash}`);
    await expect(fresh.locator(target.ready).first()).toBeVisible({ timeout: 30_000 });
    const seen = await fresh.evaluate(() => window.__wait!);
    const started = await requestStart(fresh, target.path);
    await fresh.close();
    if (started === null || seen.firstContent === null) continue;
    const took = seen.firstContent - started;
    if (took <= 300) {
      decided += 1;
      expect(seen.firstSkeleton, `an answer that landed ${Math.round(took)} ms after its request drew a skeleton`).toBeNull();
    }
  }
  expect(decided, "at least one read was quick enough to decide").toBeGreaterThan(0);
});
