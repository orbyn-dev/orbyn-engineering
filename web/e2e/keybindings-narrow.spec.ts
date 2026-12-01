import { expect, test } from "@playwright/test";

/**
 * s-x-keys-reset-narrow and s-x-keys-remove-narrow: in a 640 px window the Keybindings table scrolls sideways inside
 * `.kb-scroll` (the page itself does not), and a row's More menu stays inside the window with its items readable.
 */
test("at 640 px the keybindings table scrolls inside its own box and the row menu stays inside the window", async ({ page }) => {
  await page.setViewportSize({ width: 640, height: 720 });
  await page.goto("/__mock/scenario/default", { waitUntil: "domcontentloaded" });
  await page.goto("/#/settings/keybindings", { waitUntil: "domcontentloaded" });
  const table = page.getByRole("table", { name: "Keybindings" });
  await expect(table).toBeVisible();
  await expect.poll(() => table.getByRole("row").count()).toBeGreaterThan(2);
  const page_ = await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1);
  expect(page_).toBe(true);

  const more = table.getByRole("button", { name: /^More for / }).first();
  await more.scrollIntoViewIfNeeded();
  await more.click();
  const menu = page.getByRole("menu", { name: "Keybinding actions" });
  await expect(menu).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "Copy id" })).toBeVisible();
  const box = await menu.boundingBox();
  expect(box).not.toBeNull();
  expect(box!.x).toBeGreaterThanOrEqual(0);
  expect(box!.x + box!.width).toBeLessThanOrEqual(640);
  expect(box!.y + box!.height).toBeLessThanOrEqual(720);
});
