import { expect, test } from "@playwright/test";

/**
 * Issue #2877 (parity K15): while the theme editor's element inspector is active (`html[data-inspecting]`),
 * `.settings-page` is hidden and `.main-view[hidden]` behind Settings must become visible with `display: contents`
 * (overriding `[hidden] { display: none !important }` in base.css without breaking `.thread-layout` height).
 */

test("K15 element inspector reveals .main-view and .terminal-drawer-body .xterm while Settings is hidden", async ({ page }) => {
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
  await page.getByRole("navigation", { name: "Settings sections" }).getByRole("link", { name: "Appearance" }).click();
  await page.getByRole("button", { name: /^More appearance/ }).click();
  await page.getByRole("button", { name: "Edit…" }).click();
  await expect(page.getByRole("button", { name: "Inspect" })).toBeVisible();

  const mainView = page.locator(".main-view");
  await expect(mainView).toHaveAttribute("hidden", "");
  await expect.poll(() => mainView.evaluate((el) => getComputedStyle(el).display)).toBe("none");
  await expect(xterm).toBeHidden();

  await page.getByRole("button", { name: "Inspect" }).click();
  await expect(page.locator("html")).toHaveAttribute("data-inspecting", "true");
  await expect(page.locator(".settings-page")).toBeHidden();
  await expect.poll(() => mainView.evaluate((el) => getComputedStyle(el).display)).toBe("contents");
  await expect(xterm).toBeVisible();

  // Inspection restores the workspace title bar and its reserved space above the docked terminal.
  await expect.poll(async () => (await xterm.boundingBox())?.y).toBeCloseTo(beforeBox!.y, 0);
  const inspectingBox = await xterm.boundingBox();
  expect(inspectingBox).not.toBeNull();
  expect(inspectingBox!.width).toBeCloseTo(beforeBox!.width, 0);
  expect(inspectingBox!.height).toBeCloseTo(beforeBox!.height, 0);
  const layoutHeightInspecting = await page.locator(".thread-layout").evaluate((el) => el.getBoundingClientRect().height);
  expect(layoutHeightInspecting).toBeCloseTo(mainHeight, 0);

  // Terminal output belongs to content, not the theme (pb-k15-unmapped): clicking it keeps the inspector open.
  await xterm.click();
  await expect(page.locator("html")).toHaveAttribute("data-inspecting", "true");
  await expect(page.getByRole("region", { name: "Pick a colour" })).toContainText(
    "This colour belongs to the content, not the theme.",
  );

  // Cancel restores Settings and hides .main-view again (pb-k15-cancelled).
  await page.getByRole("button", { name: "Cancel" }).click();
  await expect(page.locator("html")).not.toHaveAttribute("data-inspecting", "true");
  await expect(page.locator(".settings-page")).toBeVisible();
  await expect.poll(() => mainView.evaluate((el) => getComputedStyle(el).display)).toBe("none");
  await expect(page.getByText("Nothing picked. The colours are as they were.")).toBeVisible();

  // Picking a themed element in the revealed .main-view selects its token and restores Settings (pb-k15-selected).
  await page.getByRole("button", { name: "Inspect" }).click();
  const composerBox = mainView.locator(".composer-box");
  await expect(composerBox).toBeVisible();
  await composerBox.click();
  await expect(page.locator("html")).not.toHaveAttribute("data-inspecting", "true");
  await expect(page.locator(".settings-page")).toBeVisible();
  await expect(page.getByRole("status", { name: "Picked colour" })).toContainText("--color-sidebar");
  await expect.poll(() => mainView.evaluate((el) => getComputedStyle(el).display)).toBe("none");
});
