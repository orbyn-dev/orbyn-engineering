import { expect, test } from "@playwright/test";

/**
 * The model picker's width at a phone-width window, measured as the browser computes it. The stylesheet has a 640 px rule for
 * the picker (300 px), and a base rule sets the 380 px wide width; only the computed width says which one wins.
 */
test("the model picker is at most 300 px wide in a 600 px window and 380 px in a 1200 px one", async ({ page }) => {
  await page.setViewportSize({ width: 600, height: 800 });
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  const open = async () => {
    await page.getByRole("button", { name: "Composer actions" }).click();
    await page.getByRole("menuitem", { name: /^Model/ }).click();
    const picker = page.getByRole("dialog", { name: "Choose a model" });
    await expect(picker).toBeVisible();
    return picker;
  };
  const picker = await open();
  await expect(picker).not.toHaveClass(/has-claude-paths/);
  const narrow = await picker.evaluate((element) => element.getBoundingClientRect().width);
  expect(narrow).toBeLessThanOrEqual(300);
  await page.keyboard.press("Escape");
  await expect(picker).toBeHidden();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("menu", { name: "Composer actions" })).toBeHidden();
  await page.setViewportSize({ width: 1200, height: 800 });
  const wide = await (await open()).evaluate((element) => element.getBoundingClientRect().width);
  expect(wide).toBeGreaterThan(370);
  expect(wide).toBeLessThanOrEqual(380);
});
