import { expect, test } from "@playwright/test";

/**
 * The model picker's width at a phone-width window, measured as the browser computes it. The stylesheet has a 640 px rule for
 * the picker with Claude's two paths, and a later rule of the same specificity sets the wide width; only the computed width
 * says which one wins. Not asserted: the list height, or the picker without Claude's two paths (300 px).
 */
test("the model picker with Claude's two paths is at most 320 px wide in a 600 px window and wider in a 1200 px one", async ({ page }) => {
  await page.setViewportSize({ width: 600, height: 800 });
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  const open = async () => {
    await page.getByRole("button", { name: /Sonnet/ }).first().click();
    const picker = page.getByRole("dialog", { name: "Choose a model" });
    await expect(picker).toBeVisible();
    return picker;
  };
  const picker = await open();
  await expect(picker).toHaveClass(/has-claude-paths/);
  const narrow = await picker.evaluate((element) => element.getBoundingClientRect().width);
  expect(narrow).toBeLessThanOrEqual(320);
  await page.keyboard.press("Escape");
  await page.setViewportSize({ width: 1200, height: 800 });
  const wide = await (await open()).evaluate((element) => element.getBoundingClientRect().width);
  expect(wide).toBeGreaterThan(470);
});
