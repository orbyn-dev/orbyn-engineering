import { expect, test } from "@playwright/test";

for (const width of [375, 1280]) {
  test(`Since you left returns from exact failure evidence without losing Session state at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 780 });
    await page.goto("/__mock/scenario/invoice-plan?to=/%23/threads/t-done");
    // The saved checkpoint falls inside the first edit. Use the fixture's actual sequence and clock.
    const seq = await page.evaluate(() => new Promise<number>((resolve, reject) => {
      const stream = new EventSource("/api/threads/t-done/events");
      stream.onerror = () => { stream.close(); reject(new Error("Failed to load invoice history")); };
      stream.onmessage = ({ data }) => {
        const wire = JSON.parse(data);
        if (wire.event.type === "RUN_FINISHED") {
          stream.close();
          reject(new Error("First invoice edit missing"));
        } else if (wire.event.type === "TOOL_CALL_START" && wire.event.toolCallId === "date-1") {
          stream.close();
          const key = "orbyn.session-checkpoint.v1:" + JSON.stringify([location.origin, "t-done"]);
          localStorage.setItem(key, JSON.stringify({ seq: wire.seq, timestamp: Date.parse(wire.ts) }));
          resolve(wire.seq);
        }
      };
    }));
    const writes: string[] = [];
    page.on("request", (request) => {
      const path = new URL(request.url()).pathname;
      if (request.method() === "POST" && /^\/api\/(threads|crew)\//.test(path)) writes.push(path);
    });
    if (width === 375) {
      await page.getByRole("button", { name: "Thread menu", exact: true }).click();
      await page.getByRole("menuitem", { name: "Session", exact: true }).click();
    } else await page.getByRole("button", { name: "Session", exact: true }).click();
    const session = page.getByRole("dialog", { name: /.+/ }).filter({ has: page.getByLabel("Session metadata") });
    const recap = session.getByRole("region", { name: "Since you left" });
    await expect(recap.getByText("Failed calls · 2")).toBeVisible();
    const step = session.getByLabel("Step details for Resolve two failed date edits", { exact: true });
    await step.press("Space");
    await expect(step.locator("..")).toHaveJSProperty("open", true);
    const opener = recap.getByRole("button", { name: "Review failed call · Event " + seq, exact: true });
    const body = session.locator(".dialog-body");
    const evidence = page.getByRole("dialog", { name: "Activity evidence", exact: true });
    for (const close of ["Back", "Escape"]) {
      await opener.focus();
      await opener.evaluate((button) => button.scrollIntoView({ block: "start", behavior: "instant" }));
      const scroll = await body.evaluate((el) => el.scrollTop);
      expect(scroll).toBeGreaterThan(0);
      await opener.press("Enter");
      const call = evidence.getByRole("region", { name: "Call evidence" });
      await expect(call).toContainText("The selected date occurs twice.");
      await expect(call).not.toContainText("The export changed after the file was read.");
      await expect(evidence.getByRole("button", { name: /Draft follow-up|Inspect stored item/ })).toHaveCount(0);
      expect(await evidence.locator(".dialog-body").evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
      if (close === "Escape") await page.keyboard.press("Escape");
      else await evidence.getByRole("button", { name: "Back to Session" }).press("Enter");
      await expect(evidence).toBeHidden();
      await expect(opener).toBeFocused();
      await expect(step.locator("..")).toHaveJSProperty("open", true);
      await expect.poll(() => body.evaluate((el) => el.scrollTop)).toBe(scroll);
    }
    expect(writes).toEqual([]);
  });
}
