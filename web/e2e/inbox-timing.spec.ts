import { expect, test } from "@playwright/test";
import { journey } from "../perf/harness";

test("Inbox timing waits for the reply in the active transcript", async ({ page }) => {
  await page.setContent(`
    <aside>Reply 24</aside>
    <section hidden inert><div class="transcript">Reply 24</div></section>
    <main><div class="transcript">Loading</div></main>
  `);
  let beforeReply = 0;
  const timing = await journey(page, async () => {
    beforeReply = await page.evaluate(async () => {
      const start = performance.now();
      for (let frame = 0; frame < 5; frame++) {
        await new Promise(requestAnimationFrame);
      }
      const elapsed = performance.now() - start;
      document.querySelector("main .transcript")!.textContent = "Reply 24";
      return elapsed;
    });
  }, { selectors: [".transcript"], anyText: ["Reply 24"], pointer: false });

  expect(timing.page_ms).toBeGreaterThanOrEqual(beforeReply);
});
