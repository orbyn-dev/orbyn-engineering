import { expect, test } from "@playwright/test";
import { journey } from "../../perf/harness";

test("Inbox timing waits for the reply in the active transcript", async ({ page }) => {
  await page.setContent(`
    <button>Open thread</button>
    <aside>Reply 24</aside>
    <section hidden inert><div class="transcript">Reply 24</div></section>
    <main><div class="transcript">Loading</div></main>
  `);
  let beforeReply = 0;
  const timing = await journey(page, async () => {
    beforeReply = await page.evaluate(async () => {
      document.dispatchEvent(new PointerEvent("pointerdown"));
      const start = performance.now();
      document.querySelector("button")!.hidden = true;
      for (let frame = 0; frame < 5; frame++) {
        await new Promise(requestAnimationFrame);
      }
      const elapsed = performance.now() - start;
      document.querySelector("main .transcript")!.textContent = "Reply 24";
      return elapsed;
    });
  }, { selectors: [".transcript"], anyText: ["Reply 24"], feedbackSelector: "button" });

  expect(timing.feedback_ms).toBeLessThan(beforeReply);
  expect(timing.page_ms).toBeGreaterThanOrEqual(beforeReply);
});
