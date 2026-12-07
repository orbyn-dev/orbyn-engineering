import { expect, test } from "@playwright/test";

/**
 * s-x-keys-reset-narrow and s-x-keys-remove-narrow: in a 640 px window the Keybindings table stacks into cards
 * inside `.kb-scroll` without overflowing sideways, visible keycaps fit inside `.kb-scroll`, and a row's More
 * menu stays inside the window with its items readable.
 */
test("at 640 px the keybindings table fits without sideways overflow and the row menu stays inside the window", async ({ page }) => {
  await page.setViewportSize({ width: 640, height: 720 });
  await page.goto("/__mock/scenario/default", { waitUntil: "domcontentloaded" });
  await page.goto("/#/settings/keybindings", { waitUntil: "domcontentloaded" });
  const table = page.getByRole("table", { name: "Keybindings" });
  await expect(table).toBeVisible();
  await expect.poll(() => table.getByRole("row").count()).toBeGreaterThan(2);
  const page_ = await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1);
  expect(page_).toBe(true);

  // Under UX-003 at 640 px, `.kb-scroll` keeps zero horizontal overflow and visible `.keycaps` fit inside it.
  const box_ = page.locator(".kb-scroll");
  expect(await box_.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true);
  const capsFit = await box_.evaluate((element) => {
    const scrollBox = element.getBoundingClientRect();
    const visibleCaps = Array.from(element.querySelectorAll<HTMLElement>(".keycaps")).filter((node) => node.offsetParent !== null);
    return visibleCaps.length > 0 && visibleCaps.every((caps) => {
      const capsBox = caps.getBoundingClientRect();
      return capsBox.left >= scrollBox.left - 1 && capsBox.right <= scrollBox.right + 1;
    });
  });
  expect(capsFit).toBe(true);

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
