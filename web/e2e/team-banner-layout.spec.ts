import { expect, test } from "@playwright/test";

for (const { width, enlarged } of [
  { width: 320, enlarged: false },
  { width: 320, enlarged: true },
  { width: 1440, enlarged: false },
]) {
  test.describe(`Chief of Staff setup at ${width}px, ${enlarged ? "150% text" : "normal text"}`, () => {
    test.use({ viewport: { width, height: 760 }, hasTouch: width === 320, reducedMotion: "reduce" });

    test("keeps the explanation, actions and thread readable together", async ({ page }) => {
      const reason = "provider-unavailable-" + "billing".repeat(8);
      await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({
        welcomeDone: true, foldersNotice: false, projectFolders: true,
      })));
      {
        await page.route("**/api/crew/projects/p-app/profile", async (route) => {
          const response = await route.fetch();
          await route.fulfill({ response, json: { ...await response.json(), state: "stale", stale_reasons: [enlarged ? reason : "Provider unavailable"] } });
        });
      }
      await page.goto("/__mock/scenario/crew?to=/%23/threads/t-done");
      const banner = page.getByRole("status", { name: "Chief of Staff settings" });
      const setup = banner.getByRole("button", { name: "Chief of Staff settings" });
      await expect(page.getByRole("button", { name: "Run Solo once" })).toHaveCount(0);
      await expect(banner).toContainText(enlarged ? reason : "Provider unavailable");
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
      await setup.focus();
      await expect(setup).toBeFocused();
      if (width === 320) await setup.tap({ trial: true });
      else await setup.click({ trial: true });
      await expect(page.locator(".composer textarea").first()).toHaveValue("Keep the invoice date range inclusive.");
    });
  });
}

for (const width of [320, 900, 1440]) {
  test(`Crew setup keeps each role and switch reachable at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 760 });
    await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({
      welcomeDone: true, foldersNotice: false, projectFolders: true,
    })));
    await page.goto("/__mock/scenario/crew-goals?to=/%23/crew/setup?project=p-app");
    const table = page.locator(".ch-setup-table");
    const add = page.getByRole("button", { name: "+ Add role", exact: true });
    await expect(add).toBeEnabled();
    await page.evaluate(async () => { await document.fonts.ready; });
    const layout = async () => {
      const overflow = await page.locator("main.main, .ch-body, .ch-setup-fields, .ch-setup-table, .ch-role-table tbody tr")
        .evaluateAll((nodes) => nodes.filter((node) => node.scrollWidth > node.clientWidth + 1).map((node) => node.className || node.tagName));
      expect(overflow).toEqual([]);
      const controls = await table.locator(".native-toggle-track").evaluateAll((nodes) => nodes.map((node) => {
        const box = node.getBoundingClientRect();
        const parent = node.closest(".ch-setup-table")!.getBoundingClientRect();
        return box.left >= parent.left && box.right <= parent.right && box.right <= innerWidth && box.width >= 20;
      }));
      expect(controls.length).toBeGreaterThan(1);
      expect(controls.every(Boolean)).toBe(true);
    };
    await layout();
    await add.click();
    await layout();
    const toggle = table.getByRole("switch").last();
    const before = await toggle.isChecked();
    await toggle.click();
    expect(await toggle.isChecked()).toBe(!before);
    await expect(table.getByRole("button", { name: /^Remove/ }).last()).toBeVisible();
  });
}
