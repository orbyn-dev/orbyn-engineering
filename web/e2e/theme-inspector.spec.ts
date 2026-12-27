import { expect, test } from "@playwright/test";

/**
 * #4591 retired the K15 editor. Its open contract in docs/preview-inspector.md still calls for
 * revealing the workspace during inspection, rejecting terminal content, picking a composer
 * colour token, and cancelling back to Settings. K14 built-in themes exercise the shared
 * hide/restore and terminal layout behaviour without claiming inspector coverage.
 */
test("changing Appearance preserves the docked terminal behind Settings and restores its layout", async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/threads/t-done");

  await page.getByRole("button", { name: "Thread menu", exact: true }).click();
  await page.getByRole("menuitem", { name: "Terminal", exact: true }).click();
  await expect(page.locator(".term-conn-text")).toHaveText("Connected");
  await expect(page.locator(".xterm-rows")).toContainText("resized to");
  const xterm = page.locator(".terminal-drawer-body .xterm");
  await expect(xterm).toBeVisible();
  const beforeBox = await xterm.boundingBox();
  expect(beforeBox).not.toBeNull();
  expect(beforeBox!.width).toBeGreaterThan(0);
  expect(beforeBox!.height).toBeGreaterThan(0);

  const mainHeight = await page.locator("#main").evaluate((el) => el.getBoundingClientRect().height);
  const layoutHeightBefore = await page.locator(".thread-layout").evaluate((el) => el.getBoundingClientRect().height);
  expect(layoutHeightBefore).toBeCloseTo(mainHeight, 0);

  await page.getByRole("link", { name: "Settings", exact: true }).click();
  await expect(page.getByRole("region", { name: "Settings" })).toBeVisible();
  await page.getByRole("navigation", { name: "On this page" }).getByRole("link", { name: "Appearance" }).click();

  const mainView = page.locator(".main-view");
  await expect(mainView).toHaveAttribute("hidden", "");
  await expect(mainView).toHaveCSS("display", "none");
  await expect(xterm).toBeHidden();

  const theme = page.getByRole("radiogroup", { name: "Theme", exact: true });
  for (const mode of ["Light", "Dark"]) {
    const option = theme.getByRole("radio", { name: mode, exact: true });
    await option.click();
    await expect(option).toBeChecked();
    await expect(page.locator("html")).toHaveAttribute("data-theme", mode.toLowerCase());
    await expect(xterm).toBeAttached();
    await expect(xterm).toBeHidden();
  }

  await page.getByRole("button", { name: "Return to workspace", exact: true }).click();
  await expect(page.locator(".settings-page")).toBeHidden();
  await expect(mainView).toHaveCSS("display", "contents");
  await expect(mainView.locator(".composer-box")).toBeVisible();
  await expect(xterm).toBeVisible();
  await expect(page.locator(".term-conn-text")).toHaveText("Connected");
  await expect(page.locator(".xterm-rows")).toContainText("resized to");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  for (const edge of ["x", "y", "width", "height"] as const) {
    await expect.poll(async () => (await xterm.boundingBox())?.[edge]).toBeCloseTo(beforeBox![edge], 0);
  }
  const restoredHeight = await page.locator(".thread-layout").evaluate((el) => el.getBoundingClientRect().height);
  expect(restoredHeight).toBeCloseTo(mainHeight, 0);
});
