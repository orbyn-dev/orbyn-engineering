import { expect, test } from "@playwright/test";

for (const width of [1024, 375]) {
  test(`loading browser profiles stays inside the Plugins scroller at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 768 });
    await page.goto("/__mock/scenario/default?to=/%23/settings/keybindings", { waitUntil: "domcontentloaded" });
    const nav = page.getByRole("navigation", { name: "Settings sections" });
    await expect(nav.getByRole("link", { name: "Keybindings" })).toHaveAttribute("aria-current", "page", { timeout: 30_000 });
    let release!: () => void;
    const held = new Promise<void>((resolve) => { release = resolve; });
    await page.route("**/api/browser-profiles**", async (route) => {
      await held;
      await route.continue();
    });
    try {
      // Saved Settings links now open the Browser plugin.
      await page.goto("/#/settings/browser");
      await expect(page).toHaveURL(/#\/plugins\/browser$/);
      const scroller = page.locator(".plugins-scroll");
      await expect(scroller).toBeVisible();
      await expect(scroller.locator(".loading .sr-only").filter({ hasText: "Loading browser profiles" })).toBeAttached();
      const main = page.locator("#main");
      await expect.poll(() => main.evaluate((element) => element.scrollHeight - element.clientHeight)).toBe(0);
    } finally {
      release();
    }
    await expect(page.getByText("No profiles yet")).toBeVisible();
  });

  test(`loading Chat preferences stays inside the settings scroller at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 768 });
    // Open a different section first so General hasn't already loaded Chat preferences.
    await page.goto("/__mock/scenario/default?to=/%23/settings/projects", { waitUntil: "domcontentloaded" });
    const nav = page.getByRole("navigation", { name: "Settings sections" });
    const keys = nav.getByRole("link", { name: "Keybindings", exact: true });
    await keys.click();
    await expect(keys).toHaveAttribute("aria-current", "page");
    let release!: () => void;
    const held = new Promise<void>((resolve) => { release = resolve; });
    let intercepted = false;
    await page.route("**/api/settings/preferences/query", async (route) => {
      intercepted = true;
      await held;
      await route.continue();
    });
    try {
      await nav.getByRole("link", { name: "General", exact: true }).click();
      await expect.poll(() => intercepted).toBe(true);
      await expect(page.getByRole("radiogroup", { name: "Chat width" })).toBeVisible();
      await expect(page.locator(".settings-scroll .loading .sr-only").filter({ hasText: "Loading settings" }).first()).toBeAttached();
      await expect.poll(() => page.locator("#main").evaluate((element) => element.scrollHeight - element.clientHeight)).toBe(0);
    } finally {
      release();
    }
    await expect(page.getByRole("heading", { name: "Thread lifecycle" })).toBeVisible();
  });
}
