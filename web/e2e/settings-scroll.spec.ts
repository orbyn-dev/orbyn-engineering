import { expect, test } from "@playwright/test";

for (const width of [1024, 375]) {
  test(`loading browser profiles stays inside the settings scroller at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 768 });
    await page.goto("/__mock/scenario/default");
    await page.goto("/#/settings/keybindings");
    const nav = page.getByRole("navigation", { name: "Settings sections" });
    // A narrow window opens the Settings navigation drawer; the wide panel keeps it docked.
    const phone = width <= 640;
    if (phone) {
      await expect(nav).toBeHidden();
      await page.getByRole("button", { name: "Open Settings navigation" }).click();
      await expect(nav).toBeVisible();
    }
    const browser = nav.getByRole("link", { name: "Browser", exact: true });
    await expect(nav.getByRole("link", { name: "Keybindings" })).toHaveAttribute("aria-current", "page");
    let release!: () => void;
    const held = new Promise<void>((resolve) => { release = resolve; });
    await page.route("**/api/browser-profiles**", async (route) => {
      await held;
      await route.continue();
    });
    try {
      await browser.click();
      if (phone) await expect(nav).toBeHidden();
      await expect(page.locator(".settings-scroll .loading .sr-only").filter({ hasText: "Loading browser profiles" }).first()).toBeAttached();
      await expect(page.locator(".settings-scroll")).toBeVisible();
      const main = page.locator("#main");
      await expect.poll(() => main.evaluate((element) => element.scrollHeight - element.clientHeight)).toBe(0);
    } finally {
      release();
    }
  });
}

test("loading Chat preferences do not create an outer scrollbar", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 768 });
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
