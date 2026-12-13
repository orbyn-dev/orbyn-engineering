import { expect, test } from "@playwright/test";

for (const { width, enlarged } of [
  { width: 320, enlarged: false },
  { width: 320, enlarged: true },
  { width: 1440, enlarged: false },
]) {
  test.describe(`Team setup at ${width}px, ${enlarged ? "150% text" : "normal text"}`, () => {
    test.use({ viewport: { width, height: 760 }, hasTouch: width === 320, reducedMotion: "reduce" });

    test("keeps the explanation, actions and thread readable together", async ({ page }) => {
      const reason = "provider-unavailable-" + "billing".repeat(8);
      await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({
        welcomeDone: true, foldersNotice: false, projectFolders: true,
      })));
      if (enlarged) {
        await page.route("**/api/crew/projects/p-app/profile", async (route) => {
          const response = await route.fetch();
          await route.fulfill({ response, json: { ...await response.json(), state: "stale", stale_reasons: [reason] } });
        });
      }
      await page.goto("/__mock/scenario/crew?to=/%23/threads/t-done");
      const banner = page.getByRole("status", { name: "Set up team" });
      const setup = banner.getByRole("button", { name: "Set up team" });
      const solo = banner.getByRole("button", { name: "Run Solo once" });
      await expect(banner).toContainText(enlarged ? reason : "Assign your Chief of Staff");
      await page.locator(".composer textarea").first().fill("Keep the invoice date range inclusive.");
      if (enlarged) {
        await banner.evaluate((element) => {
          const style = getComputedStyle(element);
          for (const token of ["--text-small", "--text-meta", "--button-fs"]) {
            element.style.setProperty(token, `${parseFloat(style.getPropertyValue(token)) * 1.5}px`);
          }
        });
      }
      await page.evaluate(async () => { await document.fonts.ready; });
      const boxes = await banner.evaluate((element) => {
        const copy = element.querySelector(".crew-setup-banner-copy")!;
        const actions = element.querySelector(".crew-setup-banner-acts")!;
        const text = copy.getBoundingClientRect();
        const buttons = actions.getBoundingClientRect();
        return {
          overflow: Math.max(element.scrollWidth - element.clientWidth, copy.scrollWidth - copy.clientWidth),
          stacked: buttons.top >= text.bottom,
          aligned: Math.abs(buttons.left - text.left) < 1,
        };
      });
      expect(boxes.overflow).toBeLessThanOrEqual(1);
      expect(boxes.stacked).toBe(width === 320);
      if (width === 320) expect(boxes.aligned).toBe(true);
      const room = await page.locator(".transcript").evaluate((log) => log.clientHeight);
      expect(room).toBeGreaterThan(enlarged ? 40 : 100);
      await setup.press("Tab");
      await expect(solo).toBeFocused();
      // Check that both controls receive input without sending a prompt or starting setup.
      for (const action of [setup, solo]) {
        if (width === 320) await action.tap({ trial: true });
        else await action.click({ trial: true });
      }
    });
  });
}
