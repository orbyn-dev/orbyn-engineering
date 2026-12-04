import { expect, test } from "@playwright/test";
import { send, startProject, threadIdOf, type Service } from "./service";

/**
 * The chat stays stuck to the bottom while a run streams, on a slow machine. The page's CPU is throttled 6x through the
 * DevTools protocol, so each streamed tick lands while the last one is still being laid out. A sampler inside the page
 * (not Playwright polling, which the throttle would also slow) records the chat's distance from its bottom every 100 ms
 * from before the send until the page has folded the finished turn, and the spec reads the samples afterwards: while the chat
 * had any overflow, no sample is 80 px or more from the bottom, and enough of them overflowed to show the run really scrolled. A finished turn
 * folds and leaves nothing to scroll, so samples with no overflow are not counted. Not asserted: wheeling a panel
 * (`panels.spec.ts`), a person scrolling up on purpose, or a throttle other than 6x.
 */
let service: Service;
let projectId = "";

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ scenes: true }));
});
test.afterAll(async () => { await service?.stop(); });

test("the chat stays within 80 px of its bottom while a streamed run lands on a CPU throttled 6x", async ({ page }) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1500, height: 520 });
  await page.goto(`${service.page}#/new/${projectId}`);
  await page.evaluate(() => {
    const seen: { gap: number; room: number }[] = [];
    (window as unknown as { __pin: typeof seen }).__pin = seen;
    setInterval(() => {
      const log = document.querySelector('[role="log"][aria-label="Thread messages"]');
      if (log) seen.push({ gap: log.scrollHeight - log.scrollTop - log.clientHeight, room: log.scrollHeight - log.clientHeight });
    }, 100);
  });
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 6 });
  await send(page, "[scene:stream]");
  await expect(page).toHaveURL(/#\/threads\//);
  // The run lasts about 16 s of the service's own pacing; `settled` waits 15 s, which a throttled start can outlast.
  const id = threadIdOf(page);
  await expect
    .poll(async () => (await service.api<{ active_run: unknown }>("GET", `/api/threads/${id}`)).active_run, { timeout: 60_000 })
    .toBeNull();
  // The service ending the run is not the page rendering its last update: the turn folds to "Worked for …" once the page has it.
  await expect(page.getByRole("button", { name: /^Worked for/ })).toBeVisible({ timeout: 60_000 });
  await page.waitForTimeout(500);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 1 });
  const seen = await page.evaluate(() => (window as unknown as { __pin: { gap: number; room: number }[] }).__pin);
  const scrolled = seen.filter((sample) => sample.room > 400);
  const overflowing = seen.filter((sample) => sample.room > 0);
  // A throttled page runs its timers late, so only a handful of samples may land while the chat has overflowed.
  expect(scrolled.length).toBeGreaterThan(5);
  expect(Math.max(...overflowing.map((sample) => sample.gap))).toBeLessThan(80);
});
